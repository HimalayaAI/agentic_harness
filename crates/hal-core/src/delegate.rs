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

use crate::agent::{Agent, WorkspaceSnapshot};
use crate::events::{AgentEvent, ApprovalAnswer, EndReason, HelperInfo, HelperResult, NoticeLevel};
use crate::session::Record;
use async_trait::async_trait;
use hal_policy::{Grant, Mode};
use hal_proto::{Effects, Role, ToolDef};
use hal_tools::scope::{Scope, Scoped};
use hal_tools::{CallInfo, Tool, ToolCtx, ToolOutput, ToolSpec};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Mutex, oneshot};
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

/// One helper's part of the task.
#[derive(Debug, Clone)]
pub struct Task {
    pub label: String,
    pub brief: String,
    /// None: read-only.
    pub scope: Option<Arc<Scope>>,
}

impl Task {
    fn info(&self) -> HelperInfo {
        HelperInfo {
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
    detail: Option<String>,
    warnings: Vec<String>,
}

/// Relays one helper's events: progress for the UI, approvals one at a time
/// (the client shows one prompt), and the facts of its turn.
#[allow(clippy::too_many_arguments)]
async fn relay(
    mut rx: UnboundedReceiver<AgentEvent>,
    tx: UnboundedSender<AgentEvent>,
    id: String,
    index: usize,
    label: String,
    gate: Arc<Mutex<Vec<Grant>>>,
    cancel: CancellationToken,
) -> Seen {
    let mut seen = Seen::default();
    while let Some(ev) = rx.recv().await {
        match ev {
            AgentEvent::ToolStarted { name, summary, .. } => {
                seen.steps += 1;
                let _ = tx.send(AgentEvent::HelperProgress {
                    id: id.clone(),
                    index,
                    steps: seen.steps,
                    tool: name,
                    activity: summary,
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
                // Holds the prompt, and what was allowed for the session
                // while this helper waited for it.
                let mut granted = gate.lock().await;
                if cancel.is_cancelled() {
                    let _ = reply.send(ApprovalAnswer::Deny {
                        note: Some("interrupted".into()),
                    });
                    continue;
                }
                if granted.contains(&grant) {
                    let _ = reply.send(ApprovalAnswer::Session);
                    continue;
                }
                let (rtx, rrx) = oneshot::channel();
                let sent = tx.send(AgentEvent::ApprovalNeeded {
                    id: format!("{id}/{index}/{call}"),
                    summary,
                    reason: format!("helper '{label}': {reason}"),
                    detail,
                    grant: grant.clone(),
                    reply: rtx,
                });
                let answer = if sent.is_err() {
                    ApprovalAnswer::Deny {
                        note: Some("no client attached to approve".into()),
                    }
                } else {
                    tokio::select! {
                        a = rrx => a.unwrap_or(ApprovalAnswer::Deny { note: None }),
                        _ = cancel.cancelled() => ApprovalAnswer::Deny { note: Some("interrupted".into()) },
                    }
                };
                if answer == ApprovalAnswer::Session {
                    granted.push(grant);
                }
                let _ = reply.send(answer);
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

fn took(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

impl Agent {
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
        // would only evict each other's prompt cache.
        let parallel = if self.provider.label().contains("ollama") {
            1
        } else {
            tasks.len()
        };
        let slots = Arc::new(tokio::sync::Semaphore::new(parallel));
        let before = WorkspaceSnapshot::take(&self.ctx.workspace);
        let _ = tx.send(AgentEvent::HelpersStarted {
            id: call_id.to_string(),
            helpers: tasks.iter().map(Task::info).collect(),
            parallel,
        });
        let gate = Arc::new(Mutex::new(Vec::new()));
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
            let helper = self.helper(tools, budget, &t.brief, scope);
            let brief = brief_for(t, scope.is_none());
            let slots = slots.clone();
            let cancel = cancel.child_token();
            let (htx, hrx) = unbounded_channel();
            let relay = relay(
                hrx,
                tx.clone(),
                call_id.to_string(),
                i,
                t.label.clone(),
                gate.clone(),
                cancel.clone(),
            );
            async move {
                let run = async move {
                    let mut helper = helper;
                    let _slot = slots.acquire().await;
                    let r = helper.run_turn(&brief, &htx, &cancel).await;
                    drop(htx);
                    let last = match r {
                        EndReason::MaxIterations | EndReason::BudgetExhausted => {
                            helper.wrap_up(&cancel).await
                        }
                        _ => None,
                    };
                    (r, helper, last)
                };
                let ((reason, helper, last), seen) = tokio::join!(run, relay);
                (reason, helper, last, seen)
            }
        });
        let outs = futures::future::join_all(runs).await;

        let mut done = Delegated::default();
        let mut results = vec![];
        let mut text = String::new();
        let mut ok = 0;
        // Each helper's own edits, plus what its commands changed in files it
        // owns. Anything else moved for another reason (the user saved a
        // file): say so rather than credit a helper.
        let mut moved = before
            .map(|b| b.changed_since(&self.ctx.workspace))
            .unwrap_or_default();
        moved.retain(|p| !outs.iter().any(|(_, h, ..)| h.edited().contains(p)));
        for (i, (t, (reason, mut helper, last, seen))) in tasks.iter().zip(outs).enumerate() {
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
                outcome(reason, seen.detail.as_deref()),
                seen.steps,
                if seen.steps == 1 { "" } else { "s" }
            );
            if !changed.is_empty() {
                head.push_str(&format!(" · changed {}", changed.join(", ")));
            }
            text.push_str(&format!("{head}\n{}\n", report(&helper, last)));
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
        let out = if ok == 0 {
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
        assert_eq!(t[0].info().task, "Fix the lexer.");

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
