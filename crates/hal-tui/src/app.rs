//! TUI state and input handling, independent of the terminal so it can be
//! tested. `lib.rs` owns the terminal and the agent task.

use crate::input::Input;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use hal_core::{AgentEvent, ApprovalAnswer, EndReason, NoticeLevel};
use hal_policy::{Grant, Mode, ModeCell};
use hal_proto::StreamDelta;
use hal_tools::TodoItem;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

#[derive(Debug, Clone, PartialEq)]
pub enum ToolStatus {
    Running,
    Ok,
    Err,
}

#[derive(Debug, Clone)]
pub enum Entry {
    Banner(Vec<String>),
    User(String),
    Assistant(String),
    Thinking(String),
    Tool {
        id: String,
        summary: String,
        status: ToolStatus,
        preview: String,
        ms: u64,
    },
    Notice(NoticeLevel, String),
    Info(String),
    /// End-of-task card: what changed, the last check, time and cost.
    Summary(Summary),
    /// Output of /diff, one line per entry, colored by prefix.
    Diff(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct Summary {
    pub title: String,
    pub files: Vec<hal_core::FileStat>,
    /// Changed files git couldn't stat (outside git, or binary).
    pub other_files: Vec<String>,
    pub check: Option<hal_core::Check>,
    pub unverified: bool,
}

/// The gateway budget for this user and team, from `hald`.
#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    pub team: String,
    pub user_spent: f64,
    pub user_cap: Option<f64>,
    pub team_spent: f64,
    pub team_cap: Option<f64>,
}

impl Budget {
    /// The tighter of the two caps, as (label, spent, cap, fraction used).
    pub fn binding(&self) -> Option<(String, f64, f64, f64)> {
        let mut best: Option<(String, f64, f64, f64)> = None;
        for (label, spent, cap) in [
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
                    best = Some((label, spent, c, f));
                }
            }
        }
        best
    }
}

pub struct Approval {
    pub summary: String,
    pub reason: String,
    pub detail: String,
    pub grant: Grant,
    pub reply: Option<oneshot::Sender<ApprovalAnswer>>,
    /// Highlighted option: 0 once, 1 session, 2 decline.
    pub selected: usize,
}

/// What the run loop should do after a key press.
#[derive(Debug, PartialEq)]
pub enum Action {
    None,
    Submit(String),
    Interrupt,
    Clear,
    Quit,
}

pub struct App {
    pub entries: Vec<Entry>,
    pub input: Input,
    pub mode: ModeCell,
    pub model: String,
    pub backend: String,
    pub sandbox: bool,
    pub busy: bool,
    pub turn_started: Option<Instant>,
    pub queued: Vec<String>,
    pub approval: Option<Approval>,
    pub todos: Vec<TodoItem>,
    pub context_tokens: u64,
    pub context_window: u64,
    pub session_cost: f64,
    pub cache_hit: f64,
    /// Lines scrolled up from the bottom of the transcript.
    pub scroll: u16,
    pub expanded: bool,
    pub tick: u64,
    pub reduced_motion: bool,
    /// Graphics tier for the yeti, detected once at startup.
    pub graphics: crate::yeti::Tier,
    /// How the last turn ended, and when (picks the yeti's pose).
    pub last_end: Option<(EndReason, Instant)>,
    /// Session cost when the current turn started (for per-turn cost).
    pub turn_cost_start: f64,
    pub budget: Option<Budget>,
    /// Highest budget warning already shown (0, 80, 100).
    pub budget_warned: u8,
    pub workspace: String,
    pub ctrl_c_at: Option<Instant>,
    pub status_msg: Option<(String, Instant)>,
    pub session_id: Option<String>,
    stream_open: bool,
    /// Slash palette: highlighted row, and whether Esc closed it.
    pub palette_sel: usize,
    pub palette_closed_for: Option<String>,
}

impl App {
    pub fn new(
        mode: ModeCell,
        model: String,
        backend: String,
        sandbox: bool,
        workspace: &str,
        session_id: Option<String>,
    ) -> Self {
        let reduced_motion = std::env::var_os("HAL_REDUCED_MOTION").is_some()
            || std::env::var_os("NO_MOTION").is_some();
        let banner = vec![
            format!("HAL · Himalaya AI Labs · v{}", env!("CARGO_PKG_VERSION")),
            format!("{model} via {backend}"),
            crate::wrap::ellipsize(workspace, 76),
            "/help for commands · shift+tab cycles mode · esc interrupts".into(),
        ];
        Self {
            entries: vec![Entry::Banner(banner)],
            input: Input::default(),
            mode,
            model,
            backend,
            sandbox,
            busy: false,
            turn_started: None,
            queued: vec![],
            approval: None,
            todos: vec![],
            context_tokens: 0,
            context_window: 200_000,
            session_cost: 0.0,
            cache_hit: 0.0,
            scroll: 0,
            expanded: false,
            tick: 0,
            reduced_motion,
            graphics: crate::yeti::detect(),
            last_end: None,
            turn_cost_start: 0.0,
            budget: None,
            budget_warned: 0,
            workspace: workspace.to_string(),
            ctrl_c_at: None,
            status_msg: None,
            session_id,
            stream_open: false,
            palette_sel: 0,
            palette_closed_for: None,
        }
    }

    pub fn flash(&mut self, s: impl Into<String>) {
        self.status_msg = Some((s.into(), Instant::now()));
    }

    /// Start a turn: show the user message and mark busy.
    /// New budget numbers from the gateway. Warns once at 80% and once at
    /// 100% of the tighter cap (findings/10 screen 25).
    pub fn set_budget(&mut self, b: Budget) {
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
                self.entries.push(Entry::Notice(
                    NoticeLevel::Warn,
                    if level == 100 {
                        format!("the monthly budget is used up ({who}: ${spent:.2} of ${cap:.2}); new requests will be refused until an admin raises it")
                    } else {
                        format!("{:.0}% of the monthly budget is used ({who}: ${spent:.2} of ${cap:.2}); /budget for details", frac * 100.0)
                    },
                ));
            }
        }
        self.budget = Some(b);
    }

    /// The yeti's pose: waiting on the human, working, a short summit or
    /// error moment after a turn ends, otherwise idle.
    pub fn yeti_pose(&self) -> crate::yeti::Pose {
        use crate::yeti::Pose;
        if self.approval.is_some() {
            return Pose::Waiting;
        }
        if self.busy {
            return if self.reduced_motion {
                Pose::Idle
            } else {
                Pose::Working(self.tick)
            };
        }
        match self.last_end {
            Some((r, at)) if at.elapsed() < Duration::from_secs(8) => match r {
                EndReason::Done => Pose::Summit,
                EndReason::Interrupted => Pose::Idle,
                _ => Pose::Error,
            },
            _ => Pose::Idle,
        }
    }

    pub fn begin_turn(&mut self, text: &str) {
        self.entries.push(Entry::User(text.to_owned()));
        self.busy = true;
        self.last_end = None;
        self.turn_cost_start = self.session_cost;
        self.turn_started = Some(Instant::now());
        self.stream_open = false;
        self.scroll = 0;
    }

    /// Returns a queued message to send next, if the turn ended.
    pub fn on_agent_event(&mut self, ev: AgentEvent) -> Option<String> {
        match ev {
            AgentEvent::Delta(StreamDelta::Text { text }) => {
                match self.entries.last_mut() {
                    Some(Entry::Assistant(s)) if self.stream_open => s.push_str(&text),
                    _ => {
                        self.entries.push(Entry::Assistant(text));
                        self.stream_open = true;
                    }
                }
            }
            AgentEvent::Delta(StreamDelta::Thinking { text }) => match self.entries.last_mut() {
                Some(Entry::Thinking(s)) => s.push_str(&text),
                _ => self.entries.push(Entry::Thinking(text)),
            },
            AgentEvent::Delta(StreamDelta::Retrying { attempt, wait_ms, reason }) => {
                // A retry discards the partial response.
                if self.stream_open {
                    if let Some(Entry::Assistant(_)) = self.entries.last() {
                        self.entries.pop();
                    }
                    self.stream_open = false;
                }
                let text = if wait_ms == 0 { reason } else { format!("retry {attempt} in {:.1}s: {reason}", wait_ms as f64 / 1000.0) };
                self.entries.push(Entry::Notice(NoticeLevel::Warn, text));
            }
            AgentEvent::Delta(StreamDelta::Info { text }) => self.entries.push(Entry::Notice(NoticeLevel::Info, text)),
            AgentEvent::Delta(_) => {}
            AgentEvent::AssistantDone { .. } => self.stream_open = false,
            AgentEvent::ToolStarted { id, summary, .. } => {
                self.stream_open = false;
                self.entries.push(Entry::Tool { id, summary, status: ToolStatus::Running, preview: String::new(), ms: 0 });
            }
            AgentEvent::ToolFinished { id, is_error, preview, ms, .. } => {
                for e in self.entries.iter_mut().rev() {
                    if let Entry::Tool { id: eid, status, preview: p, ms: m, .. } = e
                        && *eid == id {
                            *status = if is_error { ToolStatus::Err } else { ToolStatus::Ok };
                            *p = preview;
                            *m = ms;
                            break;
                        }
                }
            }
            AgentEvent::ApprovalNeeded { summary, reason, detail, grant, reply, .. } => {
                self.approval = Some(Approval { summary, reason, detail, grant, reply: Some(reply), selected: 0 });
            }
            AgentEvent::Usage { usage, session_cost_usd, context_tokens, .. } => {
                self.session_cost = session_cost_usd;
                self.context_tokens = context_tokens;
                self.cache_hit = usage.cache_hit_rate();
            }
            AgentEvent::Todos(t) => self.todos = t,
            AgentEvent::Notice { level, text } => self.entries.push(Entry::Notice(level, text)),
            AgentEvent::EscalationSuggested { reason } => self.entries.push(Entry::Notice(
                NoticeLevel::Warn,
                format!("{reason}. This task may need Claude: restart with --backend anthropic, or /clear and simplify."),
            )),
            AgentEvent::TurnEnded { reason, detail, facts } => {
                self.busy = false;
                self.last_end = Some((reason, Instant::now()));
                self.stream_open = false;
                self.approval = None;
                let secs = self.turn_started.take().map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
                let turn_cost = (self.session_cost - self.turn_cost_start).max(0.0);
                // HAL's own record of the turn sits beside the model's summary.
                if reason != EndReason::Done
                    && let Some(f) = facts.summary()
                {
                    let failed = facts.last_check.as_ref().is_some_and(|c| !c.ok);
                    self.entries.push(if failed || facts.unverified {
                        Entry::Notice(NoticeLevel::Warn, f)
                    } else {
                        Entry::Info(f)
                    });
                }
                match reason {
                    EndReason::Done => {
                        if let Some(d) = detail {
                            self.entries.push(Entry::Notice(NoticeLevel::Warn, d));
                        }
                        let title = format!("done · {secs:.1}s · ${turn_cost:.4}");
                        if facts.changed.is_empty() && facts.commands == 0 {
                            self.entries.push(Entry::Info(title));
                        } else {
                            let other_files = facts
                                .changed
                                .iter()
                                .filter(|p| !facts.diffstat.iter().any(|d| &d.path == *p))
                                .cloned()
                                .collect();
                            self.entries.push(Entry::Summary(Summary {
                                title,
                                files: facts.diffstat.clone(),
                                other_files,
                                check: facts.last_check.clone(),
                                unverified: facts.unverified,
                            }));
                        }
                    }
                    EndReason::Interrupted => self.entries.push(Entry::Notice(
                        NoticeLevel::Warn,
                        "interrupted · nothing was lost; tell HAL what to do instead".into(),
                    )),
                    EndReason::Error => self
                        .entries
                        .push(Entry::Notice(NoticeLevel::Error, error_copy(detail.as_deref()))),
                    EndReason::BudgetExhausted => self.entries.push(Entry::Notice(
                        NoticeLevel::Error,
                        format!(
                            "budget reached: {}\nyour conversation is kept; once the budget is raised, send a message to continue",
                            detail.unwrap_or_default()
                        ),
                    )),
                    EndReason::Refusal => self.entries.push(Entry::Notice(
                        NoticeLevel::Error,
                        format!(
                            "the model declined this request ({})\nrephrase it, or narrow what you're asking for",
                            detail.unwrap_or_default()
                        ),
                    )),
                    EndReason::MaxIterations => self.entries.push(Entry::Notice(
                        NoticeLevel::Warn,
                        "stopped at the step limit for one turn without finishing\ntell HAL how to continue, or narrow the task".into(),
                    )),
                    EndReason::NeedsInput => self.entries.push(Entry::Notice(
                        NoticeLevel::Warn,
                        format!("HAL needs input: {}", detail.unwrap_or_default()),
                    )),
                }
                if !self.queued.is_empty() {
                    return Some(self.queued.remove(0));
                }
            }
        }
        None
    }

    pub fn answer_approval(&mut self, a: ApprovalAnswer) {
        if let Some(mut ap) = self.approval.take() {
            let label = match &a {
                ApprovalAnswer::Once => "approved once".to_string(),
                ApprovalAnswer::Session => {
                    format!("approved for this session: {}", ap.grant.describe())
                }
                ApprovalAnswer::Deny { .. } => "declined".to_string(),
            };
            self.entries
                .push(Entry::Info(format!("{} · {label}", ap.summary)));
            if let Some(r) = ap.reply.take() {
                let _ = r.send(a);
            }
        }
    }

    pub fn on_key(&mut self, k: KeyEvent) -> Action {
        if k.kind == KeyEventKind::Release {
            return Action::None;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);

        // Approval dialog: only digits, arrows+enter and esc decide. Any other
        // typing goes into the input as a note for a decline, so a stray
        // keystroke can never approve anything.
        if let Some(ap) = &mut self.approval {
            let deny = |a: &mut App| {
                let note =
                    (!a.input.text.trim().is_empty()).then(|| a.input.take().trim().to_string());
                a.answer_approval(ApprovalAnswer::Deny { note });
            };
            match k.code {
                KeyCode::Up => ap.selected = ap.selected.saturating_sub(1),
                KeyCode::Down => ap.selected = (ap.selected + 1).min(2),
                KeyCode::Char('1') => self.answer_approval(ApprovalAnswer::Once),
                KeyCode::Char('2') => self.answer_approval(ApprovalAnswer::Session),
                KeyCode::Char('3') | KeyCode::Esc => deny(self),
                KeyCode::Enter => match ap.selected {
                    0 => self.answer_approval(ApprovalAnswer::Once),
                    1 => self.answer_approval(ApprovalAnswer::Session),
                    _ => deny(self),
                },
                KeyCode::Char('c') if ctrl => {
                    self.answer_approval(ApprovalAnswer::Deny {
                        note: Some("interrupted".into()),
                    });
                    return Action::Interrupt;
                }
                KeyCode::Backspace => self.input.backspace(),
                KeyCode::Char(c) if !ctrl => self.input.insert(c),
                _ => {}
            }
            return Action::None;
        }

        // Slash palette navigation.
        if let Some(items) = self.palette()
            && !items.is_empty()
        {
            let n = items.len();
            let sel = self.palette_sel.min(n - 1);
            match k.code {
                KeyCode::Up => {
                    self.palette_sel = (sel + n - 1) % n;
                    return Action::None;
                }
                KeyCode::Down => {
                    self.palette_sel = (sel + 1) % n;
                    return Action::None;
                }
                KeyCode::Tab => {
                    self.accept_palette(&items[sel]);
                    return Action::None;
                }
                KeyCode::Enter if !alt && !shift => {
                    let it = items[sel].clone();
                    self.accept_palette(&it);
                    if !it.runnable {
                        return Action::None;
                    }
                    let cmd = self.input.take();
                    return self.slash(cmd.trim());
                }
                KeyCode::Esc => {
                    self.palette_closed_for = Some(self.input.text.clone());
                    return Action::None;
                }
                _ => {}
            }
        }

        match k.code {
            KeyCode::Char('c') if ctrl => {
                if self.busy {
                    return Action::Interrupt;
                }
                if !self.input.text.is_empty() {
                    self.input.clear();
                    return Action::None;
                }
                if self
                    .ctrl_c_at
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                {
                    return Action::Quit;
                }
                self.ctrl_c_at = Some(Instant::now());
                self.flash("press ctrl+c again to exit");
            }
            KeyCode::Char('d') if ctrl && self.input.text.is_empty() => return Action::Quit,
            KeyCode::Esc => {
                if self.busy {
                    return Action::Interrupt;
                }
                if !self.queued.is_empty() {
                    self.queued.clear();
                    self.flash("cleared queued messages");
                }
            }
            KeyCode::BackTab => {
                let m = self.mode.get().next();
                self.mode.set(m);
                self.flash(format!("mode: {}", mode_help(m)));
            }
            KeyCode::Char('o') if ctrl => self.expanded = !self.expanded,
            KeyCode::Char('l') if ctrl => {}
            KeyCode::Char('w') if ctrl => self.input.delete_word(),
            KeyCode::Char('u') if ctrl => self.input.clear(),
            KeyCode::Char('a') if ctrl => self.input.home(),
            KeyCode::Char('e') if ctrl => self.input.end(),
            KeyCode::Char('j') if ctrl => self.input.insert('\n'),
            KeyCode::Enter if alt || shift => self.input.insert('\n'),
            KeyCode::Enter => {
                // Trailing backslash = newline (works in every terminal).
                if self.input.text[..self.input.cursor].ends_with('\\') {
                    self.input.backspace();
                    self.input.insert('\n');
                    return Action::None;
                }
                let text = self.input.text.trim().to_string();
                if text.is_empty() {
                    return Action::None;
                }
                if text.starts_with('/') {
                    self.input.take();
                    return self.slash(&text);
                }
                let text = self.input.take().trim().to_string();
                if self.busy {
                    self.queued.push(text);
                    self.flash("queued; sends when the current turn ends (esc clears the queue)");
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
            KeyCode::Up if shift => self.scroll = self.scroll.saturating_add(1),
            KeyCode::Down if shift => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Up if !self.input.is_multiline() => self.input.history_prev(),
            KeyCode::Down if !self.input.is_multiline() => self.input.history_next(),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_add(10),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::Tab => self.input.insert_str("  "),
            KeyCode::Char(c) => {
                self.input.insert(c);
                self.palette_sel = 0;
            }
            _ => {}
        }
        Action::None
    }

    /// Palette items for the current input (None = hidden).
    pub fn palette(&self) -> Option<Vec<crate::palette::Item>> {
        if self.approval.is_some()
            || self.palette_closed_for.as_deref() == Some(self.input.text.as_str())
        {
            return None;
        }
        crate::palette::items(&self.input.text)
    }

    fn accept_palette(&mut self, it: &crate::palette::Item) {
        self.input.clear();
        self.input.insert_str(&it.completion);
        self.palette_sel = 0;
    }

    fn slash(&mut self, cmd: &str) -> Action {
        let mut parts = cmd.split_whitespace();
        let name = parts.next().unwrap_or("");
        let arg = parts.next();
        match name {
            "/help" | "/?" => self.entries.push(Entry::Info(HELP.into())),
            "/exit" | "/quit" | "/q" => return Action::Quit,
            "/clear" | "/new" => {
                if self.busy {
                    self.flash("can't clear while working; esc first");
                } else {
                    self.entries.truncate(1);
                    self.todos.clear();
                    self.context_tokens = 0;
                    return Action::Clear;
                }
            }
            "/mode" => match arg.map(parse_mode) {
                Some(Some(m)) => {
                    self.mode.set(m);
                    self.flash(format!("mode: {}", mode_help(m)));
                }
                _ => self.entries.push(Entry::Info(format!(
                    "mode is {} · /mode ask | accept-edits | plan | auto\n{}",
                    self.mode.get().label(),
                    [Mode::Ask, Mode::AcceptEdits, Mode::Plan, Mode::Auto].map(|m| format!("  {}: {}", m.label(), mode_help(m))).join("\n")
                ))),
            },
            "/context" => {
                let pct = if self.context_window > 0 {
                    self.context_tokens as f64 / self.context_window as f64
                } else {
                    0.0
                };
                let filled = ((pct * 30.0).round() as usize).min(30);
                self.entries.push(Entry::Info(format!(
                    "context  [{}{}] {:.0}% used · {}K of {}K tokens\ncache    {:.0}% of the prompt came from cache last request\n{}",
                    "█".repeat(filled),
                    "░".repeat(30 - filled),
                    pct * 100.0,
                    self.context_tokens / 1000,
                    self.context_window / 1000,
                    self.cache_hit * 100.0,
                    if pct > 0.7 {
                        "it's getting full: /clear starts fresh (Claude compacts old turns automatically)"
                    } else {
                        "plenty of room"
                    }
                )));
            }
            "/budget" => self.entries.push(match &self.budget {
                None => Entry::Info(format!(
                    "no gateway budget: this session isn't using a HAL gateway\nsession spend ${:.4}",
                    self.session_cost
                )),
                Some(b) => {
                    let line = |who: &str, spent: f64, cap: Option<f64>| match cap {
                        Some(c) if c > 0.0 => format!(
                            "{who:<14} ${spent:.2} of ${c:.2} this month ({:.0}%)",
                            spent / c * 100.0
                        ),
                        _ => format!("{who:<14} ${spent:.2} this month (no cap)"),
                    };
                    Entry::Info(format!(
                        "{}\n{}\nthis session   ${:.4}",
                        line("you", b.user_spent, b.user_cap),
                        line(&format!("team {}", b.team), b.team_spent, b.team_cap),
                        self.session_cost
                    ))
                }
            }),
            "/diff" => self.entries.push(Entry::Diff(git_diff(&self.workspace))),
            "/status" | "/cost" => self.entries.push(Entry::Info(format!(
                "model {} via {}\nmode {} · sandbox {}\ncontext {}K tokens · cache hit {:.0}% · session ${:.4}\nsession {}",
                self.model,
                self.backend,
                self.mode.get().label(),
                if self.sandbox { "on" } else { "off" },
                self.context_tokens / 1000,
                self.cache_hit * 100.0,
                self.session_cost,
                self.session_id.clone().unwrap_or_else(|| "-".into())
            ))),
            "/todos" => self.entries.push(Entry::Info(hal_tools::todo::render(&self.todos))),
            "/expand" => self.expanded = !self.expanded,
            other => self.flash(format!("unknown command {other}; /help lists commands")),
        }
        Action::None
    }
}

/// Plain error copy: what happened, then the next step on the last line.
pub fn error_copy(detail: Option<&str>) -> String {
    let d = detail.unwrap_or("the turn failed");
    let (kind, rest) = d.split_once(": ").unwrap_or(("", d));
    match kind {
        "Network" => format!(
            "couldn't reach the model: {rest}\ncheck the network or the gateway URL (/status), then send again"
        ),
        "Auth" => format!(
            "the model provider rejected the credentials: {rest}\nrun `hal login` (or check ANTHROPIC_API_KEY), then send again"
        ),
        "RateLimited" | "Overloaded" => {
            format!(
                "the model is busy and HAL's retries ran out: {rest}\nwait a minute, then send again"
            )
        }
        "TooLarge" => format!(
            "the request was too large: {rest}\n/clear to start fresh, or ask about fewer files at once"
        ),
        _ => format!("{d}\nsend again to retry, or /status to check the setup"),
    }
}

/// `git diff --stat` and the diff itself, for /diff (capped).
fn git_diff(ws: &str) -> Vec<String> {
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

fn parse_mode(s: &str) -> Option<Mode> {
    Some(match s {
        "ask" => Mode::Ask,
        "accept-edits" | "edits" => Mode::AcceptEdits,
        "plan" => Mode::Plan,
        "auto" => Mode::Auto,
        _ => return None,
    })
}

pub fn mode_help(m: Mode) -> &'static str {
    match m {
        Mode::Ask => "ask before edits and unsandboxed commands",
        Mode::AcceptEdits => "edits in the workspace run without asking",
        Mode::Plan => "read-only: explore and propose a plan",
        Mode::Auto => "no prompts; sandbox and hard limits still apply",
    }
}

pub const HELP: &str = "commands
  /help            this list
  /clear           start a fresh conversation (same session log)
  /mode [m]        ask | accept-edits | plan | auto
  /status          model, mode, context, cost
  /context         how full the context window is
  /diff            what changed since the last commit
  /budget          gateway budget for you and your team
  /todos           current todo list
  /expand          toggle tool output and thinking (ctrl+o)
  /exit            quit (or ctrl+d, ctrl+c twice)
keys
  enter send · while working, enter queues · \\+enter, alt+enter, ctrl+j newline
  esc interrupt · shift+tab cycle mode · ctrl+o details · pgup/pgdn scroll
  approvals: ↑↓+enter or 1 once · 2 this session · 3/esc decline (type first to add a note)";

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        App::new(
            ModeCell::default(),
            "m".into(),
            "b".into(),
            true,
            "/w",
            None,
        )
    }
    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    #[test]
    fn enter_submits_or_queues() {
        let mut a = app();
        for c in "hi".chars() {
            a.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(a.on_key(key(KeyCode::Enter)), Action::Submit("hi".into()));
        a.begin_turn("hi");
        a.on_key(key(KeyCode::Char('x')));
        assert_eq!(a.on_key(key(KeyCode::Enter)), Action::None);
        assert_eq!(a.queued, vec!["x".to_string()]);
        assert_eq!(a.on_key(key(KeyCode::Esc)), Action::Interrupt);
        let next = a.on_agent_event(AgentEvent::TurnEnded {
            reason: EndReason::Interrupted,
            detail: None,
            facts: Default::default(),
        });
        assert_eq!(next.as_deref(), Some("x"));
    }

    #[test]
    fn streaming_text_and_tools_render_in_order() {
        let mut a = app();
        a.begin_turn("q");
        a.on_agent_event(AgentEvent::Delta(StreamDelta::Text {
            text: "Look".into(),
        }));
        a.on_agent_event(AgentEvent::Delta(StreamDelta::Text { text: "ing".into() }));
        a.on_agent_event(AgentEvent::ToolStarted {
            id: "t1".into(),
            name: "bash".into(),
            summary: "bash: ls".into(),
        });
        a.on_agent_event(AgentEvent::ToolFinished {
            id: "t1".into(),
            name: "bash".into(),
            is_error: false,
            preview: "a".into(),
            ms: 3,
        });
        a.on_agent_event(AgentEvent::Delta(StreamDelta::Text {
            text: "Done".into(),
        }));
        let kinds: Vec<String> = a
            .entries
            .iter()
            .skip(2)
            .map(|e| match e {
                Entry::Assistant(s) => format!("A:{s}"),
                Entry::Tool { status, .. } => format!("T:{status:?}"),
                _ => "?".into(),
            })
            .collect();
        assert_eq!(kinds, vec!["A:Looking", "T:Ok", "A:Done"]);
    }

    #[test]
    fn approval_keys_reply() {
        let mut a = app();
        let (tx, mut rx) = oneshot::channel();
        a.on_agent_event(AgentEvent::ApprovalNeeded {
            id: "t".into(),
            summary: "edit a".into(),
            reason: "edits".into(),
            detail: "-a\n+b".into(),
            grant: Grant {
                tool: "edit_file".into(),
                pattern: None,
            },
            reply: tx,
        });
        // Letters never approve: they become the decline note.
        for c in "ya use sed".chars() {
            a.on_key(key(KeyCode::Char(c)));
        }
        assert!(a.approval.is_some());
        assert!(rx.try_recv().is_err());
        a.on_key(key(KeyCode::Esc));
        assert_eq!(
            rx.try_recv().unwrap(),
            ApprovalAnswer::Deny {
                note: Some("ya use sed".into())
            }
        );
        assert!(a.approval.is_none());
    }

    #[test]
    fn slash_palette_navigates_and_runs() {
        let mut a = app();
        a.on_key(key(KeyCode::Char('/')));
        assert_eq!(a.palette().unwrap().len(), crate::palette::COMMANDS.len());
        // Filter to /mode, Enter completes (needs an argument) instead of running.
        for c in "mo".chars() {
            a.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(a.on_key(key(KeyCode::Enter)), Action::None);
        assert_eq!(a.input.text, "/mode ");
        // Argument choices: down to accept-edits, Enter runs it.
        a.on_key(key(KeyCode::Down));
        assert_eq!(a.on_key(key(KeyCode::Enter)), Action::None);
        assert_eq!(a.mode.get(), Mode::AcceptEdits);
        assert!(a.input.text.is_empty());
        // Esc hides the palette for the current text only.
        a.on_key(key(KeyCode::Char('/')));
        a.on_key(key(KeyCode::Esc));
        assert!(a.palette().is_none());
        a.on_key(key(KeyCode::Char('e')));
        assert!(a.palette().is_some());
        // Tab completes the highlighted runnable command; Enter then runs it.
        a.input.clear();
        for c in "/ex".chars() {
            a.on_key(key(KeyCode::Char(c)));
        }
        a.on_key(key(KeyCode::Tab));
        assert_eq!(a.input.text, "/exit");
        assert_eq!(a.on_key(key(KeyCode::Enter)), Action::Quit);
    }

    #[test]
    fn shift_tab_cycles_shared_mode() {
        let mut a = app();
        let cell = a.mode.clone();
        a.on_key(key(KeyCode::BackTab));
        assert_eq!(cell.get(), Mode::AcceptEdits);
        a.on_key(key(KeyCode::Char('/')));
        for c in "mode plan".chars() {
            a.on_key(key(KeyCode::Char(c)));
        }
        a.on_key(key(KeyCode::Enter));
        assert_eq!(cell.get(), Mode::Plan);
    }
}
