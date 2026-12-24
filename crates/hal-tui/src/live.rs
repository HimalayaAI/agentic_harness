//! The live app: adapts the agent loop's events onto the UI event bus
//! (`hal_ui::model`), handles keys, and renders through `hal_ui` screens so a
//! real session looks exactly like the mockups.

use crate::helpers::{self, Helpers};
use crate::input::Input;
use crate::palette;
use crate::trek_row;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use hal_core::{AgentEvent, ApprovalAnswer, EndReason, NoticeLevel, TurnFacts};
use hal_policy::{Grant, Mode, ModeCell};
use hal_proto::StreamDelta;
use hal_tools::TodoItem;
use hal_ui::model::*;
use hal_ui::screens::core::{self, HomeView, TrekItem, TrekPicker};
use hal_ui::sprites::Pose;
use hal_ui::term::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    Submit(String),
    /// `/batch <task>`: the main agent splits the task across helpers.
    Batch(String),
    /// Set up a scored research run for this goal.
    Research(String),
    /// Answer this question from sources, in the background.
    Study(String),
    Interrupt,
    Clear,
    Quit,
    /// `/claude [message]`: the next task goes to Claude.
    Claude(Option<String>),
    /// Continue a saved session (picked from the recent treks).
    Resume(std::path::PathBuf),
    /// `/model`: load the providers and their models.
    OpenModels,
    /// A model was chosen in the picker.
    PickModel(crate::models::Pick),
    /// Connect a provider from the picker's form.
    AddProvider(crate::models::NewProvider),
    /// Recent / favorites changed.
    SavePrefs(crate::models::Prefs),
    /// Load a live panel (`/skills`, `/settings`, …).
    OpenPanel(String, Option<String>),
    /// Make a change from a panel row: (panel, key, values).
    ApplyPanel(String, String, Vec<String>),
    /// Keep the turn on offer (or the last one) as a test case.
    SaveCase,
    /// `/effort LEVEL` (None: the model's default).
    Effort(Option<String>),
}

struct Pending {
    grant: Grant,
    reply: Option<oneshot::Sender<ApprovalAnswer>>,
    /// No "don't ask again" option (Commons saves): choice 1 declines.
    once_only: bool,
    /// The helper that asks (its place in the summit view).
    helper: Option<usize>,
}

/// The gateway budget for this user and team, from `hald`.
#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    pub team: String,
    pub email: String,
    pub role: String,
    pub user_spent: f64,
    pub user_cap: Option<f64>,
    pub team_spent: f64,
    pub team_cap: Option<f64>,
}

impl Budget {
    /// The tighter cap as (who, spent, cap, fraction used).
    pub fn binding(&self) -> Option<(String, f64, f64, f64)> {
        let mut best: Option<(String, f64, f64, f64)> = None;
        for (who, spent, cap) in [
            ("you".to_string(), self.user_spent, self.user_cap),
            (
                format!("team {}", self.team),
                self.team_spent,
                self.team_cap,
            ),
        ] {
            if let Some(c) = cap.filter(|c| *c > 0.0) {
                let f = spent / c;
                if best.as_ref().is_none_or(|b| f > b.3) {
                    best = Some((who, spent, c, f));
                }
            }
        }
        best
    }
}

/// Screens with no live data yet: shown as labelled previews.
const PREVIEWS: &[(&str, &str)] = &[
    ("model", "11_model_settings"),
    ("effort", "11_model_settings"),
    ("backend", "08_onboarding"),
    ("commons", "19_commons_browse"),
    ("mcp", "22_mcp_manager"),
    ("skills", "31_skills"),
    ("chiya", "27_batch_schedule"),
    ("settings", "39_settings_sharing"),
    ("admin", "12_admin_users"),
];

/// Commands from the design that don't exist yet: they say so instead of
/// showing sample data.
const NOT_BUILT: &[(&str, &str)] = &[(
    "pack",
    "Compacting the context on demand isn't in HAL yet.\nClaude models compact automatically near the limit; /clear starts fresh.",
)];

/// `/batch` and `/summit` tasks may span lines, unlike other commands.
fn is_batch(text: &str) -> bool {
    matches!(
        text.split_whitespace().next(),
        Some("/batch" | "/summit" | "/research")
    )
}

/// What the agent gets for a line the user sent: `/batch` (a queued one,
/// too) becomes the delegation request.
pub fn to_send(text: String) -> String {
    match text.strip_prefix("/batch ") {
        Some(task) => hal_core::delegate::batch_prompt(task.trim()),
        None => match text.strip_prefix("/research ") {
            Some(goal) => format!("{}\n\n{RESEARCH_NOTE}", goal.trim()),
            None => text,
        },
    }
}

const RESEARCH_NOTE: &str = "Set this up as a scored research run with the research_start tool; don't do the research yourself.\n\
1. Check what's already known (saved findings, the repo).\n\
2. Find or work out a command that prints `score: NUMBER` for this goal, and run it once to see that it works and how long it takes. \
If there is none, write a small scoring script and ask the user to review and commit it before going on.\n\
3. Call research_start with that command, the fewest files that make sense (never the scorer or its data), and sensible limits. \
Leave out every option you have no reason for; never create data or folders to fill one in.\n\
If the goal has no number to improve, say so, answer it as a normal research question, and mention that `/study` answers questions from checked sources.";

pub const BATCH_HELP: &str = "HAL splits the task into independent parts and hands each to a helper agent.\n\
The helpers run at the same time, each with a fresh context; HAL checks and combines their reports.\n\
Helpers that change files each own different files. HAL runs the repo's checks on everything at the end.\n\
e.g. /batch find every place we parse dates and list the formats each accepts";

pub const HELP: &str = "commands
  /model /effort /backend   model, effort, inference backend
  /context /budget /diff    context window, spend, changes since the last commit
  /commons /claude          Commons, the Claude Code bridge
  /eco /mcp                 connections (models, agents, data), MCP servers
  /batch <task>             split a task across helpers that run in parallel
  /research <goal>          improve a score over many tries, unattended
  /study <question>         answer a question from checked sources
                            (--papers, --web: search online too)
  /improve                  practise on test cases, tune HAL's lessons
  /case                     keep the last turn that taught HAL something
  /skills /chiya            skills, background jobs
  /plan /pack               plan mode, compaction
  /settings /yeti on|off    sharing settings, the mascot
  /mode [m] /status /clear /exit
keys
  ⏎ send (queued while HAL works) · ⇧⏎ ctrl+j newline · esc interrupt
  ⇧tab mode · ctrl+o expand thoughts · ctrl+t toggle plan · ctrl+g teams
  approvals: ↑↓ or a number to choose · ⏎ confirm · esc decline (type first to say why)
  helpers: tab picks one · ctrl+k stops it, or the one asking for approval · the rest go on";

pub struct Live {
    pub s: Session,
    pub home: HomeView,
    /// Left the home screen (a message was sent or a session resumed).
    pub started: bool,
    pub input: Input,
    pub mode: ModeCell,
    approval: Option<Pending>,
    /// Helpers running for a `delegate` call (the summit view), kept so the
    /// view comes back after an approval prompt.
    helpers: Option<Helpers>,
    pub queued: Vec<String>,
    /// The agent has the `delegate` tool (role and engine allow it).
    pub batch_on: bool,
    /// The agent can start research runs.
    pub research_on: bool,
    /// Turns can become test cases here.
    pub cases_on: bool,
    /// The test case on offer, and whether it was shown yet.
    case: Option<(crate::cases::Offer, bool)>,
    /// Finished studies (question, answer), shown between turns.
    pub arrived: Vec<(String, Vec<String>)>,
    /// Columns of the terminal when it was last drawn.
    cols: std::cell::Cell<i32>,
    pub frame: u32,
    pub focused: bool,
    pub reduce: bool,
    /// A full-screen preview opened by a slash command.
    pub view: Option<&'static str>,
    /// The model picker (`/model`), when open.
    pub model_picker: Option<crate::models::Picker>,
    /// Whether there's a model source (else /model shows the preview).
    pub models_on: bool,
    /// The open live panel.
    pub panel: Option<crate::panels::View>,
    /// Slash commands that are live panels.
    pub panel_names: Vec<String>,
    pub flash: Option<(String, Instant)>,
    pal_sel: usize,
    pal_closed: Option<String>,
    thinking: Option<(Instant, String)>,
    streaming: bool,
    text_buf: String,
    turn_start: Option<Instant>,
    turn_tokens: u64,
    /// What the session has cost so far, running helpers included.
    session_cost: f64,
    pub window: u64,
    pub admin: bool,
    /// Org functions the role hides (their slash commands are hidden too).
    pub hidden: Vec<String>,
    /// Org policy: the one layer that decides what this viewer may see.
    pub policy: hal_ui::policy::Policy,
    pub budget: Option<Budget>,
    budget_warned: u8,
    ctrl_c: Option<Instant>,
    tool_names: HashMap<String, String>,
    pub sandbox: bool,
    /// The stage growing or shrinking: (from rows, to rows, start).
    stage_anim: Option<(i32, i32, Instant)>,
    /// Modes this viewer's role may use, in ⇧tab order (all, until the
    /// gateway names the role).
    pub modes: Vec<Mode>,
    role_name: Option<String>,
    /// Saved sessions in this workspace (newest first) and their files.
    pub treks: Vec<(TrekItem, std::path::PathBuf)>,
    /// The trek menu, while open.
    picker: Option<TrekPicker>,
    /// The pending "route up to Claude?" answer.
    route_reply: Option<oneshot::Sender<hal_core::routing::EscalationAnswer>>,
    /// Workspace, to reload the treks each time the menu opens.
    pub ws: Option<std::path::PathBuf>,
    /// This session's log, left out of the menu.
    pub current_log: Option<std::path::PathBuf>,
}

/// How long the stage takes to grow or shrink.
const STAGE_ANIM: Duration = Duration::from_millis(320);
/// Rows of the idle "ready" strip under a finished conversation.
const STAGE_IDLE: i32 = 6;

fn idle_stage() -> StageView {
    StageView {
        pose: Pose::Idle,
        title: "◆ ready".into(),
        verb: "Ready".into(),
        target: String::new(),
        detail: "breathes and blinks as you type".into(),
        progress: None,
        footer: None,
        preview: vec![],
    }
}

/// Word-wrap to `width` display cells.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = vec![];
    for para in text.lines() {
        // Code keeps its indent, also where a line goes on below.
        let words = para.trim_start_matches(' ');
        let indent = (para.len() - words.len()).min(width / 2);
        let mut line = " ".repeat(indent);
        let mut w = indent;
        for word in words.split(' ') {
            let ww: usize = word.chars().map(|c| c.width().unwrap_or(0)).sum();
            if w > indent && w + 1 + ww > width {
                out.push(std::mem::replace(&mut line, " ".repeat(indent)));
                w = indent;
            }
            if w > indent {
                line.push(' ');
                w += 1;
            }
            line.push_str(word);
            w += ww;
        }
        out.push(line);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out
}

fn mmss(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}", s / 60, s % 60)
}

fn human_dur(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 60.0 {
        format!("{s:.1}s")
    } else {
        format!("{}m {}s", d.as_secs() / 60, d.as_secs() % 60)
    }
}

fn ktok(n: u64) -> String {
    if n >= 1000 {
        format!("{:.1}k tokens", n as f64 / 1000.0)
    } else {
        format!("{n} tokens")
    }
}

/// Plain error copy: what happened, then the next step.
pub fn error_copy(detail: Option<&str>) -> (String, String) {
    let d = detail.unwrap_or("the turn failed");
    let (kind, rest) = d.split_once(": ").unwrap_or(("", d));
    match kind {
        "Network" => (
            format!("Couldn't reach the model: {rest}"),
            "Check the network or the gateway (/status), then send again.".into(),
        ),
        "Auth" => (
            format!("The provider rejected the credentials: {rest}"),
            "Run `hal login`, or check ANTHROPIC_API_KEY, then send again.".into(),
        ),
        "RateLimited" | "Overloaded" => (
            format!("The model is busy: {rest}"),
            "HAL retried and gave up. Wait a minute, then send again.".into(),
        ),
        "TooLarge" => (
            format!("The request was too large: {rest}"),
            "/clear to start fresh, or ask about fewer files at once.".into(),
        ),
        _ => (
            d.to_string(),
            "Send again to retry, or /status to check the setup.".into(),
        ),
    }
}

fn stage_for(name: &str, args: &str) -> StageView {
    let pose = pose_for_tool(name);
    let info = pose.info();
    let word = info
        .verb
        .split(' ')
        .next()
        .unwrap_or(info.verb)
        .to_lowercase();
    let detail = match pose {
        Pose::Carve => "chiselling a new mani stone, line by line".to_string(),
        _ => info.blurb.to_string(),
    };
    StageView {
        pose,
        title: format!("◆ {word}"),
        verb: info.verb.to_string(),
        target: args.to_string(),
        detail,
        progress: None,
        footer: None,
        preview: vec![],
    }
}

fn thinking_stage() -> StageView {
    StageView {
        pose: Pose::Think,
        title: "◆ thinking".into(),
        verb: "Thinking".into(),
        target: String::new(),
        detail: "eyes up, thought cloud fills".into(),
        progress: None,
        footer: None,
        preview: vec![],
    }
}

/// "read src/x.py" → "src/x.py"; "bash: cargo test" → "cargo test".
pub(crate) fn args_from_summary(name: &str, summary: &str) -> String {
    let shown = display_name(name);
    for p in [
        format!("{shown} "),
        format!("{name} "),
        format!("{name}: "),
        format!("{shown}: "),
    ] {
        if let Some(r) = summary.strip_prefix(&p) {
            return r.trim().to_string();
        }
    }
    summary.to_string()
}

fn result_text(name: &str, ok: bool, preview: &str, ms: u64) -> String {
    let secs = format!("{:.1}s", ms as f64 / 1000.0);
    let first = preview.lines().next().unwrap_or("").trim();
    if !ok {
        // "PERMISSION_DENIED: …is a protected secret path" → the reason, short.
        if first.starts_with("USER_DECLINED") {
            return "declined".into();
        }
        let reason = first.split_once(": ").map_or(first, |(_, r)| r);
        let msg: String = reason.chars().take(48).collect();
        return if msg.is_empty() { "failed".into() } else { msg };
    }
    match display_name(name) {
        "bash" => {
            let code = first
                .strip_prefix("[exit=")
                .and_then(|r| r.split(' ').next())
                .unwrap_or("0");
            format!("exit {code} · {secs}")
        }
        "edit" | "write" => first
            .split(" (")
            .nth(1)
            .map(|r| r.trim_end_matches(')').to_string())
            .unwrap_or(secs),
        "read" => format!("{} lines", preview.lines().count().max(1)),
        _ => secs,
    }
}

fn todo_items(todos: &[TodoItem]) -> Vec<PlanItem> {
    todos
        .iter()
        .map(|t| PlanItem {
            text: t.content.clone(),
            state: match t.status.as_str() {
                "completed" => PlanState::Done,
                "in_progress" => PlanState::Active,
                _ => PlanState::Todo,
            },
        })
        .collect()
}

impl Live {
    pub fn new(mode: ModeCell, model: &str, cwd: &str, home: HomeView, sandbox: bool) -> Self {
        let mut s = Session::new(model, cwd);
        s.tasks_pinned = true;
        s.status.mode = format!("{} mode", mode.get().label());
        Live {
            s,
            home,
            started: false,
            input: Input::default(),
            mode,
            approval: None,
            helpers: None,
            queued: vec![],
            batch_on: true,
            research_on: true,
            cases_on: false,
            case: None,
            arrived: vec![],
            cols: std::cell::Cell::new(112),
            frame: 0,
            focused: true,
            reduce: crate::showcase::reduce_motion(),
            view: None,
            model_picker: None,
            models_on: false,
            panel: None,
            panel_names: vec![],
            flash: None,
            pal_sel: 0,
            pal_closed: None,
            thinking: None,
            streaming: false,
            text_buf: String::new(),
            turn_start: None,
            turn_tokens: 0,
            session_cost: 0.0,
            window: 200_000,
            admin: false,
            hidden: vec![],
            policy: hal_ui::policy::Policy::default(),
            budget: None,
            budget_warned: 0,
            ctrl_c: None,
            tool_names: HashMap::new(),
            sandbox,
            stage_anim: None,
            modes: vec![Mode::Ask, Mode::AcceptEdits, Mode::Plan, Mode::Auto],
            role_name: None,
            treks: vec![],
            picker: None,
            ws: None,
            current_log: None,
            route_reply: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.s.busy
    }

    /// Room for text in the transcript, as last drawn.
    fn text_width(&self) -> usize {
        (self.cols.get().min(112) - 6).max(20) as usize
    }

    pub fn say(&mut self, msg: impl Into<String>) {
        self.flash = Some((msg.into(), Instant::now()));
    }

    fn notice(&mut self, tone: Tone, title: impl Into<String>, body: impl Into<String>) {
        self.started = true;
        self.s.apply(UiEvent::Notice {
            tone,
            title: title.into(),
            body: body.into(),
        });
    }

    pub fn study_started(&mut self, r: Result<String, String>) {
        match r {
            Ok(_) => self.notice(
                Tone::Info,
                "Studying in the background",
                "The answer appears here when it's done; /study shows progress and can stop it.",
            ),
            Err(e) => self.notice(Tone::Warn, "The study didn't start", e),
        }
    }

    /// Animation frame to draw: frozen when unfocused or with reduced motion.
    pub fn tick(&mut self) {
        // Never into the middle of a turn's output.
        if !self.s.busy {
            for (q, a) in std::mem::take(&mut self.arrived) {
                self.started = true;
                let mut l = vec![format!("Study: {q}"), String::new()];
                for line in a {
                    if line.is_empty() {
                        l.push(String::new());
                    }
                    l.extend(wrap(&line, self.text_width()));
                }
                self.s.blocks.push(Block::Text(l));
            }
        }
        if self.focused && !self.reduce {
            self.frame = self.frame.wrapping_add(1);
        }
        if let Some(t0) = self.turn_start
            && self.s.busy
        {
            let el = t0.elapsed();
            self.s.status.timer = Some(mmss(el));
            let tokens = ktok(self.turn_tokens);
            if let Dock::Stage(st) = &mut self.s.dock {
                st.footer = Some(format!("{} · {tokens}", mmss(el)));
            }
        }
    }

    /// True while the stage grows or shrinks (the loop redraws faster).
    pub fn animating(&self) -> bool {
        matches!(self.stage_anim, Some((_, _, t0)) if t0.elapsed() < STAGE_ANIM)
    }

    fn animate_stage(&mut self, from: i32, to: i32) {
        self.stage_anim = (!self.reduce && self.focused).then(|| (from, to, Instant::now()));
    }

    /// Stage height now: eased between the animation's ends, else its end.
    fn stage_height(&self, rest: i32) -> i32 {
        match self.stage_anim {
            Some((from, to, t0)) => {
                let p = (t0.elapsed().as_secs_f64() / STAGE_ANIM.as_secs_f64()).min(1.0);
                let e = 1.0 - (1.0 - p).powi(3); // ease-out cubic
                (from as f64 + (to - from) as f64 * e).round() as i32
            }
            None => rest,
        }
    }

    /// Switch mode if the role allows it; every place that shows the mode
    /// (status bars, home card) follows.
    fn set_mode(&mut self, m: Mode) -> bool {
        if !self.modes.contains(&m) {
            let allowed: Vec<&str> = self.modes.iter().map(|m| m.label()).collect();
            let who = self.role_name.as_deref().unwrap_or("your role");
            self.say(format!(
                "{} mode isn't available to {who} · allowed: {}",
                m.label(),
                allowed.join(" · ")
            ));
            return false;
        }
        self.mode.set(m);
        self.s.status.mode = format!("{} mode", m.label());
        self.home.mode = mode_phrase(m).into();
        self.home.mode_label = format!("{} mode", m.label());
        true
    }

    /// The next allowed mode after the current one (⇧tab).
    fn next_mode(&self) -> Mode {
        let mut m = self.mode.get();
        for _ in 0..4 {
            m = m.next();
            if self.modes.contains(&m) {
                return m;
            }
        }
        self.mode.get()
    }

    pub fn begin_turn(&mut self, text: &str) {
        // Grow from the idle strip (or from nothing, on the first message).
        let from = if self.started { STAGE_IDLE } else { 3 };
        self.animate_stage(from, 14);
        self.started = true;
        self.s.apply(UiEvent::UserMessage(text.to_string()));
        self.s.apply(UiEvent::StageProgress(thinking_stage()));
        self.turn_start = Some(Instant::now());
        self.turn_tokens = 0;
        self.streaming = false;
        self.text_buf.clear();
    }

    /// One "Thought for Ns" per turn, as in the mockup: later thinking in
    /// the same turn adds its time and text to that block.
    fn end_thinking(&mut self) {
        if let Some((t0, text)) = self.thinking.take() {
            let secs = t0.elapsed().as_secs_f64();
            let lines = wrap(text.trim(), self.text_width());
            let turn_start = self
                .s
                .blocks
                .iter()
                .rposition(|b| matches!(b, Block::User(_)))
                .map_or(0, |i| i + 1);
            if let Some(Block::Thought {
                secs: s0,
                lines: l0,
            }) = self.s.blocks[turn_start..]
                .iter_mut()
                .find(|b| matches!(b, Block::Thought { .. }))
            {
                *s0 += secs;
                l0.extend(lines);
            } else {
                self.s.apply(UiEvent::ThinkingEnd {
                    secs,
                    summary: lines,
                });
            }
        }
    }

    fn stream_text(&mut self, delta: &str) {
        self.end_thinking();
        self.text_buf.push_str(delta);
        let lines = wrap(self.text_buf.trim_start_matches('\n'), self.text_width());
        if self.streaming
            && let Some(Block::Text(l)) = self.s.blocks.last_mut()
        {
            *l = lines;
        } else {
            self.s.blocks.push(Block::Text(lines));
            self.streaming = true;
        }
        if !matches!(&self.s.dock, Dock::Stage(st) if st.title == "◆ answering") {
            self.s.apply(UiEvent::StageProgress(StageView {
                pose: Pose::Think,
                title: "◆ answering".into(),
                verb: "Answering".into(),
                target: String::new(),
                detail: "writing it down".into(),
                progress: None,
                footer: None,
                preview: vec![],
            }));
        }
    }

    /// Fold an agent event into the UI; returns a queued message to send
    /// when a turn ends.
    pub fn on_agent_event(&mut self, ev: AgentEvent) -> Option<String> {
        match ev {
            AgentEvent::Delta(StreamDelta::Thinking { text }) => match &mut self.thinking {
                Some((_, t)) => t.push_str(&text),
                None => {
                    self.thinking = Some((Instant::now(), text));
                    self.s.apply(UiEvent::StageProgress(thinking_stage()));
                }
            },
            AgentEvent::Delta(StreamDelta::Text { text }) => self.stream_text(&text),
            AgentEvent::Delta(StreamDelta::Retrying {
                attempt, reason, ..
            }) => {
                self.say(format!("retrying ({attempt}): {reason}"));
            }
            AgentEvent::Delta(StreamDelta::Info { text }) => self.notice(Tone::Info, text, ""),
            AgentEvent::Delta(_) => {}
            AgentEvent::AssistantDone { .. } => {
                self.end_thinking();
                self.streaming = false;
                self.text_buf.clear();
            }
            AgentEvent::ToolStarted { id, name, summary } => {
                self.end_thinking();
                self.streaming = false;
                self.text_buf.clear();
                let args = args_from_summary(&name, &summary);
                self.tool_names.insert(id.clone(), name.clone());
                // An edit's diff was shown when it asked permission; its tool
                // line belongs above the diff, as in the mockup.
                let diff = if matches!(self.s.blocks.last(), Some(Block::Diff(_))) {
                    self.s.blocks.pop()
                } else {
                    None
                };
                self.s.apply(UiEvent::ToolCall {
                    id,
                    name: name.clone(),
                    args: args.clone(),
                });
                if let Some(d) = diff {
                    self.s.blocks.push(d);
                }
                self.s
                    .apply(UiEvent::StageProgress(stage_for(&name, &args)));
            }
            AgentEvent::ToolFinished {
                id,
                name,
                is_error,
                preview,
                ms,
            } => {
                let tone = if !is_error && matches!(display_name(&name), "write" | "edit") {
                    ResultTone::Ok
                } else {
                    ResultTone::Dim
                };
                self.s.apply(UiEvent::ToolResult {
                    id,
                    ok: !is_error,
                    result: result_text(&name, !is_error, &preview, ms),
                    cached: false,
                    tone,
                });
                if self.approval.is_none() {
                    self.s.apply(UiEvent::StageProgress(thinking_stage()));
                }
            }
            AgentEvent::HelpersStarted {
                id, helpers, stops, ..
            } => {
                self.end_thinking();
                let h = Helpers::new(id, &helpers, stops);
                let n = h.rows.len();
                self.s.apply(UiEvent::SummitStart {
                    note: format!(
                        "sending {n} helper{} up in parallel, each with its own context",
                        if n == 1 { "" } else { "s" }
                    ),
                    sherpas: h.rows.clone(),
                });
                self.helpers = Some(h);
            }
            AgentEvent::HelperProgress {
                index,
                steps,
                tool,
                activity,
                ..
            } => {
                if let Some(h) = &mut self.helpers {
                    h.progress(index, steps, &tool, &activity);
                    self.redraw_helpers();
                }
            }
            AgentEvent::HelperUsage {
                index,
                model,
                cost_usd,
                tokens,
                session_cost_usd,
                ..
            } => {
                if let Some(h) = &mut self.helpers {
                    self.turn_tokens += h.usage(index, model, cost_usd, tokens);
                    self.session_cost = session_cost_usd;
                    self.s.status.tokens = Some(if session_cost_usd > 0.0 {
                        format!(
                            "session ${session_cost_usd:.2}  ·  {}",
                            ktok(self.turn_tokens)
                        )
                    } else {
                        ktok(self.turn_tokens)
                    });
                    self.redraw_helpers();
                }
            }
            AgentEvent::HelpersFinished { results, ms, .. } => {
                let (note, sherpas) = helpers::done(&results, ms);
                self.s.blocks.push(Block::SummitDone { note, sherpas });
                self.helpers = None;
                self.s.status.tokens = None;
                if matches!(self.s.dock, Dock::Summit(_)) {
                    self.s.dock = Dock::None;
                }
            }
            AgentEvent::ApprovalNeeded {
                id,
                summary,
                reason,
                detail,
                grant,
                reply,
            } => {
                let helper = self.helpers.as_ref().and_then(|h| h.asking(&id));
                if let (Some(h), Some(i)) = (&self.helpers, helper)
                    && !h.running(i)
                {
                    // Asked just before the user stopped it.
                    return None;
                }
                self.end_thinking();
                // A Commons save shows the full text the team will see.
                let commons_save = summary.starts_with("save to Commons");
                if commons_save {
                    let mut lines = vec![];
                    for l in detail.lines() {
                        lines.extend(wrap(l, self.text_width()));
                        if l.is_empty() {
                            lines.push(String::new());
                        }
                    }
                    self.s.blocks.push(Block::Text(lines));
                }
                // A web address or the words of a search, in full: the card
                // would cut them short, and they can carry data out.
                let page = summary
                    .rfind("read web page ")
                    .map(|i| summary[i + "read web page ".len()..].to_string())
                    .or_else(|| {
                        let search = ["search papers for ", "search Wikipedia for "]
                            .iter()
                            .chain(&["search SearXNG for ", "search Brave Search for "])
                            .any(|s| summary.contains(s));
                        search.then(|| summary.clone())
                    });
                if let Some(url) = &page {
                    let url: Vec<char> = url.chars().collect();
                    self.s.blocks.push(Block::Text(
                        url.chunks(100).map(|c| c.iter().collect()).collect(),
                    ));
                }
                let is_edit = summary.starts_with("edit ")
                    || summary.starts_with("write ")
                    || summary.starts_with("create ");
                if is_edit
                    && detail
                        .lines()
                        .any(|l| l.starts_with("+ ") || l.starts_with("- "))
                {
                    // Old and new sides are numbered separately, as in a diff.
                    let (mut old_n, mut new_n) = (1u32, 1u32);
                    let lines: Vec<DiffLine> = detail
                        .lines()
                        .map(|l| {
                            let clean: String = l
                                .chars()
                                .filter(|c| {
                                    *c != hal_core::agent::EMPH_START
                                        && *c != hal_core::agent::EMPH_END
                                })
                                .collect();
                            let (kind, text) = match clean.get(..2) {
                                Some("+ ") => (DiffKind::Add, clean[2..].to_string()),
                                Some("- ") => (DiffKind::Del, clean[2..].to_string()),
                                _ => (DiffKind::Ctx, clean.get(2..).unwrap_or("").to_string()),
                            };
                            let n = match kind {
                                DiffKind::Del => {
                                    old_n += 1;
                                    old_n - 1
                                }
                                DiffKind::Add => {
                                    new_n += 1;
                                    new_n - 1
                                }
                                DiffKind::Ctx => {
                                    old_n += 1;
                                    new_n += 1;
                                    new_n - 1
                                }
                            };
                            DiffLine { kind, n, text }
                        })
                        .collect();
                    self.s.apply(UiEvent::DiffShown(lines));
                }
                let command = summary
                    .strip_prefix("bash: ")
                    .map(|_| format!("$ {}", detail.lines().next().unwrap_or("")));
                let title = if command.is_some() {
                    "HAL wants to run a shell command".to_string()
                } else if page.is_some() {
                    format!(
                        "HAL wants to read this page on {}",
                        grant.pattern.as_deref().unwrap_or("the web")
                    )
                } else {
                    format!("HAL wants to {summary}")
                };
                let yes = if command.is_some() {
                    "Yes, run it"
                } else {
                    "Yes, once"
                };
                self.s.apply(UiEvent::PermissionRequest(PermissionView {
                    route: None,
                    id,
                    title,
                    command,
                    detail: reason,
                    options: vec![
                        yes.to_string(),
                        format!("Yes, and don't ask again for {}", grant.describe()),
                        "No — tell HAL what to do instead".to_string(),
                    ],
                    selected: 0,
                    footer: if self.sandbox {
                        "sandbox: workspace-write · network: off".into()
                    } else {
                        "sandbox: off · runs on your machine as you".into()
                    },
                }));
                if commons_save && let Dock::Permission(p) = &mut self.s.dock {
                    p.title = "HAL wants to save this to your team's Commons".into();
                    p.options = vec![
                        "Yes, save it for my team".into(),
                        "No — tell HAL what to change".into(),
                    ];
                    p.footer =
                        "teammates will see the text above · trust t0 until someone verifies it"
                            .into();
                }
                if helper.is_some()
                    && let Dock::Permission(p) = &mut self.s.dock
                {
                    p.footer = format!("ctrl+k stops this helper · {}", p.footer);
                }
                self.approval = Some(Pending {
                    helper,
                    grant,
                    reply: Some(reply),
                    once_only: commons_save,
                });
            }
            AgentEvent::Usage {
                usage,
                context_tokens,
                session_cost_usd,
                ..
            } => {
                self.session_cost = session_cost_usd;
                self.turn_tokens +=
                    usage.input_tokens + usage.output_tokens + usage.cache_read_input_tokens;
                self.s.status.ctx = context_tokens as f64 / self.window.max(1) as f64;
            }
            AgentEvent::Todos(t) => {
                let activity = match &self.s.dock {
                    Dock::Stage(st) => st.title.trim_start_matches("◆ ").to_string(),
                    _ => "working".into(),
                };
                self.s.apply(UiEvent::PlanUpdate {
                    items: todo_items(&t),
                    hint: Some(format!("← {activity} now")),
                });
            }
            AgentEvent::Notice { level, text } => {
                let tone = match level {
                    NoticeLevel::Info => Tone::Info,
                    NoticeLevel::Warn => Tone::Warn,
                    NoticeLevel::Error => Tone::Bad,
                };
                self.notice(tone, text, "");
            }
            AgentEvent::EscalationNeeded { offer, reply } => {
                self.started = true;
                let cost = if offer.est_usd > 0.0 {
                    format!("≈ ${:.2}", offer.est_usd)
                } else {
                    "unpriced".into()
                };
                let budget = offer
                    .budget_left
                    .map(|b| format!(" · ${b:.2} left in this session's budget"))
                    .unwrap_or_default();
                let effort = offer
                    .effort
                    .as_deref()
                    .map(|e| format!(" · {e} effort"))
                    .unwrap_or_default();
                self.s.apply(UiEvent::PermissionRequest(PermissionView {
                    id: "route".into(),
                    title: format!("{}.", upper_first(&offer.reason)),
                    command: None,
                    detail: format!(
                        "Hybrid policy suggests sending this task to Claude{effort}{budget}."
                    ),
                    options: vec![
                        "Send this task to Claude".into(),
                        "Send to Claude, and don't ask again this session".into(),
                        "Keep it local".into(),
                        "Never offer Claude for this repo".into(),
                    ],
                    selected: 0,
                    footer: String::new(),
                    route: Some(RouteCard {
                        lanes: vec![
                            (
                                "local".into(),
                                offer.from_model.clone(),
                                "free".into(),
                                "keeps everything on this machine".into(),
                            ),
                            (
                                "claude".into(),
                                offer.to_model.clone(),
                                cost,
                                "starts from a brief, not your transcript".into(),
                            ),
                        ],
                        leaves: offer.leaves.clone(),
                    }),
                }));
                self.s.status.activity = "waiting for you".into();
                self.s.status.attention = true;
                self.route_reply = Some(reply);
            }
            AgentEvent::LaneChanged {
                lane,
                model,
                reason,
            } => {
                self.s.model = model.clone();
                let title = match lane {
                    hal_core::routing::Lane::Claude => format!("Routed to Claude · {model}"),
                    hal_core::routing::Lane::Local => format!("Back on the local model · {model}"),
                };
                self.notice(Tone::Hal, title, upper_first(&reason));
            }
            AgentEvent::EscalationSuggested { reason } => {
                self.notice(
                    Tone::Hal,
                    "This task may need Claude",
                    format!("{reason}. Route up with --backend anthropic, or /clear and simplify."),
                );
            }
            AgentEvent::TurnEnded {
                reason,
                detail,
                facts,
            } => {
                self.end_thinking();
                self.streaming = false;
                self.text_buf.clear();
                self.approval = None;
                self.finish_turn(reason, detail, &facts);
                if !self.queued.is_empty() {
                    return Some(self.queued.remove(0));
                }
            }
        }
        None
    }

    fn finish_turn(&mut self, reason: EndReason, detail: Option<String>, facts: &TurnFacts) {
        let el = self
            .turn_start
            .take()
            .map(|t| t.elapsed())
            .unwrap_or_default();
        match reason {
            EndReason::Done => {
                if let Some(d) = detail {
                    self.notice(Tone::Warn, d, "");
                }
                if !facts.changed.is_empty() {
                    let headline = self
                        .s
                        .blocks
                        .iter()
                        .rev()
                        .find_map(|b| match b {
                            Block::Text(l) => l.first().cloned(),
                            _ => None,
                        })
                        .map(|h| core::fit(&h, 70))
                        .unwrap_or_else(|| "Done.".into());
                    let mut notes = vec![];
                    if facts.unverified {
                        notes.push("not verified: nothing ran after the last change".to_string());
                    }
                    notes.push("/diff to review the changes".to_string());
                    let card = SummitCard {
                        elapsed: human_dur(el),
                        tokens: ktok(self.turn_tokens),
                        headline,
                        files_changed: facts.changed.len() as u32,
                        added: facts.diffstat.iter().map(|d| d.added as u32).sum(),
                        removed: facts.diffstat.iter().map(|d| d.removed as u32).sum(),
                        tests: facts.last_check.as_ref().map(|c| {
                            if c.ok {
                                format!("check passed: {}", core::fit(&c.command, 30))
                            } else {
                                format!("check FAILED: {}", core::fit(&c.command, 30))
                            }
                        }),
                        table: None,
                        notes,
                    };
                    // The card goes above HAL's closing words, as in the mockup.
                    let at = self
                        .s
                        .blocks
                        .iter()
                        .rposition(|b| matches!(b, Block::Text(_)))
                        .filter(|&i| i + 1 == self.s.blocks.len())
                        .unwrap_or(self.s.blocks.len());
                    self.s.blocks.insert(at, Block::Card(card));
                    self.s.apply(UiEvent::FilesTouched(
                        facts.changed.iter().take(4).cloned().collect(),
                    ));
                }
            }
            EndReason::Interrupted => self.notice(
                Tone::Warn,
                "Interrupted",
                "Nothing was lost. Tell HAL what to do instead.",
            ),
            EndReason::Error => {
                let (t, b) = error_copy(detail.as_deref());
                self.notice(Tone::Bad, t, b);
            }
            EndReason::BudgetExhausted => self.notice(
                Tone::Bad,
                format!("Budget reached: {}", detail.unwrap_or_default()),
                "The conversation is kept. Once the budget is raised, send a message to continue.",
            ),
            EndReason::Refusal => self.notice(
                Tone::Bad,
                format!(
                    "The model declined this request ({})",
                    detail.unwrap_or_default()
                ),
                "Rephrase it, or narrow what you're asking for.",
            ),
            EndReason::MaxIterations => self.notice(
                Tone::Warn,
                "Stopped at the step limit for one turn",
                "Tell HAL how to continue, or narrow the task.",
            ),
            EndReason::NeedsInput => {
                self.notice(Tone::Warn, "HAL needs input", detail.unwrap_or_default())
            }
            EndReason::DenialLimit => self.notice(
                Tone::Bad,
                "This guest session has ended",
                detail.unwrap_or_default(),
            ),
        }
        self.s.apply(UiEvent::TurnEnd);
        self.animate_stage(14, STAGE_IDLE);
        self.show_case();
    }

    /// A turn turned out to make a good test case (None: not any more).
    pub fn offer_case(&mut self, o: Option<crate::cases::Offer>) {
        self.case = o.map(|o| (o, false));
        self.show_case();
    }

    /// Mention the offer once, between turns: HAL's answer isn't cut up.
    fn show_case(&mut self) {
        let Some((o, shown)) = self.case.as_mut().filter(|c| !c.1 && !self.s.busy) else {
            return;
        };
        *shown = true;
        let mut lines = o.lines.clone();
        let first = lines.remove(0);
        self.notice(
            Tone::Info,
            "Keep this as a test case for /improve? ctrl+s or /case saves it",
            first,
        );
        let w = self.text_width();
        let lines = lines.iter().flat_map(|l| wrap(l, w)).collect();
        self.s.blocks.push(Block::Text(lines));
    }

    pub fn case_saved(&mut self, r: Result<String, String>) {
        match r {
            Ok(m) => {
                self.case = None;
                self.say(m);
            }
            Err(e) => self.say(e),
        }
    }

    /// New gateway numbers. Warns once at 80% and once at 100% of the tighter cap.
    pub fn set_budget(&mut self, b: Budget) {
        // /admin is for admins and team leads, as the policy decides.
        if let Some(role) = hal_ui::kit::Role::parse(&b.role) {
            let user = b.email.split('@').next().unwrap_or("").to_string();
            let team = hal_ui::policy::team_id(&b.team);
            let v = hal_ui::policy::Viewer {
                user,
                role,
                teams: vec![team.clone()],
                active: team,
            };
            self.admin = self.policy.can_admin(&v);
            let modes: Vec<Mode> = self
                .policy
                .allowed_modes(role)
                .iter()
                .filter_map(|m| parse_mode(m))
                .collect();
            if !modes.is_empty() {
                self.modes = modes;
                self.role_name = Some(format!("{}s", b.role.to_lowercase()));
                if !self.modes.contains(&self.mode.get()) {
                    let m = self.modes[0];
                    self.set_mode(m);
                    self.say(format!(
                        "{} mode · set by your role ({})",
                        m.label(),
                        b.role
                    ));
                }
            }
        }
        if !b.email.is_empty() {
            self.home.member = b.email.clone();
            self.home.member_note = format!("  · {} · {}", b.role, b.team);
        }
        if let Some((who, spent, cap, frac)) = b.binding() {
            let level = if frac >= 1.0 {
                100
            } else if frac >= 0.8 {
                80
            } else {
                0
            };
            if level > self.budget_warned {
                self.budget_warned = level;
                if level == 100 {
                    self.notice(
                        Tone::Bad,
                        format!("Monthly budget used up ({who}: ${spent:.2} of ${cap:.2})"),
                        "New requests are refused until an admin raises it.",
                    );
                } else {
                    self.notice(
                        Tone::Warn,
                        format!(
                            "{:.0}% of the monthly budget used ({who}: ${spent:.2} of ${cap:.2})",
                            frac * 100.0
                        ),
                        "/budget for details.",
                    );
                }
            }
        }
        self.budget = Some(b);
    }

    pub fn answer_approval(&mut self, choice: usize) {
        if let Some(reply) = self.route_reply.take() {
            use hal_core::routing::EscalationAnswer as E;
            let (ans, label) = match choice {
                0 => (E::Once, "sending this task to Claude"),
                1 => (E::Session, "sending tasks to Claude for this session"),
                3 => (E::NeverHere, "Claude won't be offered for this repo again"),
                _ => (E::Keep, "kept local"),
            };
            let _ = reply.send(ans);
            self.s.apply(UiEvent::PermissionAnswer {
                id: "route".into(),
                choice,
            });
            self.s.apply(UiEvent::StageProgress(thinking_stage()));
            self.s.status.attention = false;
            self.say(label);
            return;
        }
        let Some(mut p) = self.approval.take() else {
            return;
        };
        let (ans, label) = match choice {
            0 => (ApprovalAnswer::Once, "approved once".to_string()),
            1 if !p.once_only => (
                ApprovalAnswer::Session,
                format!("approved for this session: {}", p.grant.describe()),
            ),
            _ => {
                let note = self.input.take();
                let note = (!note.trim().is_empty()).then(|| note.trim().to_string());
                (ApprovalAnswer::Deny { note }, "declined".to_string())
            }
        };
        if let Some(r) = p.reply.take() {
            let _ = r.send(ans);
        }
        if let Dock::Permission(pv) = &self.s.dock {
            let id = pv.id.clone();
            self.s.apply(UiEvent::PermissionAnswer { id, choice });
        }
        match &self.helpers {
            Some(h) => self.s.dock = Dock::Summit(h.rows.clone()),
            None => self.s.apply(UiEvent::StageProgress(thinking_stage())),
        }
        self.say(label);
    }

    /// The summit view shows the helpers' latest state (unless an approval
    /// prompt has its place).
    fn redraw_helpers(&mut self) {
        if let (Some(h), Dock::Summit(v)) = (&self.helpers, &mut self.s.dock) {
            v.clone_from(&h.rows);
        }
    }

    /// ctrl+k: stop the helper whose approval prompt is up, else the one
    /// chosen with tab. Without either, nothing stops: the key is easy to
    /// press by habit while typing.
    fn stop_helper(&mut self) {
        let asking = self.approval.as_ref().and_then(|p| p.helper);
        let Some(h) = &mut self.helpers else {
            return;
        };
        let Some(i) = asking.or(h.focus()) else {
            if self.approval.is_none() {
                self.say("tab picks a helper, then ctrl+k stops it");
            }
            return;
        };
        let msg = h.stop(i);
        if asking.is_some() {
            // Its prompt has nobody waiting for the answer any more.
            self.approval = None;
            self.s.status.attention = false;
            self.s.dock = Dock::Summit(h.rows.clone());
        }
        self.redraw_helpers();
        self.say(msg);
    }

    fn palette_items(&self) -> Option<Vec<palette::Item>> {
        if self.approval.is_some() || self.pal_closed.as_deref() == Some(self.input.text.as_str()) {
            return None;
        }
        palette::items_for(&self.input.text, self.admin)
            .map(|v| palette::without_hidden(v, &self.hidden))
            .filter(|v| !v.is_empty())
    }

    pub fn on_key(&mut self, k: KeyEvent) -> Action {
        if k.kind != KeyEventKind::Press {
            return Action::None;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        // A preview screen: esc or q goes back.
        if self.view.is_some() {
            if matches!(k.code, KeyCode::Esc | KeyCode::Char('q'))
                || ctrl && k.code == KeyCode::Char('g')
            {
                self.view = None;
            }
            return Action::None;
        }
        // A live panel has the keyboard.
        if let Some(v) = self.panel.as_mut() {
            return match v.on_key(k) {
                crate::panels::PanelKey::Close => {
                    self.panel = None;
                    Action::None
                }
                crate::panels::PanelKey::Apply { key, values } => {
                    Action::ApplyPanel(v.name.clone(), key, values)
                }
                crate::panels::PanelKey::None => Action::None,
            };
        }
        // The model picker has the keyboard.
        if let Some(p) = self.model_picker.as_mut() {
            use crate::models::PickerAction as P;
            return match p.on_key(k) {
                P::None => Action::None,
                P::Close => {
                    self.model_picker = None;
                    Action::None
                }
                P::Choose(pick) => {
                    self.model_picker = None;
                    Action::PickModel(pick)
                }
                P::Add(np) => Action::AddProvider(np),
                P::SavePrefs => Action::SavePrefs(p.prefs.clone()),
            };
        }
        // The trek menu (← on the home screen) has the keyboard.
        if self.picker.is_some() {
            return self.picker_key(k, ctrl);
        }
        // ← on an empty prompt opens the treks, at home or in a session.
        if k.code == KeyCode::Left
            && self.input.text.is_empty()
            && self.approval.is_none()
            && (!self.treks.is_empty() || self.ws.is_some())
        {
            self.open_treks();
            return Action::None;
        }
        // The permission card has the keyboard: arrows or a number choose,
        // enter confirms, esc declines. Letters only type a note.
        if self.approval.is_some() || self.route_reply.is_some() {
            let n = match &self.s.dock {
                Dock::Permission(p) => p.options.len(),
                _ => 3,
            };
            let sel = match &self.s.dock {
                Dock::Permission(p) => p.selected,
                _ => 0,
            };
            match k.code {
                KeyCode::Up => self
                    .s
                    .apply(UiEvent::PermissionSelect(sel.saturating_sub(1))),
                KeyCode::Down => self
                    .s
                    .apply(UiEvent::PermissionSelect((sel + 1).min(n - 1))),
                KeyCode::Char(c @ '1'..='9') if (c as usize - '1' as usize) < n => self
                    .s
                    .apply(UiEvent::PermissionSelect(c as usize - '1' as usize)),
                KeyCode::Enter => self.answer_approval(sel),
                // Esc declines a permission; for routing it keeps the task local.
                KeyCode::Esc if self.route_reply.is_some() => self.answer_approval(2),
                KeyCode::Esc => self.answer_approval(n - 1),
                KeyCode::Char('c') if ctrl => return Action::Interrupt,
                KeyCode::Char('k') if ctrl => self.stop_helper(),
                KeyCode::Backspace => self.input.backspace(),
                KeyCode::Char(c) if !ctrl => self.input.insert(c),
                _ => {}
            }
            return Action::None;
        }
        // Slash palette.
        if let Some(items) = self.palette_items() {
            let n = items.len();
            let sel = self.pal_sel.min(n - 1);
            match k.code {
                KeyCode::Up => {
                    self.pal_sel = sel.checked_sub(1).unwrap_or(n - 1);
                    return Action::None;
                }
                KeyCode::Down => {
                    self.pal_sel = (sel + 1) % n;
                    return Action::None;
                }
                KeyCode::Tab => {
                    self.input.clear();
                    self.input.insert_str(&items[sel].completion);
                    self.pal_sel = 0;
                    return Action::None;
                }
                KeyCode::Enter if !shift => {
                    let it = &items[sel];
                    let typed = self.input.text.trim().to_string();
                    if it.runnable || typed == it.completion.trim() {
                        let cmd = it.completion.trim().to_string();
                        self.input.clear();
                        self.pal_sel = 0;
                        return self.slash(&cmd);
                    }
                    self.input.clear();
                    self.input.insert_str(&it.completion);
                    self.pal_sel = 0;
                    return Action::None;
                }
                KeyCode::Esc => {
                    self.pal_closed = Some(self.input.text.clone());
                    return Action::None;
                }
                _ => {}
            }
        }
        match k.code {
            KeyCode::Char('c') if ctrl => {
                if self.s.busy {
                    return Action::Interrupt;
                }
                if !self.input.text.is_empty() {
                    self.input.clear();
                    return Action::None;
                }
                if self
                    .ctrl_c
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                {
                    return Action::Quit;
                }
                self.ctrl_c = Some(Instant::now());
                self.say("press ctrl+c again to exit");
            }
            KeyCode::Char('d') if ctrl && self.input.text.is_empty() => return Action::Quit,
            KeyCode::Char('o') if ctrl => self.s.expand = !self.s.expand,
            KeyCode::Char('t') if ctrl => self.s.show_plan = !self.s.show_plan,
            KeyCode::Char('g') if ctrl => {
                if self.panel_names.iter().any(|n| n == "settings") {
                    self.panel = Some(crate::panels::View::new("settings"));
                    return Action::OpenPanel("settings".into(), None);
                }
                self.view = Some("38_member_teams");
            }
            KeyCode::Char('s') if ctrl => {
                if self.case.is_some() {
                    return Action::SaveCase;
                }
                self.say("no test case on offer");
            }
            KeyCode::Char('j') if ctrl => self.input.insert('\n'),
            KeyCode::Char('u') if ctrl => self.input.clear(),
            KeyCode::Char('w') if ctrl => self.input.delete_word(),
            KeyCode::Char('k') if ctrl => self.stop_helper(),
            KeyCode::Tab => {
                if let Some(h) = &mut self.helpers {
                    h.focus_next();
                    self.redraw_helpers();
                }
            }
            KeyCode::BackTab => {
                let m = self.next_mode();
                if m == self.mode.get() {
                    self.say(format!("{} mode is the only mode for your role", m.label()));
                } else if self.set_mode(m) {
                    self.say(format!("mode: {}", mode_help(m)));
                }
            }
            KeyCode::Esc => {
                if self.s.busy {
                    return Action::Interrupt;
                }
            }
            KeyCode::Enter if shift || k.modifiers.contains(KeyModifiers::ALT) => {
                self.input.insert('\n')
            }
            KeyCode::Enter => {
                let text = self.input.text.trim().to_string();
                if text.is_empty() {
                    return Action::None;
                }
                if text.starts_with('/') && (!text.contains('\n') || is_batch(&text)) {
                    self.input.take();
                    return self.slash(&text);
                }
                let text = self.input.take();
                if self.s.busy {
                    self.queued.push(text);
                    self.say(format!(
                        "queued ({}) · sent when HAL finishes",
                        self.queued.len()
                    ));
                    return Action::None;
                }
                return Action::Submit(text);
            }
            KeyCode::Backspace => self.input.backspace(),
            KeyCode::Delete => self.input.delete(),
            KeyCode::Left => self.input.left(),
            KeyCode::Right => self.input.right(),
            KeyCode::Home => self.input.home(),
            KeyCode::End => self.input.end(),
            KeyCode::Up => self.input.history_prev(),
            KeyCode::Down => self.input.history_next(),
            KeyCode::Char(c) if !ctrl => {
                self.input.insert(c);
                self.pal_sel = 0;
            }
            _ => {}
        }
        Action::None
    }

    fn slash(&mut self, cmd: &str) -> Action {
        let mut parts = cmd.split_whitespace();
        let name = parts.next().unwrap_or("").trim_start_matches('/');
        let arg = parts.next();
        // Everything after the command (a search can be several words).
        let rest = cmd
            .trim_start()
            .split_once(char::is_whitespace)
            .map(|(_, r)| r.trim().to_string())
            .filter(|r| !r.is_empty());
        if (name == "model" || name == "backend") && self.models_on {
            self.model_picker = Some(crate::models::Picker::default());
            return Action::OpenModels;
        }
        if name == "effort" && arg.is_none() && !self.panel_names.is_empty() {
            self.say("/effort low|medium|high|max, or default: how hard Claude thinks (local models ignore it)");
            return Action::None;
        }
        if name == "effort"
            && let Some(level) = arg
        {
            let level = level.trim().to_lowercase();
            if level == "default" || level == "auto" {
                self.say("effort: the model's default, from the next request");
                return Action::Effort(None);
            }
            if !["low", "medium", "high", "max"].contains(&level.as_str()) {
                self.say("effort is low, medium, high, max or default");
                return Action::None;
            }
            self.say(format!(
                "effort: {level}, from the next request (Claude models; local models ignore it)"
            ));
            return Action::Effort(Some(level));
        }
        // With a question or goal these start something; alone, the panel.
        let starts = matches!(name, "study" | "research") && rest.is_some();
        if !starts && self.panel_names.iter().any(|n| n == name) {
            self.panel = Some(crate::panels::View::new(name).with_arg(rest.clone()));
            return Action::OpenPanel(name.to_string(), rest);
        }
        if let Some(what) = NOT_BUILT.iter().find(|(n, _)| *n == name).map(|(_, w)| *w) {
            self.notice(Tone::Info, format!("/{name} isn't built yet"), what);
            return Action::None;
        }
        if let Some((_, screen)) = PREVIEWS.iter().find(|(n, _)| *n == name) {
            if name == "admin" && !self.admin {
                self.notice(
                    Tone::Warn,
                    "Needs admin approval",
                    "Your role can't open the admin console. Ask an admin, or use the web console if you are one.",
                );
                return Action::None;
            }
            self.view = Some(screen);
            return Action::None;
        }
        match name {
            "help" | "?" => self.notice(Tone::Info, "Commands and keys", HELP),
            "exit" | "quit" | "q" => return Action::Quit,
            "clear" | "new" => {
                if self.s.busy {
                    self.say("can't clear while working; esc first");
                } else {
                    self.s.blocks.clear();
                    self.s.status.ctx = 0.0;
                    self.started = false;
                    self.case = None;
                    return Action::Clear;
                }
            }
            "treks" | "resume" => {
                self.open_treks();
            }
            "claude" => {
                if self.s.busy {
                    self.say("HAL is working · /claude applies to your next task");
                }
                let msg = arg
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_string);
                return Action::Claude(msg);
            }
            "batch" | "summit" => {
                let task = rest.as_deref().unwrap_or("");
                if task.is_empty() {
                    self.notice(Tone::Info, "/batch <task>", BATCH_HELP);
                } else if !self.batch_on {
                    self.notice(
                        Tone::Warn,
                        "/batch isn't available here",
                        "It needs HAL's own engine, and on an org plan your role needs the \"Helper agents\" function.",
                    );
                } else if self.s.busy {
                    self.queued.push(format!("/batch {task}"));
                    self.say(format!(
                        "queued ({}) · sent when HAL finishes",
                        self.queued.len()
                    ));
                } else {
                    return Action::Batch(task.to_string());
                }
            }
            "research" if rest.is_some() => {
                let goal = rest.as_deref().unwrap_or("");
                if !self.research_on {
                    self.notice(
                        Tone::Warn,
                        "/research isn't available here",
                        "It needs HAL's own engine and the sandbox (the `bubblewrap` package), and on an org plan your role needs the \"Research runs\" function.",
                    );
                } else if self.s.busy {
                    self.queued.push(format!("/research {goal}"));
                    self.say(format!(
                        "queued ({}) · sent when HAL finishes",
                        self.queued.len()
                    ));
                } else {
                    return Action::Research(goal.to_string());
                }
            }
            "case" => {
                if self.cases_on {
                    return Action::SaveCase;
                }
                self.notice(
                    Tone::Warn,
                    "/case isn't available here",
                    "It needs a git repo, the sandbox, HAL's own engine, and \"offer test cases\" on in /settings.",
                );
            }
            "study" if rest.is_some() => {
                if self.panel_names.iter().any(|n| n == "study") {
                    return Action::Study(rest.unwrap_or_default());
                }
                self.notice(
                    Tone::Warn,
                    "/study isn't available here",
                    "On an org plan your role needs the \"Studies\" function.",
                );
            }
            "plan" => {
                if self.set_mode(Mode::Plan) {
                    self.say(
                        "plan mode: HAL explores and proposes a plan before changing anything",
                    );
                }
            }
            "mode" => match arg.and_then(parse_mode) {
                Some(m) => {
                    if self.set_mode(m) {
                        self.say(format!("mode: {}", mode_help(m)));
                    }
                }
                None => {
                    let allowed: Vec<&str> = self.modes.iter().map(|m| m.label()).collect();
                    self.say(format!("modes: {} (⇧tab cycles)", allowed.join(" · ")));
                }
            },
            "yeti" => {
                let on = arg.map(|a| a != "off").unwrap_or(!self.s.yeti);
                self.s.yeti = on;
                self.home.yeti = on;
                self.s.status.yeti_on = on;
                self.say(if on {
                    "yeti on"
                } else {
                    "yeti off · plain output"
                });
            }
            "expand" => self.s.expand = !self.s.expand,
            "todos" => self.s.show_plan = true,
            "context" => {
                let pct = self.s.status.ctx * 100.0;
                self.notice(
                    Tone::Info,
                    format!(
                        "Context {:.0}% used · {}",
                        pct,
                        core::ctx_bar(self.s.status.ctx)
                    ),
                    format!(
                        "{}K of {}K tokens. Old turns are compacted automatically as it fills.",
                        (self.s.status.ctx * self.window as f64 / 1000.0) as u64,
                        self.window / 1000
                    ),
                );
            }
            "budget" => match self.budget.clone() {
                None => self.notice(
                    Tone::Info,
                    "No gateway budget",
                    "This session isn't using a HAL gateway. `hal login` connects one.",
                ),
                Some(b) => {
                    let line = |who: &str, spent: f64, cap: Option<f64>| match cap {
                        Some(c) if c > 0.0 => {
                            format!("{who} ${spent:.2} of ${c:.2} ({:.0}%)", spent / c * 100.0)
                        }
                        _ => format!("{who} ${spent:.2} (no cap)"),
                    };
                    self.notice(
                        Tone::Info,
                        format!(
                            "Budget this month · {}",
                            line("you", b.user_spent, b.user_cap)
                        ),
                        line(&format!("team {}", b.team), b.team_spent, b.team_cap),
                    );
                }
            },
            "diff" => {
                let d = git_diff_lines(&self.home_cwd_abs());
                self.started = true;
                self.s.blocks.push(Block::Text(d));
            }
            "status" => self.notice(
                Tone::Info,
                format!("{} · {}", self.s.model, self.s.status.mode),
                format!(
                    "sandbox {} · context {:.0}% · ${:.2} this session",
                    if self.sandbox { "on" } else { "off" },
                    self.s.status.ctx * 100.0,
                    self.session_cost
                ),
            ),
            other => self.say(format!("unknown command /{other} · /help lists them")),
        }
        Action::None
    }

    fn home_cwd_abs(&self) -> String {
        let c = &self.s.cwd;
        match (c.strip_prefix("~/"), dirs_home()) {
            (Some(rest), Some(h)) => format!("{h}/{rest}"),
            _ => c.clone(),
        }
    }

    /// Open the trek menu, from home or from inside a session. The list is
    /// reloaded so the session just left shows up and this one doesn't.
    pub fn open_treks(&mut self) {
        if self.s.busy {
            self.say("HAL is working · treks open once it finishes (esc stops it)");
            return;
        }
        if let Some(ws) = &self.ws {
            let skip = self
                .current_log
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned());
            self.treks = crate::load_treks(ws, skip.as_deref(), 50);
            self.home.recent = self.treks.iter().take(3).map(|t| trek_row(&t.0)).collect();
        }
        if self.treks.is_empty() {
            self.say("no other treks in this workspace yet");
            return;
        }
        self.picker = Some(TrekPicker {
            items: self.treks.iter().map(|t| t.0.clone()).collect(),
            ..Default::default()
        });
    }

    /// Forget the transcript on screen before another session is replayed.
    pub fn reset_session(&mut self, log: std::path::PathBuf) {
        self.s.blocks.clear();
        self.s.dock = Dock::None;
        self.s.busy = false;
        self.s.status.ctx = 0.0;
        self.s.status.timer = None;
        self.queued.clear();
        self.case = None;
        self.thinking = None;
        self.streaming = false;
        self.text_buf.clear();
        self.turn_start = None;
        self.stage_anim = None;
        self.current_log = Some(log);
    }

    /// Keys in the trek menu: type to filter, ↑↓ choose, ⏎ resume, esc
    /// close, ctrl+x twice deletes the selected trek's log.
    fn picker_key(&mut self, k: KeyEvent, ctrl: bool) -> Action {
        let Some(p) = self.picker.as_mut() else {
            return Action::None;
        };
        let n = p.filtered().len();
        if ctrl && k.code == KeyCode::Char('x') {
            if !p.armed {
                p.armed = n > 0;
                return Action::None;
            }
            p.armed = false;
            if let Some(i) = p.selected() {
                let path = self.treks[i].1.clone();
                match std::fs::remove_file(&path) {
                    Ok(()) => {
                        let title = self.treks.remove(i).0.title;
                        p.items.remove(i);
                        p.sel = p.sel.min(p.filtered().len().saturating_sub(1));
                        self.home.recent =
                            self.treks.iter().take(3).map(|t| trek_row(&t.0)).collect();
                        self.say(format!("deleted trek “{}”", core::fit(&title, 60)));
                    }
                    Err(e) => self.say(format!("couldn't delete that trek: {e}")),
                }
            }
            return Action::None;
        }
        if p.armed {
            // Any other key keeps the trek.
            p.armed = false;
            return Action::None;
        }
        match k.code {
            KeyCode::Esc if !p.query.is_empty() => {
                p.query.clear();
                p.sel = 0;
            }
            KeyCode::Esc | KeyCode::Right => self.picker = None,
            KeyCode::Char('c') if ctrl => self.picker = None,
            KeyCode::Up if n > 0 => p.sel = (p.sel + n - 1) % n,
            KeyCode::Down | KeyCode::Tab if n > 0 => p.sel = (p.sel + 1) % n,
            KeyCode::PageUp => p.sel = p.sel.saturating_sub(5),
            KeyCode::PageDown if n > 0 => p.sel = (p.sel + 5).min(n - 1),
            KeyCode::Enter => {
                if let Some(i) = p.selected() {
                    self.picker = None;
                    return Action::Resume(self.treks[i].1.clone());
                }
            }
            KeyCode::Backspace => {
                p.query.pop();
                p.sel = 0;
            }
            KeyCode::Char(c) if !ctrl => {
                p.query.push(c);
                p.sel = 0;
            }
            _ => {}
        }
        Action::None
    }

    /// A notice from session setup (e.g. a blocked MCP tool), shown on the
    /// home screen's flash line and kept in the transcript.
    pub fn startup_note(&mut self, text: &str) {
        let tone = if text.contains("BLOCKED") {
            Tone::Bad
        } else {
            Tone::Warn
        };
        self.s.blocks.push(Block::Notice {
            tone,
            title: text.to_string(),
            body: String::new(),
        });
        self.say(text.to_string());
    }

    /// The input as one line (newlines shown as ⏎) and the cursor's char
    /// index in that line.
    fn shown_input(&self) -> (String, Option<usize>) {
        let show = |s: &str| s.replace('\n', " ⏎ ");
        let at = self.input.cursor.min(self.input.text.len());
        let before = self.input.text.get(..at).unwrap_or(&self.input.text);
        let cur = show(before).chars().count();
        (show(&self.input.text), Some(cur))
    }

    /// Draw the whole screen.
    pub fn render(&self, cols: i32, rows: i32) -> Term {
        let frame = self.frame;
        self.cols.set(cols);
        if let Some(v) = &self.panel {
            let mut t = Term::new(cols, rows);
            v.draw(&mut t);
            return t;
        }
        if let Some(id) = self.view {
            let mut t = hal_ui::demo::render(id, frame).unwrap_or_else(|| Term::new(112, rows));
            let y = (rows - 1).min(t.rows - 1);
            let msg = format!(
                "preview · sample data — {} isn't connected to live data yet · esc to go back",
                id.split('_').skip(1).collect::<Vec<_>>().join(" ")
            );
            let w = t.cols;
            hal_ui::kit::toast(&mut t, 0, y, w, hal_ui::kit::Tone::Hal, &msg, "");
            return t;
        }
        let mut t = if !self.started {
            let mut h = self.home.clone();
            (h.input, h.input_cursor) = self.shown_input();
            h.picker = self.picker.clone();
            h.trek_hint = self.input.text.is_empty() && !self.treks.is_empty();
            h.yeti = self.s.yeti;
            core::home_w(&h, cols, rows.max(30), frame)
        } else {
            let mut s = self.s.clone();
            (s.input, s.input_cursor) = self.shown_input();
            // Text from before the window got narrower.
            let room = self.text_width();
            for b in &mut s.blocks {
                if let Block::Text(l) | Block::Thought { lines: l, .. } = b
                    && l.iter()
                        .any(|x| unicode_width::UnicodeWidthStr::width(x.as_str()) > room)
                {
                    *l = l
                        .iter()
                        .flat_map(|x| match x.is_empty() {
                            true => vec![String::new()],
                            false => wrap(x, room),
                        })
                        .collect();
                }
            }
            if let Some(t0) = self.turn_start {
                let secs = t0.elapsed().as_secs();
                let el = if secs < 60 {
                    format!("{secs}s")
                } else {
                    format!("{}m {:02}s", secs / 60, secs % 60)
                };
                s.tasks_note = format!("({el} · ↓ {})", ktok(self.turn_tokens));
            }
            match s.dock {
                // Between turns the stage stays as a small "ready" strip,
                // shrinking into it when a turn ends.
                Dock::None if !s.busy && rows >= 30 => {
                    s.dock = Dock::Stage(idle_stage());
                    s.stage_h = Some(self.stage_height(STAGE_IDLE));
                }
                Dock::Stage(_) => s.stage_h = Some(self.stage_height(14)),
                _ => {}
            }
            core::session_w(&s, cols, rows.max(30), frame)
        };
        if self.started
            && let Some(p) = &self.picker
        {
            // Inside a session the menu sits just above the prompt box.
            let h = (t.rows - 10).min(24);
            let y = (t.rows - 6 - h).max(1);
            core::draw_trek_picker(&mut t, y, h, p);
        }
        self.draw_palette(&mut t);
        if let Some(p) = &self.model_picker {
            p.draw(&mut t);
        }
        if let Some((m, at)) = &self.flash
            && at.elapsed() < Duration::from_secs(4)
        {
            // The free row between the prompt and the status bar, so the
            // message never covers the status bar's own text.
            let y = t.rows - 2;
            let m = core::fit(m, t.cols - 6);
            t.put(3, y, &" ".repeat((t.cols - 4) as usize), BG, None, false);
            t.segs(
                3,
                y,
                &[
                    ("◆ ", TURQ, false, None),
                    (&m, hal_ui::kit::WARN, false, None),
                ],
            );
        }
        t
    }

    fn draw_palette(&self, t: &mut Term) {
        let Some(items) = self.palette_items() else {
            return;
        };
        // The prompt box: its ❯ sits at column 3, one row below its top edge.
        let Some(py) = (0..t.rows - 1)
            .rev()
            .find(|&y| t.cell(3, y + 1).ch == '❯' && t.cell(1, y).ch == '╭')
        else {
            return;
        };
        let n = items.len().min(10) as i32;
        let w = 72.min(t.cols - 2);
        let y0 = py - n - 2;
        if y0 < 1 {
            return;
        }
        t.boxed(
            1,
            y0,
            w,
            n + 2,
            BORDER,
            Some("commands"),
            TURQ,
            Some("↑↓ tab ⏎ esc"),
            DIM,
            Some(BG),
        );
        let sel = self.pal_sel.min(items.len() - 1);
        let first = sel.saturating_sub(9);
        for (i, it) in items.iter().skip(first).take(10).enumerate() {
            let y = y0 + 1 + i as i32;
            let on = first + i == sel;
            if on {
                t.fill(2, y, w - 2, 1, mix(NAVY, TURQ, 0.16));
            }
            let label = format!("{:<10}", it.label);
            let hint = format!("{:<10}", it.hint);
            let desc = core::fit(&it.desc, w - 26);
            t.segs(
                3,
                y,
                &[
                    (if on { "❯ " } else { "  " }, TURQ, true, None),
                    (&label, if on { WHITE } else { TURQ }, on, None),
                    (&hint, DIM, false, None),
                    (&desc, if on { FG } else { DIM }, false, None),
                ],
            );
        }
    }
}

pub fn mode_help(m: Mode) -> &'static str {
    match m {
        Mode::Ask => "ask before edits and unsandboxed commands",
        Mode::AcceptEdits => "edits in the workspace run without asking",
        Mode::Plan => "read-only: explore and propose a plan",
        Mode::Auto => "no prompts; sandbox and hard limits still apply",
    }
}

/// `git diff --stat` and the diff itself, for /diff (capped).
pub fn git_diff_lines(ws: &str) -> Vec<String> {
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(ws)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    };
    let Some(stat) = run(&["diff", "--stat", "HEAD"]) else {
        return vec!["not a git repository (or no commits yet): nothing to diff".into()];
    };
    let untracked = run(&["ls-files", "--others", "--exclude-standard"]).unwrap_or_default();
    if stat.trim().is_empty() && untracked.trim().is_empty() {
        return vec!["no changes since the last commit".into()];
    }
    let mut out: Vec<String> = stat.lines().map(str::to_owned).collect();
    for u in untracked.lines().take(20) {
        out.push(format!(" {u} (new, untracked)"));
    }
    out.push(String::new());
    let diff = run(&["diff", "HEAD", "--no-color"]).unwrap_or_default();
    let lines: Vec<&str> = diff.lines().collect();
    out.extend(lines.iter().take(300).map(|l| l.to_string()));
    if lines.len() > 300 {
        out.push(format!(
            "… {} more lines (git diff HEAD)",
            lines.len() - 300
        ));
    }
    out
}

fn dirs_home() -> Option<String> {
    std::env::var("HOME").ok()
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn parse_mode(s: &str) -> Option<Mode> {
    Some(match s {
        "ask" => Mode::Ask,
        "accept-edits" | "edits" => Mode::AcceptEdits,
        "plan" => Mode::Plan,
        "auto" => Mode::Auto,
        _ => return None,
    })
}

/// The home screen's description of a mode.
pub fn mode_phrase(m: Mode) -> &'static str {
    match m {
        Mode::Ask => "ask before edits",
        Mode::AcceptEdits => "accept edits",
        Mode::Plan => "plan first",
        Mode::Auto => "auto, sandboxed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEventState;

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent {
            code: c,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn live() -> Live {
        Live::new(
            ModeCell::default(),
            "claude-opus-5-5",
            "~/code/x",
            hal_ui::demo::home_view(),
            true,
        )
    }

    #[test]
    fn slash_commands_open_live_panels_set_effort_and_never_show_sample_data() {
        let mut l = live();
        l.panel_names = vec!["skills".into(), "commons".into()];
        assert_eq!(
            l.slash("/commons tokenizer eval"),
            Action::OpenPanel("commons".into(), Some("tokenizer eval".into()))
        );
        assert_eq!(l.panel.as_ref().map(|v| v.name.as_str()), Some("commons"));
        assert_eq!(
            l.panel.as_ref().and_then(|v| v.arg.as_deref()),
            Some("tokenizer eval")
        );
        // Keys go to the panel: a row's change becomes an ApplyPanel for
        // the app to save; esc closes it.
        l.panel.as_mut().unwrap().loaded(crate::panels::Panel {
            sections: vec![crate::panels::Section::new("Look").choice(
                "theme",
                "theme",
                &["dark", "light"],
                "dark",
                "",
            )],
            ..Default::default()
        });
        assert_eq!(
            l.on_key(key(KeyCode::Right)),
            Action::ApplyPanel("commons".into(), "theme".into(), vec!["light".into()])
        );
        assert_eq!(l.on_key(key(KeyCode::Esc)), Action::None);
        assert!(l.panel.is_none());
        assert_eq!(l.slash("/effort high"), Action::Effort(Some("high".into())));
        assert!(l.flash.as_ref().is_some_and(|(m, _)| m.contains("high")));
        assert_eq!(l.slash("/effort default"), Action::Effort(None));
        assert_eq!(l.slash("/effort turbo"), Action::None);
        // Unbuilt commands say so instead of opening a mockup.
        for c in ["/summit", "/pack", "/batch"] {
            assert_eq!(l.slash(c), Action::None);
            assert!(l.view.is_none(), "{c} opened a preview");
        }
        // /claude is a real command, not a preview.
        assert!(matches!(l.slash("/claude"), Action::Claude(None)));
        assert!(l.view.is_none());
    }

    #[test]
    fn agent_events_become_blocks_and_a_stage() {
        let mut l = live();
        l.begin_turn("fix the median");
        l.on_agent_event(AgentEvent::Delta(StreamDelta::Thinking {
            text: "Look at stats.py first.".into(),
        }));
        l.on_agent_event(AgentEvent::ToolStarted {
            id: "t1".into(),
            name: "read_file".into(),
            summary: "read stats.py".into(),
        });
        assert!(
            matches!(&l.s.dock, Dock::Stage(st) if st.pose == Pose::Read && st.target == "stats.py")
        );
        l.on_agent_event(AgentEvent::ToolFinished {
            id: "t1".into(),
            name: "read_file".into(),
            is_error: false,
            preview: "a\nb\nc".into(),
            ms: 12,
        });
        let tools =
            l.s.blocks
                .iter()
                .find_map(|b| {
                    if let Block::Tools(v) = b {
                        Some(v.clone())
                    } else {
                        None
                    }
                })
                .unwrap();
        assert_eq!(
            (
                tools[0].name.as_str(),
                tools[0].args.as_str(),
                tools[0].result.as_str()
            ),
            ("read", "stats.py", "3 lines")
        );
        assert!(
            l.s.blocks
                .iter()
                .any(|b| matches!(b, Block::Thought { .. }))
        );
        l.on_agent_event(AgentEvent::Delta(StreamDelta::Text {
            text: "Fixed the even case.".into(),
        }));
        let facts = TurnFacts {
            changed: vec!["stats.py".into()],
            ..Default::default()
        };
        l.on_agent_event(AgentEvent::TurnEnded {
            reason: EndReason::Done,
            detail: None,
            facts,
        });
        // Card above the closing text, then the files line.
        let kinds: Vec<&str> =
            l.s.blocks
                .iter()
                .map(|b| match b {
                    Block::Card(_) => "card",
                    Block::Text(_) => "text",
                    Block::Files(_) => "files",
                    _ => "-",
                })
                .collect();
        let tail: Vec<&str> = kinds.iter().rev().take(3).rev().cloned().collect();
        assert_eq!(tail, vec!["card", "text", "files"]);
        assert!(!l.s.busy);
        // Once the stage has shrunk to the ready strip, the card shows whole.
        l.stage_anim = None;
        let t = l.render(112, 40);
        assert!((0..t.rows).any(|y| t.row_text(y).contains("Summit reached")));
        assert!((0..t.rows).any(|y| t.row_text(y).contains("◆ ready")));
        // Mid-shrink the strip is between its two heights.
        (l.reduce, l.focused) = (false, true);
        l.animate_stage(14, STAGE_IDLE);
        l.stage_anim = l.stage_anim.map(|(a, b, t0)| (a, b, t0 - STAGE_ANIM / 3));
        let h = l.stage_height(STAGE_IDLE);
        assert!(h > STAGE_IDLE && h < 14, "{h}");
    }

    #[test]
    fn interns_ask_only_and_engineers_get_auto() {
        let budget = |role: &str| Budget {
            team: "Tokenizer".into(),
            email: "a@example.org".into(),
            role: role.into(),
            user_spent: 0.0,
            user_cap: None,
            team_spent: 0.0,
            team_cap: None,
        };
        let mut l = live();
        l.policy = hal_ui::policy::Policy::example();
        l.mode.set(Mode::Auto);
        l.set_budget(budget("Intern"));
        assert_eq!(l.mode.get(), Mode::Ask, "an intern is moved to ask");
        assert_eq!(l.s.status.mode, "ask mode");
        l.on_key(key(KeyCode::BackTab));
        assert_eq!(l.mode.get(), Mode::Ask, "⇧tab has nowhere to go");
        l.slash("/mode auto");
        assert_eq!(l.mode.get(), Mode::Ask, "/mode auto is refused");

        let mut l = live();
        l.policy = hal_ui::policy::Policy::example();
        l.set_budget(budget("Engineer"));
        for _ in 0..3 {
            l.on_key(key(KeyCode::BackTab));
        }
        assert_eq!(l.mode.get(), Mode::Auto);
        assert_eq!(l.home.mode_label, "auto mode");
    }

    #[test]
    fn prompt_cursor_follows_the_arrow_keys() {
        let mut l = live();
        for c in "namaste".chars() {
            l.on_key(key(KeyCode::Char(c)));
        }
        let cursor_x = |l: &Live| {
            let t = l.render(112, 40);
            let y = (0..t.rows).find(|&y| t.cell(3, y).ch == '❯').unwrap();
            (5..t.cols).find(|&x| t.cell(x, y).bg == Some(TURQ) || t.cell(x, y).ch == '█')
        };
        assert_eq!(cursor_x(&l), Some(12), "a block after the text");
        l.on_key(key(KeyCode::Left));
        l.on_key(key(KeyCode::Left));
        assert_eq!(cursor_x(&l), Some(10), "on the 't' after two ←");
        l.on_key(key(KeyCode::Home));
        assert_eq!(cursor_x(&l), Some(5));
    }

    #[test]
    fn trek_menu_filters_resumes_and_deletes() {
        let dir = std::env::temp_dir().join(format!("hal-treks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut l = live();
        for (i, title) in [
            "fix the tokenizer",
            "add a namaste greeting",
            "tidy the docs",
        ]
        .iter()
        .enumerate()
        {
            let path = dir.join(format!("{i}.jsonl"));
            std::fs::write(&path, "{}").unwrap();
            let item = TrekItem {
                when: format!("{}m ago", i + 1),
                title: title.to_string(),
                status: "✓ summit".into(),
                done: true,
                turns: 2,
                ..Default::default()
            };
            l.treks.push((item, path));
        }
        let row = |l: &Live, needle: &str| {
            let t = l.render(112, 40);
            (0..t.rows).find(|&y| t.row_text(y).contains(needle))
        };
        assert!(
            row(&l, "all your treks").is_some(),
            "the home screen says ← opens them"
        );
        l.on_key(key(KeyCode::Left));
        assert!(row(&l, "◆ your treks").is_some());
        assert!(row(&l, "3 in this workspace").is_some());
        // Type to filter, then resume.
        for c in "namaste".chars() {
            l.on_key(key(KeyCode::Char(c)));
        }
        assert!(row(&l, "1 of 3").is_some());
        match l.on_key(key(KeyCode::Enter)) {
            Action::Resume(p) => assert!(p.ends_with("1.jsonl")),
            _ => panic!("enter resumes the match"),
        }
        assert!(l.picker.is_none());
        // ctrl+x once arms, any other key keeps it, twice deletes.
        l.on_key(key(KeyCode::Left));
        l.on_key(key(KeyCode::Down));
        let ctrl_x = KeyEvent {
            code: KeyCode::Char('x'),
            modifiers: KeyModifiers::CONTROL,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        };
        l.on_key(ctrl_x);
        assert!(row(&l, "Delete this trek?").is_some());
        l.on_key(key(KeyCode::Up));
        assert!(
            row(&l, "Delete this trek?").is_none(),
            "another key keeps it"
        );
        assert_eq!(l.treks.len(), 3);
        l.on_key(ctrl_x);
        l.on_key(ctrl_x);
        assert_eq!(l.treks.len(), 2);
        assert!(!dir.join("1.jsonl").exists());
        assert!(row(&l, "2 in this workspace").is_some());
        assert!(l.treks.iter().all(|t| !t.0.title.contains("namaste")));
        l.on_key(key(KeyCode::Esc));
        assert!(l.picker.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tasks_pin_above_the_stage_while_working() {
        let mut l = live();
        l.begin_turn("ship it");
        let items: Vec<PlanItem> = (0..11)
            .map(|i| PlanItem {
                text: format!("task {i}"),
                state: match i {
                    0..4 => PlanState::Done,
                    4 => PlanState::Active,
                    _ => PlanState::Todo,
                },
            })
            .collect();
        l.s.apply(UiEvent::PlanUpdate { items, hint: None });
        let t = l.render(112, 40);
        let find = |s: &str| (0..t.rows).find(|&y| t.row_text(y).contains(s));
        let head = find("Thinking…").expect("a header names what HAL is doing");
        assert!(t.row_text(head).contains("4/11 done"));
        // Done: tick, grey, struck through. Doing: blue filled box, white.
        let y = find("task 3").unwrap();
        assert_eq!(t.cell(4, y).ch, '✔');
        assert!(t.cell(6, y).strike);
        let y = find("task 4").unwrap();
        assert_eq!(t.cell(4, y).ch, '◼');
        assert_eq!(t.cell(6, y).fg, WHITE);
        assert_eq!(t.cell(4, find("task 5").unwrap()).ch, '◻');
        // Folded: older done ones and the last to-dos; the latest done stays.
        assert!(find("task 0").is_none());
        assert!(find("task 10").is_none());
        assert!(find("… +4 more tasks (3 done)").is_some());
        // Not in the transcript as well; back there when the turn ends.
        assert!(find("☰ plan").is_none());
        l.s.busy = false;
        let t = l.render(112, 40);
        assert!((0..t.rows).any(|y| t.row_text(y).contains("☰ plan")));
    }

    #[test]
    fn treks_open_from_inside_a_session_too() {
        let mut l = live();
        l.treks.push((
            TrekItem {
                when: "5m ago".into(),
                title: "an older trek".into(),
                status: "✓ summit".into(),
                done: true,
                ..Default::default()
            },
            "/s/old.jsonl".into(),
        ));
        l.begin_turn("current work");
        // Not while HAL works.
        l.on_key(key(KeyCode::Left));
        assert!(l.picker.is_none());
        l.on_agent_event(AgentEvent::TurnEnded {
            reason: EndReason::Done,
            detail: None,
            facts: TurnFacts::default(),
        });
        l.on_key(key(KeyCode::Left));
        let t = l.render(112, 40);
        assert!((0..t.rows).any(|y| t.row_text(y).contains("◆ your treks")));
        match l.on_key(key(KeyCode::Enter)) {
            Action::Resume(p) => {
                l.reset_session(p);
                assert!(l.s.blocks.is_empty(), "the old transcript is cleared");
                assert_eq!(
                    l.current_log.as_deref(),
                    Some(std::path::Path::new("/s/old.jsonl"))
                );
            }
            _ => panic!("enter switches to the picked trek"),
        }
    }

    #[test]
    fn route_card_shows_cost_and_data_and_esc_keeps_local() {
        use hal_core::routing::{EscalationAnswer, EscalationOffer};
        let mut l = live();
        l.begin_turn("refactor the parser");
        let (tx, mut rx) = oneshot::channel();
        l.on_agent_event(AgentEvent::EscalationNeeded {
            offer: EscalationOffer {
                reason: "this looks like a hard task (multi-file change)".into(),
                from_model: "qwen3:8b".into(),
                to_model: "claude-opus-5-5".into(),
                effort: Some("high".into()),
                est_usd: 0.21,
                leaves: vec![
                    "a ~300-token brief".into(),
                    "file contents".into(),
                    "command output".into(),
                ],
                budget_left: Some(4.5),
            },
            reply: tx,
        });
        let t = l.render(112, 40);
        let all: String = (0..t.rows).map(|y| t.row_text(y) + "\n").collect();
        for needle in [
            "◆ route up to Claude?",
            "This looks like a hard task",
            "≈ $0.21",
            "free",
            "leaves this machine",
            "a ~300-token brief",
            "Send this task to Claude",
            "Never offer Claude for this repo",
            "$4.50 left",
        ] {
            assert!(all.contains(needle), "missing {needle}:\n{all}");
        }
        l.on_key(key(KeyCode::Esc));
        assert_eq!(rx.try_recv().unwrap(), EscalationAnswer::Keep);
        assert!(!matches!(l.s.dock, Dock::Permission(_)));
    }

    #[test]
    fn permission_card_keys() {
        let mut l = live();
        l.begin_turn("run it");
        let (tx, mut rx) = oneshot::channel();
        l.on_agent_event(AgentEvent::ApprovalNeeded {
            id: "a".into(),
            summary: "bash: cargo test".into(),
            reason: "unsandboxed command".into(),
            detail: "cargo test".into(),
            grant: Grant {
                tool: "bash".into(),
                pattern: Some("cargo test".into()),
            },
            reply: tx,
        });
        assert!(
            matches!(&l.s.dock, Dock::Permission(p) if p.command.as_deref() == Some("$ cargo test"))
        );
        // A letter never approves; a number moves; enter confirms.
        l.on_key(key(KeyCode::Char('y')));
        assert!(rx.try_recv().is_err());
        l.on_key(key(KeyCode::Char('2')));
        l.on_key(key(KeyCode::Enter));
        assert_eq!(rx.try_recv().unwrap(), ApprovalAnswer::Session);
        assert!(!matches!(l.s.dock, Dock::Permission(_)));
    }

    #[test]
    fn a_finished_study_waits_for_the_turn_to_end() {
        let mut l = live();
        assert!(!matches!(l.slash("/study why?"), Action::Study(_)));
        l.panel_names.push("study".into());
        assert!(matches!(l.slash("/study why is it 5?"), Action::Study(q) if q == "why is it 5?"));
        l.panel_names.push("research".into());
        assert!(matches!(
            l.slash("/research make it fast"),
            Action::Research(_)
        ));
        l.s.busy = true;
        l.arrived.push(("why?".into(), vec!["Because [1]".into()]));
        let n = l.s.blocks.len();
        l.tick();
        assert_eq!(l.s.blocks.len(), n);
        l.s.busy = false;
        l.tick();
        assert!(matches!(l.s.blocks.last(), Some(Block::Text(t)) if t[2] == "Because [1]"));
        assert!(l.arrived.is_empty());
        // A long quote is wrapped, not cut off.
        let quote = format!("    \"{}end\"", "word ".repeat(40));
        l.arrived.push(("how?".into(), vec![quote]));
        l.tick();
        let Some(Block::Text(t)) = l.s.blocks.last() else {
            panic!()
        };
        assert!(
            t.len() == 5 && t[4].ends_with("end\"") && t[4].starts_with("    "),
            "{t:?}"
        );
    }

    #[test]
    fn answers_fit_a_narrow_terminal_and_code_keeps_its_indent() {
        let mut l = live();
        l.started = true;
        let long = format!("{}last\n\n    if x:\n        go()", "word ".repeat(40));
        l.stream_text(&long);
        // Written for a wide window, then drawn in a narrow one.
        for _ in 0..2 {
            let t = l.render(80, 40);
            let all: Vec<String> = (0..t.rows).map(|y| t.row_text(y)).collect();
            let all = all.join("\n");
            assert!(all.contains("last"), "{all}");
            assert!(
                all.contains("      if x:\n") || all.contains("      if x: "),
                "{all}"
            );
            assert!(all.contains("          go()"), "{all}");
            assert!(!all.contains('…') || !all.contains("word…"), "{all}");
            l.stream_text("");
        }
    }

    #[test]
    fn a_web_page_approval_shows_the_whole_address() {
        let mut l = live();
        let url = format!("https://docs.example/{}?q=end", "a".repeat(300));
        let (reply, _rx) = oneshot::channel();
        l.on_agent_event(AgentEvent::ApprovalNeeded {
            id: "1".into(),
            summary: format!("read web page {url}"),
            reason: "r".into(),
            detail: String::new(),
            grant: Grant {
                tool: "web_read".into(),
                pattern: Some("docs.example".into()),
            },
            reply,
        });
        let shown: String =
            l.s.blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Text(t) => Some(t.concat()),
                    _ => None,
                })
                .collect();
        assert_eq!(shown, url);
        let Dock::Permission(p) = &l.s.dock else {
            panic!("no card");
        };
        assert!(p.title.ends_with("this page on docs.example"));
        assert!(p.options[1].ends_with("web pages on docs.example"));
    }

    #[test]
    fn batch_sends_the_task_and_helpers_climb_the_summit() {
        let mut l = live();
        l.input.insert_str("/batch");
        assert!(matches!(l.on_key(key(KeyCode::Enter)), Action::None));
        assert!(
            l.s.blocks
                .iter()
                .any(|b| matches!(b, Block::Notice { title, .. } if title == "/batch <task>"))
        );
        l.input.insert_str("/batch audit the date parsers");
        match l.on_key(key(KeyCode::Enter)) {
            Action::Batch(t) => {
                assert_eq!(t, "audit the date parsers");
                let p = to_send(format!("/batch {t}"));
                assert!(p.starts_with("audit the date parsers\n") && p.contains("delegate tool"));
            }
            _ => panic!("expected a batch"),
        }
        l.begin_turn("/batch audit the date parsers");
        // While HAL works it queues, several lines included.
        l.input.insert_str("/batch first\nsecond");
        assert!(matches!(l.on_key(key(KeyCode::Enter)), Action::None));
        assert_eq!(l.queued, vec!["/batch first\nsecond".to_string()]);
        l.queued.clear();
        let h = |label: &str, files: &[&str]| hal_core::HelperInfo {
            label: label.into(),
            task: "t".into(),
            files: files.iter().map(|f| f.to_string()).collect(),
            model: None,
            waits: false,
        };
        l.on_agent_event(AgentEvent::HelpersStarted {
            id: "d".into(),
            helpers: vec![h("parsers", &[]), h("tests", &["tests/dates.rs"])],
            parallel: 2,
            stops: hal_core::delegate::HelperStops::new(&Default::default(), 2),
        });
        assert!(
            matches!(&l.s.dock, Dock::Summit(v) if v.len() == 2 && v[1].activity == "owns tests/dates.rs")
        );
        l.on_agent_event(AgentEvent::HelperProgress {
            id: "d".into(),
            index: 0,
            steps: 8,
            tool: "read_file".into(),
            activity: "read src/date.rs".into(),
        });
        match &l.s.dock {
            Dock::Summit(v) => {
                assert_eq!(v[0].activity, "src/date.rs");
                assert_eq!(v[0].pose, Pose::Read);
                assert!((v[0].progress - 0.5).abs() < 1e-9);
            }
            d => panic!("{d:?}"),
        }
        let t = l.render(112, 40);
        assert!((0..t.rows).any(|r| t.row_text(r).contains("parsers")));
        // A helper's approval takes the dock; the summit comes back after.
        let (tx, mut rx) = oneshot::channel();
        l.on_agent_event(AgentEvent::ApprovalNeeded {
            id: "d/1/e".into(),
            summary: "edit tests/dates.rs".into(),
            reason: "helper 'tests': edits ask in this mode".into(),
            detail: "x".into(),
            grant: Grant {
                tool: "edit_file".into(),
                pattern: None,
            },
            reply: tx,
        });
        assert!(matches!(l.s.dock, Dock::Permission(_)));
        l.on_key(key(KeyCode::Enter));
        assert_eq!(rx.try_recv().unwrap(), ApprovalAnswer::Once);
        assert!(matches!(l.s.dock, Dock::Summit(_)));
        l.on_agent_event(AgentEvent::HelpersFinished {
            id: "d".into(),
            results: vec![
                hal_core::HelperResult {
                    label: "parsers".into(),
                    reason: EndReason::Done,
                    steps: 9,
                    changed: vec![],
                    cost_usd: 0.0,
                    tokens: 0,
                    model: None,
                    stopped: false,
                },
                hal_core::HelperResult {
                    label: "tests".into(),
                    reason: EndReason::MaxIterations,
                    steps: 40,
                    changed: vec!["tests/dates.rs".into()],
                    cost_usd: 0.0,
                    tokens: 0,
                    model: None,
                    stopped: false,
                },
            ],
            ms: 72_000,
        });
        assert!(matches!(l.s.dock, Dock::None));
        assert!(
            l.s.blocks
                .iter()
                .any(|b| matches!(b, Block::SummitDone { note, sherpas }
            if note == "2 helpers · 1m 12s" && sherpas[1].name == "tests (stopped)"))
        );
    }

    /// Two helpers at work: `parsers` on another model, `tests` writing.
    fn climbing(l: &mut Live) -> hal_core::delegate::HelperStops {
        let stops = hal_core::delegate::HelperStops::new(&Default::default(), 2);
        let h = |label: &str, file: Option<&str>, model: Option<&str>| hal_core::HelperInfo {
            label: label.into(),
            task: "t".into(),
            files: file.map(str::to_string).into_iter().collect(),
            model: model.map(str::to_string),
            waits: false,
        };
        l.begin_turn("/batch x");
        l.on_agent_event(AgentEvent::HelpersStarted {
            id: "d/x".into(),
            helpers: vec![
                h("parsers", None, Some("claude-haiku-5-5")),
                h("tests", Some("tests/a.rs"), None),
            ],
            parallel: 2,
            stops: stops.clone(),
        });
        stops
    }

    fn screen(l: &Live) -> String {
        let t = l.render(112, 44);
        (0..t.rows).map(|r| t.row_text(r) + "\n").collect()
    }

    #[test]
    fn helpers_show_their_model_and_running_cost() {
        let mut l = live();
        climbing(&mut l);
        let usage = |index, model: Option<&str>, cost_usd, tokens, session_cost_usd| {
            AgentEvent::HelperUsage {
                id: "d/x".into(),
                index,
                model: model.map(str::to_string),
                cost_usd,
                tokens,
                session_cost_usd,
            }
        };
        l.on_agent_event(usage(0, Some("claude-haiku-5-5"), 0.012, 34_100, 1.012));
        l.on_agent_event(usage(1, None, 0.25, 9_000, 1.262));
        l.on_agent_event(usage(0, Some("claude-haiku-5-5"), 0.02, 50_000, 1.27));
        let s = screen(&l);
        for want in [
            "$0.020 · 50k tok",
            "$0.25 · 9k tok",
            "· haiku-5-5",
            "session $1.27",
            "59.0k tokens",
            "ctrl+k stop one",
        ] {
            assert!(s.contains(want), "no {want:?} in\n{s}");
        }
        // Nothing charged: tokens still show.
        l.on_agent_event(usage(1, None, 0.0, 9_500, 1.27));
        assert!(matches!(&l.s.dock, Dock::Summit(v) if v[1].spend == "10k tok"));
        let r = |label: &str, model: Option<&str>, stopped| hal_core::HelperResult {
            label: label.into(),
            reason: if stopped {
                EndReason::Interrupted
            } else {
                EndReason::Done
            },
            steps: 1,
            changed: vec![],
            cost_usd: 0.25,
            tokens: 50_000,
            model: model.map(str::to_string),
            stopped,
        };
        l.on_agent_event(AgentEvent::HelpersFinished {
            id: "d/x".into(),
            results: vec![
                r("parsers", Some("claude-haiku-5-5"), false),
                r("tests", None, true),
            ],
            ms: 5_000,
        });
        let s = screen(&l);
        for want in [
            "2 helpers · 5s · $0.50 · 100k tok",
            "✓ s1 parsers · $0.25 · 50k tok · claude-haiku-5-5",
            "× s2 tests (you stopped it) · $0.25 · 50k tok",
        ] {
            assert!(s.contains(want), "no {want:?} in\n{s}");
        }
    }

    #[test]
    fn tab_and_ctrl_k_stop_one_helper_while_typing_and_from_its_prompt() {
        let ctrl_k = KeyEvent {
            modifiers: KeyModifiers::CONTROL,
            ..key(KeyCode::Char('k'))
        };
        let mut l = live();
        let stops = climbing(&mut l);
        // A message half typed: ctrl+k alone stops nothing.
        l.input.insert_str("then also");
        l.on_key(ctrl_k);
        assert!(stops.running(0) && stops.running(1));
        l.on_key(key(KeyCode::Tab));
        l.on_key(key(KeyCode::Tab));
        assert!(screen(&l).contains("▸s2 tests"), "{}", screen(&l));
        l.on_key(ctrl_k);
        assert!(stops.running(0) && !stops.running(1));
        assert_eq!(l.input.text, "then also");
        assert!(screen(&l).contains("you stopped it"));
        // Steps still in flight don't bring it back, and tab skips it.
        l.on_agent_event(AgentEvent::HelperProgress {
            id: "d/x".into(),
            index: 1,
            steps: 3,
            tool: "bash".into(),
            activity: "bash: ls".into(),
        });
        l.on_key(key(KeyCode::Tab));
        l.on_key(key(KeyCode::Tab));
        assert!(
            matches!(&l.s.dock, Dock::Summit(v) if v[0].focused && v[1].activity == "you stopped it")
        );

        // From an approval prompt: the helper that asks.
        let mut l = live();
        let stops = climbing(&mut l);
        let ask = |i: usize| {
            let (tx, rx) = oneshot::channel();
            let ev = AgentEvent::ApprovalNeeded {
                id: format!("d/x/{i}/call"),
                summary: "bash: make".into(),
                reason: "helper: asks".into(),
                detail: "make".into(),
                grant: Grant {
                    tool: "bash".into(),
                    pattern: None,
                },
                reply: tx,
            };
            (ev, rx)
        };
        let (ev, mut rx) = ask(1);
        l.on_agent_event(ev);
        assert!(screen(&l).contains("ctrl+k stops this helper"));
        l.on_key(ctrl_k);
        assert!(stops.running(0) && !stops.running(1));
        assert!(rx.try_recv().is_err(), "not approved");
        assert!(matches!(l.s.dock, Dock::Summit(_)) && l.approval.is_none());
        // A prompt it sent just before being stopped never shows.
        l.on_agent_event(ask(1).0);
        assert!(matches!(l.s.dock, Dock::Summit(_)));
        l.on_agent_event(ask(0).0);
        assert!(matches!(l.s.dock, Dock::Permission(_)));
    }

    #[test]
    fn slash_previews_and_admin_gate() {
        let mut l = live();
        l.input.insert_str("/mcp");
        l.on_key(key(KeyCode::Enter));
        assert_eq!(l.view, Some("22_mcp_manager"));
        let t = l.render(112, 40);
        assert!(t.row_text(t.rows - 1).contains("preview · sample data"));
        l.on_key(key(KeyCode::Esc));
        assert_eq!(l.view, None);
        l.input.insert_str("/admin");
        l.on_key(key(KeyCode::Enter));
        assert_eq!(l.view, None, "members can't open admin");
        assert!(
            l.s.blocks.iter().any(
                |b| matches!(b, Block::Notice { title, .. } if title == "Needs admin approval")
            )
        );
    }

    fn a_case() -> Option<crate::cases::Offer> {
        Some(crate::cases::Offer {
            lines: vec!["“Fix median”".into(), "Check: pytest -q".into()],
        })
    }

    fn ctrl_s() -> KeyEvent {
        KeyEvent {
            modifiers: KeyModifiers::CONTROL,
            ..key(KeyCode::Char('s'))
        }
    }

    fn notices(l: &Live) -> usize {
        l.s.blocks
            .iter()
            .filter(|b| matches!(b, Block::Notice { title, .. } if title.contains("ctrl+s")))
            .count()
    }

    #[test]
    fn a_test_case_is_offered_once_and_leaves_the_keyboard_alone() {
        let mut l = live();
        l.cases_on = true;
        assert_eq!(l.on_key(ctrl_s()), Action::None, "nothing on offer");
        l.input.insert_str("half a thou");
        l.offer_case(a_case());
        assert_eq!(notices(&l), 1);
        let t = l.render(112, 40);
        for want in ["ctrl+s or /case saves it", "Fix median", "Check: pytest"] {
            assert!((0..t.rows).any(|y| t.row_text(y).contains(want)), "{want}");
        }
        // Typing goes on as if nothing happened.
        for c in "ght s".chars() {
            assert_eq!(l.on_key(key(KeyCode::Char(c))), Action::None);
        }
        assert_eq!(l.input.text, "half a thought s");
        assert_eq!(l.on_key(ctrl_s()), Action::SaveCase);
        assert_eq!(l.input.text, "half a thought s");
        l.case_saved(Ok("saved fix-median".into()));
        assert_eq!(l.on_key(ctrl_s()), Action::None, "saved once");
        assert_eq!(l.slash("/case"), Action::SaveCase);
        l.cases_on = false;
        assert_eq!(l.slash("/case"), Action::None);
    }

    #[test]
    fn an_offer_waits_for_the_turn_to_end_and_can_be_taken_back() {
        let end = |l: &mut Live| {
            l.on_agent_event(AgentEvent::TurnEnded {
                reason: EndReason::Done,
                detail: None,
                facts: TurnFacts::default(),
            });
        };
        let mut l = live();
        l.begin_turn("next thing");
        l.on_agent_event(AgentEvent::Delta(StreamDelta::Text { text: "a".into() }));
        l.offer_case(a_case());
        assert_eq!(notices(&l), 0, "not in the middle of an answer");
        end(&mut l);
        assert_eq!(notices(&l), 1);
        l.begin_turn("more");
        end(&mut l);
        assert_eq!(notices(&l), 1, "said once");
        // You said the work was wrong before it was shown.
        l.begin_turn("no, that's wrong");
        l.offer_case(a_case());
        l.offer_case(None);
        end(&mut l);
        assert_eq!(notices(&l), 1);
        assert_eq!(l.on_key(ctrl_s()), Action::None);
    }

    #[test]
    fn renders_at_narrow_widths_without_panicking() {
        let mut l = live();
        for w in [80, 96, 111, 112, 140] {
            let t = l.render(w, 30);
            assert_eq!(t.cols, w.min(112));
        }
        l.begin_turn("x");
        l.on_agent_event(AgentEvent::ToolStarted {
            id: "1".into(),
            name: "edit_file".into(),
            summary: "edit a_very_long_path/".repeat(8),
        });
        let t = l.render(80, 30);
        assert!((0..t.rows).any(|y| t.row_text(y).contains('…')));
    }
}
