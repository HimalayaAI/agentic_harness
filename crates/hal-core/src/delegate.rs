//! Helpers: the main agent splits a task into independent parts and hands
//! each to a helper agent, all running at the same time (`delegate`,
//! `/batch`). Each helper gets a fresh context (only its brief), the same
//! model, workspace, sandbox and permissions, and no way to delegate further.
//! It sends back one report; the main agent combines them.
//!
//! Helpers that change files own disjoint sets of paths, enforced on every
//! edit, so two helpers never write the same file. Their approvals queue so
//! the user answers one at a time, and their changes join the main turn, so
//! the verification gate checks everything once the main agent is done.
//!
//! The user can stop one helper ([`HelperStops`]) while the rest go on, and
//! may put helpers that only read on another model ([`HelperLane`]).

use crate::agent::{Agent, WorkspaceSnapshot};
use crate::events::{AgentEvent, ApprovalAnswer, EndReason, HelperInfo, HelperResult, NoticeLevel};
use crate::session::Record;
use async_trait::async_trait;
use hal_policy::{Grant, Mode};
use hal_proto::{Effects, Role, ToolDef};
use hal_providers::Provider;
use hal_providers::local::memory;
use hal_tools::scope::{Scope, Scoped};
use hal_tools::{CallInfo, Tool, ToolCtx, ToolOutput, ToolSpec};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Mutex, Semaphore, oneshot};
use tokio_util::sync::CancellationToken;

pub const NAME: &str = "delegate";
/// Helpers per call. Four fit the summit view, and a local model serves
/// them one request at a time anyway.
pub const MAX_HELPERS: usize = 4;
/// Model calls a helper may make.
pub const HELPER_STEPS: u32 = 40;
/// A report longer than this is cut (the main agent's context is the cost).
const REPORT_CHARS: usize = 6_000;
/// Share of the remaining session budget helpers may spend; the main agent
/// keeps the rest to check and combine their work.
const HELPER_BUDGET: f64 = 0.75;

/// How long a helper the user stopped may take to write up what it has.
const STOP_REPORT: Duration = Duration::from_secs(20);

/// Separates the user's words from HAL's instruction in a `/batch` message.
const BATCH_NOTE: &str = "\n\n(Sent with /batch: ";

/// What `/batch <task>` sends the main agent.
pub fn batch_prompt(task: &str) -> String {
    format!(
        "{task}{BATCH_NOTE}split this into independent parts, at most {MAX_HELPERS}, and hand them to \
         helpers with the delegate tool. Give each a brief that stands alone, and give each helper that \
         changes files its own files. Then check and combine their reports into one answer. If the task \
         doesn't split, say so and do it yourself.)"
    )
}

/// The user's own words in a message, without the `/batch` instruction, so
/// routing judges the task and not HAL's wording.
pub fn user_task(input: &str) -> &str {
    input.split_once(BATCH_NOTE).map_or(input, |(t, _)| t)
}

pub struct Delegate(ToolSpec);

impl Delegate {
    pub fn new() -> Self {
        Self(ToolSpec {
            def: ToolDef {
                name: NAME.into(),
                description: format!(
                    "Hand independent parts of the task to helper agents that run at the same time, each \
                     with a fresh context; you get back each helper's final report. Use it when the work \
                     splits into 2-{MAX_HELPERS} parts that don't depend on each other: researching \
                     several areas of a codebase, reading many files, or changing separate files or \
                     modules. Don't use it for small tasks, for steps that build on each other, or when \
                     two parts would change the same file. Helpers see none of this conversation, so \
                     each brief must stand alone: the goal, where to look, and what to report back. A \
                     helper that changes files lists the files or directories it owns in `files`; no two \
                     helpers may own the same file, and a helper without `files` only reads. Helpers \
                     can't delegate further. Check their reports before relying on them; HAL runs the \
                     repo's checks on all changes when your turn ends."
                ),
                input_schema: json!({"type":"object","additionalProperties":false,"required":["tasks"],"properties":{
                    "tasks":{"type":"array","minItems":1,"maxItems":MAX_HELPERS,"items":{
                        "type":"object","additionalProperties":false,"required":["label","brief"],"properties":{
                            "label":{"type":"string","minLength":1,"maxLength":24,
                                "description":"a short name for the part, e.g. 'parser tests'"},
                            "brief":{"type":"string","minLength":1,
                                "description":"everything the helper needs: the goal, where to look, what to report"},
                            "files":{"type":"array","items":{"type":"string"},
                                "description":"workspace-relative files, directories or globs this helper may change; leave out for a read-only helper"}}}}}}),
            },
            // The helpers' own calls go through the policy one by one.
            effects: Effects::Read,
            parallel_safe: false,
            timeout: Duration::from_secs(60 * 60),
            max_result_tokens: 16_000,
        })
    }
}

impl Default for Delegate {
    fn default() -> Self {
        Self::new()
    }
}

/// Another model for helpers that only read (`[helpers]` in the user's
/// config). Helpers that change files always stay on the main model.
#[derive(Clone)]
pub struct HelperLane {
    pub provider: Arc<dyn Provider>,
    pub model: String,
    pub effort: Option<String>,
    /// Only the model was configured, so it runs wherever the main model
    /// ran at startup. Picking another main model then drops the lane:
    /// code must not keep going to a server the user moved away from.
    pub follows_main: bool,
    /// It couldn't be reached; the rest of the session uses the main model.
    down: Arc<AtomicBool>,
}

impl HelperLane {
    pub fn new(
        provider: Arc<dyn Provider>,
        model: String,
        effort: Option<String>,
        follows_main: bool,
    ) -> Self {
        Self {
            provider,
            model,
            effort,
            follows_main,
            down: Default::default(),
        }
    }
}

/// Lets the client stop one running helper (sent with `HelpersStarted`).
#[derive(Debug, Clone, Default)]
pub struct HelperStops(Arc<Vec<Stop>>);

#[derive(Debug)]
struct Stop {
    token: CancellationToken,
    ended: AtomicBool,
}

impl HelperStops {
    pub fn new(parent: &CancellationToken, helpers: usize) -> Self {
        Self(Arc::new(
            (0..helpers)
                .map(|_| Stop {
                    token: parent.child_token(),
                    ended: AtomicBool::new(false),
                })
                .collect(),
        ))
    }

    /// Waiting or working: it can still be stopped.
    pub fn running(&self, index: usize) -> bool {
        self.0
            .get(index)
            .is_some_and(|s| !s.token.is_cancelled() && !s.ended.load(Ordering::Relaxed))
    }

    /// Stop this helper; false when it already ended or was stopped.
    pub fn stop(&self, index: usize) -> bool {
        let running = self.running(index);
        if running {
            self.0[index].token.cancel();
        }
        running
    }

    fn token(&self, index: usize) -> CancellationToken {
        self.0[index].token.clone()
    }

    fn ended(&self, index: usize) {
        self.0[index].ended.store(true, Ordering::Relaxed);
    }
}

/// One helper's part of the task.
#[derive(Debug, Clone)]
pub struct Task {
    pub label: String,
    pub brief: String,
    /// None: read-only.
    pub scope: Option<Arc<Scope>>,
}

impl Task {
    fn info(&self, model: Option<String>, waits: bool) -> HelperInfo {
        HelperInfo {
            model,
            waits,
            label: self.label.clone(),
            task: self.brief.lines().next().unwrap_or("").trim().to_string(),
            files: self
                .scope
                .as_ref()
                .map(|s| s.patterns().to_vec())
                .unwrap_or_default(),
        }
    }
}

pub fn parse(input: &Value) -> Result<Vec<Task>, String> {
    let items = input
        .get("tasks")
        .and_then(|t| t.as_array())
        .ok_or("`tasks` must be a list")?;
    if items.is_empty() || items.len() > MAX_HELPERS {
        return Err(format!(
            "give 1 to {MAX_HELPERS} tasks (got {})",
            items.len()
        ));
    }
    let mut tasks: Vec<Task> = vec![];
    for t in items {
        let s = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").trim();
        let (label, brief) = (s("label"), s("brief"));
        if label.is_empty() || brief.is_empty() {
            return Err("every task needs a label and a brief".into());
        }
        let label: String = label.chars().take(24).collect();
        if tasks.iter().any(|x| x.label.eq_ignore_ascii_case(&label)) {
            return Err(format!(
                "two tasks are labelled '{label}': give each its own"
            ));
        }
        let files: Vec<String> = t
            .get("files")
            .and_then(|f| f.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let scope = if files.iter().all(|f| f.trim().is_empty()) {
            None
        } else {
            Some(Arc::new(
                Scope::new(&files).map_err(|e| format!("task '{label}': {e}"))?,
            ))
        };
        tasks.push(Task {
            label,
            brief: brief.to_string(),
            scope,
        });
    }
    for (i, a) in tasks.iter().enumerate() {
        for b in &tasks[i + 1..] {
            if let (Some(x), Some(y)) = (&a.scope, &b.scope)
                && x.overlaps(y)
            {
                return Err(format!(
                    "'{}' ({}) and '{}' ({}) could both change the same files",
                    a.label,
                    x.patterns().join(", "),
                    b.label,
                    y.patterns().join(", ")
                ));
            }
        }
    }
    Ok(tasks)
}

#[async_trait]
impl Tool for Delegate {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn describe(&self, input: &Value, _ctx: &ToolCtx) -> CallInfo {
        let labels: Vec<String> = input
            .get("tasks")
            .and_then(|t| t.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|t| t.get("label").and_then(|l| l.as_str()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        CallInfo {
            summary: format!(
                "{} helper{}: {}",
                labels.len(),
                if labels.len() == 1 { "" } else { "s" },
                labels.join(", ")
            ),
            ..Default::default()
        }
    }
    fn precheck(&self, input: &Value, _ctx: &ToolCtx) -> Option<ToolOutput> {
        parse(input).err().map(|e| {
            ToolOutput::err(
                "INVALID_TASKS",
                e,
                "fix the task list: unique labels, a brief each, and no file owned by two helpers",
            )
        })
    }
    async fn run(&self, _input: Value, _ctx: &ToolCtx) -> ToolOutput {
        ToolOutput::err(
            "INTERNAL",
            "delegate runs inside the agent loop",
            "this is a HAL bug: report it",
        )
    }
}

/// What a helper call adds to the main turn.
#[derive(Debug, Default)]
pub(crate) struct Delegated {
    pub cost: f64,
    /// Files the helpers changed, workspace-relative.
    pub changed: Vec<String>,
    /// "Allow for this session" answers given to helpers.
    pub grants: Vec<Grant>,
    /// Their usage and tool calls, for the session log.
    pub records: Vec<Record>,
}

fn brief_for(t: &Task, read_only: bool) -> String {
    let rules = match (&t.scope, read_only) {
        (Some(s), false) => format!(
            "You may change only these: {}. Other helpers own the rest of the repo and are editing it \
             right now; if something outside your files needs to change, say so in your report instead. \
             Change files with the edit tools. Shell commands can read everything but write only your files \
             and build output, so don't run repo-wide formatters or git commands that change the tree. HAL \
             runs the full checks after all helpers are done; check only your own part.",
            s.patterns().join(", ")
        ),
        _ => "You may read, search and run read-only commands, but not change files.".into(),
    };
    format!(
        "You are a helper agent. HAL's main agent split a larger task and gave you one part; other \
         helpers are working on other parts at the same time. Nobody can answer questions while you \
         work: decide from what the repo shows, and if something blocks you, stop and say what.\n\n\
         ## Your part: {}\n{}\n\n{rules}\n\n\
         When you are done, reply with a short report for the main agent: what you found or changed \
         (with file paths and line numbers), what you checked, and anything left open. It sees only \
         that final message.",
        t.label, t.brief
    )
}

fn outcome(reason: EndReason, detail: Option<&str>) -> String {
    let d = detail.filter(|d| !d.is_empty());
    match reason {
        EndReason::Done => "done".into(),
        EndReason::Interrupted => "interrupted".into(),
        EndReason::MaxIterations => format!("stopped at the step limit ({HELPER_STEPS})"),
        EndReason::BudgetExhausted => "stopped: out of budget".into(),
        EndReason::Refusal => "the model declined".into(),
        EndReason::NeedsInput => format!("needs input: {}", d.unwrap_or("?")),
        EndReason::DenialLimit => "stopped after repeated denials".into(),
        EndReason::Error => format!("failed: {}", d.unwrap_or("error")),
    }
}

/// The helper's closing report, or else the last thing it said.
fn report(a: &Agent, last: Option<String>) -> String {
    let text = last.unwrap_or_else(|| {
        a.messages
            .iter()
            .rev()
            .filter(|m| m.role == Role::Assistant)
            .map(|m| m.text())
            .find(|t| !t.trim().is_empty())
            .unwrap_or_default()
    });
    let text = text.trim();
    if text.chars().count() > REPORT_CHARS {
        let cut: String = text.chars().take(REPORT_CHARS).collect();
        format!("{cut}\n… (report cut at {REPORT_CHARS} characters)")
    } else if text.is_empty() {
        "(no report)".into()
    } else {
        text.to_string()
    }
}

#[derive(Default)]
struct Seen {
    steps: u32,
    /// The last few steps, for a helper stopped before it could report.
    recent: Vec<String>,
    detail: Option<String>,
    warnings: Vec<String>,
    cost: f64,
    tokens: u64,
    /// The model replied at least once.
    answered: bool,
}

/// Relays one helper's events: progress and cost for the UI, approvals one
/// at a time (the client shows one prompt), and the facts of its turn.
struct Relay {
    tx: UnboundedSender<AgentEvent>,
    id: String,
    index: usize,
    label: String,
    /// The helper's model, when it isn't the main one.
    model: Option<String>,
    gate: Arc<Mutex<Vec<Grant>>>,
    /// The session's cost so far, all helpers included.
    session: Arc<std::sync::Mutex<f64>>,
    cancel: CancellationToken,
}

impl Relay {
    async fn run(self, mut rx: UnboundedReceiver<AgentEvent>) -> Seen {
        let mut seen = Seen::default();
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentEvent::ToolStarted { name, summary, .. } => {
                    seen.steps += 1;
                    if seen.recent.len() == 5 {
                        seen.recent.remove(0);
                    }
                    seen.recent.push(summary.chars().take(120).collect());
                    let _ = self.tx.send(AgentEvent::HelperProgress {
                        id: self.id.clone(),
                        index: self.index,
                        steps: seen.steps,
                        tool: name,
                        activity: summary,
                    });
                }
                AgentEvent::Usage {
                    usage, cost_usd, ..
                } => {
                    seen.answered = true;
                    seen.cost += cost_usd;
                    seen.tokens += usage.prompt_tokens() + usage.output_tokens;
                    // Sent under the lock, so the total only ever grows.
                    let mut session = self.session.lock().unwrap();
                    *session += cost_usd;
                    let _ = self.tx.send(AgentEvent::HelperUsage {
                        id: self.id.clone(),
                        index: self.index,
                        model: self.model.clone(),
                        cost_usd: seen.cost,
                        tokens: seen.tokens,
                        session_cost_usd: *session,
                    });
                }
                AgentEvent::ApprovalNeeded {
                    id: call,
                    summary,
                    reason,
                    detail,
                    grant,
                    reply,
                } => {
                    let a = self.approve(call, summary, reason, detail, grant).await;
                    let _ = reply.send(a);
                }
                AgentEvent::Notice {
                    level: NoticeLevel::Warn | NoticeLevel::Error,
                    text,
                } => seen.warnings.push(text),
                AgentEvent::TurnEnded { detail, .. } => seen.detail = detail,
                _ => {}
            }
        }
        seen
    }

    async fn approve(
        &self,
        call: String,
        summary: String,
        reason: String,
        detail: String,
        grant: Grant,
    ) -> ApprovalAnswer {
        let deny = |why: &str| ApprovalAnswer::Deny {
            note: Some(why.into()),
        };
        // Holds the prompt, and what was allowed for the session while this
        // helper waited for it.
        let mut granted = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return deny("interrupted"),
            g = self.gate.lock() => g,
        };
        if granted.contains(&grant) {
            return ApprovalAnswer::Session;
        }
        let (rtx, rrx) = oneshot::channel();
        let sent = self.tx.send(AgentEvent::ApprovalNeeded {
            id: format!("{}/{}/{call}", self.id, self.index),
            summary,
            reason: format!("helper '{}': {reason}", self.label),
            detail,
            grant: grant.clone(),
            reply: rtx,
        });
        if sent.is_err() {
            return deny("no client attached to approve");
        }
        let answer = tokio::select! {
            a = rrx => a.unwrap_or(ApprovalAnswer::Deny { note: None }),
            _ = self.cancel.cancelled() => deny("interrupted"),
        };
        if answer == ApprovalAnswer::Session {
            granted.push(grant);
        }
        answer
    }
}

/// How one helper's run went.
struct Run {
    reason: EndReason,
    helper: Agent,
    /// Its closing report, when it was cut off and asked for one.
    last: Option<String>,
    seen: Seen,
    /// The user stopped this helper (and not the whole turn).
    stopped: bool,
}

/// Run a helper to its end, waiting for a slot first if it needs one.
async fn climb(
    mut helper: Agent,
    brief: &str,
    relay: Relay,
    slot: Option<Arc<Semaphore>>,
    all: &CancellationToken,
) -> Run {
    let cancel = relay.cancel.clone();
    let (htx, hrx) = unbounded_channel();
    let run = async move {
        let _slot = match slot {
            Some(s) => tokio::select! {
                biased;
                _ = cancel.cancelled() => return (EndReason::Interrupted, helper, None),
                p = s.acquire_owned() => p.ok(),
            },
            None => None,
        };
        let r = helper.run_turn(brief, &htx, &cancel).await;
        let last = match r {
            EndReason::Done => None,
            EndReason::MaxIterations | EndReason::BudgetExhausted => {
                helper.wrap_up("You are out of steps.", &htx, &cancel).await
            }
            _ if cancel.is_cancelled() && !all.is_cancelled() && helper.cheap_to_ask() => {
                let ask = helper.wrap_up("The user stopped you.", &htx, all);
                tokio::time::timeout(STOP_REPORT, ask).await.ok().flatten()
            }
            _ => None,
        };
        (r, helper, last)
    };
    let cancel = relay.cancel.clone();
    let ((reason, helper, last), seen) = tokio::join!(run, relay.run(hrx));
    Run {
        reason,
        helper,
        last,
        seen,
        stopped: reason != EndReason::Done && cancel.is_cancelled() && !all.is_cancelled(),
    }
}

fn took(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

impl Agent {
    /// The other model a helper runs on, if any. Only tasks without files:
    /// what changes the repo stays on the model the user chose for that.
    fn lane_for(&self, t: &Task) -> Option<&HelperLane> {
        self.read_lane.as_ref().filter(|l| {
            t.scope.is_none()
                && !l.down.load(Ordering::Relaxed)
                && (l.model != self.cfg.model || l.provider.label() != self.provider.label())
        })
    }

    pub(crate) async fn run_delegate(
        &self,
        call_id: &str,
        input: &Value,
        tx: &UnboundedSender<AgentEvent>,
        cancel: &CancellationToken,
    ) -> (ToolOutput, Delegated) {
        let tasks = match parse(input) {
            Ok(t) => t,
            Err(e) => {
                return (
                    ToolOutput::err("INVALID_TASKS", e, "fix the task list and call again"),
                    Delegated::default(),
                );
            }
        };
        let started = Instant::now();
        let read_only = self.mode.get() == Mode::Plan;
        let base = self.tools.clone().without(&[NAME]);
        // The session budget left, shared out.
        let budget = self
            .cfg
            .budget_usd
            .map(|b| (b - self.session_cost).max(0.0) * HELPER_BUDGET / tasks.len() as f64);
        // Ollama serves one request at a time by default: interleaved helpers
        // would only evict each other's prompt cache. Only the helpers on it
        // take turns.
        let ollama = Arc::new(Semaphore::new(1));
        let local = |p: &Arc<dyn Provider>| p.label().contains("ollama");
        // The others start together, as far as memory goes: the commands they
        // run (builds, tests) can fill it.
        let free = if cfg!(test) {
            None
        } else {
            memory::available_mib()
        };
        let at_once = memory::helpers_at_once(free, tasks.len());
        let room = Arc::new(Semaphore::new(at_once));
        let slot = |p: &Arc<dyn Provider>| {
            Some(if local(p) {
                ollama.clone()
            } else {
                room.clone()
            })
        };
        let (mut queue, mut others) = (0, 0);
        let mut helpers = vec![];
        for t in &tasks {
            let lane = self.lane_for(t);
            let serial = local(lane.map_or(&self.provider, |l| &l.provider));
            let waits = if serial { queue > 0 } else { others >= at_once };
            helpers.push(t.info(lane.map(|l| l.model.clone()), waits));
            queue += serial as usize;
            others += !serial as usize;
        }
        if others > at_once {
            let _ = tx.send(AgentEvent::Notice {
                level: NoticeLevel::Info,
                text: format!("memory is short, so {at_once} of {others} helpers run at a time"),
            });
        }
        let stops = HelperStops::new(cancel, tasks.len());
        let before = WorkspaceSnapshot::take(&self.ctx.workspace);
        let _ = tx.send(AgentEvent::HelpersStarted {
            id: call_id.to_string(),
            parallel: others.min(at_once) + queue.min(1),
            helpers,
            stops: stops.clone(),
        });
        let gate = Arc::new(Mutex::new(Vec::new()));
        let session = Arc::new(std::sync::Mutex::new(self.session_cost));
        let runs = tasks.iter().enumerate().map(|(i, t)| {
            let tools = match (&t.scope, read_only) {
                (Some(s), false) => base.clone().map(|tool| Scoped::wrap(tool, s.clone())),
                // Commands only when the sandbox can hold them to reading.
                _ => base.read_only().with(
                    base.get("bash")
                        .filter(|_| self.ctx.sandbox.active())
                        .cloned()
                        .into_iter()
                        .collect(),
                ),
            };
            let scope = t.scope.as_deref().filter(|_| !read_only);
            let brief = brief_for(t, scope.is_none());
            let relay = |lane: Option<&HelperLane>| Relay {
                tx: tx.clone(),
                id: call_id.to_string(),
                index: i,
                label: t.label.clone(),
                model: lane.map(|l| l.model.clone()),
                gate: gate.clone(),
                session: session.clone(),
                cancel: stops.token(i),
            };
            let lane = self.lane_for(t);
            let helper = self.helper(tools.clone(), budget, &t.brief, scope, lane);
            let first = relay(lane);
            let again = relay(None);
            let (slot, stops) = (&slot, &stops);
            async move {
                let s = slot(&helper.provider);
                let mut run = climb(helper, &brief, first, s, cancel).await;
                let mut model = lane.map(|l| l.model.clone());
                if let Some(l) = lane
                    && run.reason == EndReason::Error
                    && !run.seen.answered
                {
                    // Its model never answered: say so once, and do the
                    // work on the main model from now on.
                    if !l.down.swap(true, Ordering::Relaxed) {
                        let _ = tx.send(AgentEvent::Notice {
                            level: NoticeLevel::Warn,
                            text: format!(
                                "couldn't use {} for helpers ({}): they use the main model for the rest of this session",
                                l.model,
                                run.seen.detail.as_deref().unwrap_or("no answer")
                            ),
                        });
                    }
                    model = None;
                    let helper = self.helper(tools, budget, &t.brief, scope, None);
                    let s = slot(&helper.provider);
                    run = climb(helper, &brief, again, s, cancel).await;
                }
                stops.ended(i);
                (run, model)
            }
        });
        let outs = futures::future::join_all(runs).await;

        let mut done = Delegated::default();
        let mut results = vec![];
        let mut text = String::new();
        let mut ok = 0;
        let mut stopped_by_user = vec![];
        // Each helper's own edits, plus what its commands changed in files it
        // owns. Anything else moved for another reason (the user saved a
        // file): say so rather than credit a helper.
        let mut moved = before
            .map(|b| b.changed_since(&self.ctx.workspace))
            .unwrap_or_default();
        moved.retain(|p| !outs.iter().any(|(r, _)| r.helper.edited().contains(p)));
        for (i, (t, (run, model))) in tasks.iter().zip(outs).enumerate() {
            let Run {
                reason,
                mut helper,
                last,
                seen,
                stopped,
            } = run;
            let mut changed = helper.edited();
            if let Some(s) = t.scope.as_ref().filter(|_| !read_only) {
                changed.extend(moved.extract_if(.., |p| s.allows(p)));
            }
            for mut r in helper.take_records() {
                if let Record::ToolExec { id, .. } = &mut r {
                    *id = format!("{call_id}/{i}/{id}");
                }
                done.records.push(r);
            }
            done.cost += helper.session_cost;
            for p in &changed {
                if !done.changed.contains(p) {
                    done.changed.push(p.clone());
                }
            }
            done.grants.extend(
                helper
                    .policy
                    .grants
                    .iter()
                    .filter(|g| !self.policy.grants.contains(g))
                    .cloned(),
            );
            if reason == EndReason::Done {
                ok += 1;
            }
            let mut head = format!(
                "## {}: {} · {} step{}",
                t.label,
                if stopped {
                    "stopped by the user".into()
                } else {
                    outcome(reason, seen.detail.as_deref())
                },
                seen.steps,
                if seen.steps == 1 { "" } else { "s" }
            );
            if !changed.is_empty() {
                head.push_str(&format!(" · changed {}", changed.join(", ")));
            }
            if let Some(m) = &model {
                head.push_str(&format!(" · on {m}"));
            }
            let reported = last.is_some();
            text.push_str(&format!("{head}\n{}\n", report(&helper, last)));
            if stopped {
                stopped_by_user.push(format!("'{}'", t.label));
                if !reported && !seen.recent.is_empty() {
                    text.push_str(&format!("(its last steps: {})\n", seen.recent.join("; ")));
                }
            }
            for w in seen.warnings.iter().take(3) {
                text.push_str(&format!("(HAL: {w})\n"));
            }
            text.push('\n');
            results.push(HelperResult {
                label: t.label.clone(),
                reason,
                steps: seen.steps,
                changed,
                cost_usd: helper.session_cost,
                tokens: seen.tokens,
                model,
                stopped,
            });
        }
        let ms = started.elapsed().as_millis() as u64;
        let _ = tx.send(AgentEvent::HelpersFinished {
            id: call_id.to_string(),
            results,
            ms,
        });
        let mut out = format!(
            "{ok} of {} helpers finished their part in {}.",
            tasks.len(),
            took(ms)
        );
        if !stopped_by_user.is_empty() {
            out.push_str(&format!(
                " The user stopped {}: don't start that work again or do it yourself unless they ask; \
                 use what is there and say what's missing.",
                stopped_by_user.join(" and ")
            ));
        }
        if !done.changed.is_empty() {
            out.push_str(
                " Their changes are in the workspace now; HAL checks them when your turn ends.",
            );
        }
        if !moved.is_empty() {
            out.push_str(&format!(
                " Also changed meanwhile, not by a helper's edits: {}.",
                moved
                    .iter()
                    .take(10)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        out.push_str("\n\n");
        out.push_str(text.trim_end());
        // All stopped on request is not a failure to work around.
        let out = if ok == 0 && stopped_by_user.is_empty() {
            ToolOutput {
                text: out,
                is_error: true,
            }
        } else {
            ToolOutput::ok(out)
        };
        (out, done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tasks_and_refuses_shared_files() {
        let t = parse(&json!({"tasks":[
            {"label":"lexer","brief":"Fix the lexer.\nDetails…","files":["src/lex.rs"]},
            {"label":"docs","brief":"Read the docs"}
        ]}))
        .unwrap();
        assert_eq!(t.len(), 2);
        assert!(t[0].scope.as_ref().unwrap().allows("src/lex.rs"));
        assert!(t[1].scope.is_none());
        assert_eq!(t[0].info(None, false).task, "Fix the lexer.");

        let e = parse(&json!({"tasks":[
            {"label":"a","brief":"x","files":["src"]},
            {"label":"b","brief":"y","files":["src/main.rs"]}
        ]}))
        .unwrap_err();
        assert!(e.contains("same files"), "{e}");
        assert!(
            parse(&json!({"tasks":[{"label":"a","brief":"x"},{"label":"A","brief":"y"}]})).is_err()
        );
        assert!(parse(&json!({"tasks":[]})).is_err());
        let five: Vec<Value> = (0..5)
            .map(|i| json!({"label":format!("t{i}"),"brief":"x"}))
            .collect();
        assert!(parse(&json!({ "tasks": five })).is_err());
        assert!(parse(&json!({"tasks":[{"label":"a","brief":"x","files":["../up"]}]})).is_err());
    }

    #[test]
    fn briefs_say_what_a_helper_may_touch() {
        let t =
            parse(&json!({"tasks":[{"label":"lexer","brief":"Fix it","files":["src/lex.rs"]}]}))
                .unwrap();
        let b = brief_for(&t[0], false);
        assert!(b.contains("You may change only these: src/lex.rs"));
        assert!(brief_for(&t[0], true).contains("not change files"));
    }
}
