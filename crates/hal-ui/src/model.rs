//! The UI's event bus and state. The UI only listens: every change arrives as
//! a `UiEvent` (from the real agent loop via an adapter in hal-tui, or from
//! the mock backend in `demo`), and `Session::apply` folds it into state that
//! the screens render. Pure; no IO.

use crate::sprites::Pose;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolMark {
    Ok,
    Running,
    Fail,
    Waiting,
    Cached,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolLine {
    pub id: String,
    pub icon: String,
    pub name: String,
    pub args: String,
    pub result: String,
    pub mark: ToolMark,
    /// Right-aligned result colour override (e.g. "+138 lines" in green).
    pub result_tone: ResultTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultTone {
    Dim,
    Ok,
    Bad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanState {
    Done,
    Active,
    Todo,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanItem {
    pub text: String,
    pub state: PlanState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Ctx,
    Add,
    Del,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub n: u32,
    pub text: String,
}

/// A finished sherpa in the summit header (`✓ s1 FLORES-200`).
#[derive(Debug, Clone, PartialEq)]
pub struct SherpaDone {
    pub label: String,
    pub name: String,
    /// It finished; false when it was stopped or cut off.
    pub ok: bool,
}

/// The "Summit reached" card at the end of a task.
#[derive(Debug, Clone, PartialEq)]
pub struct SummitCard {
    pub elapsed: String,
    pub tokens: String,
    pub headline: String,
    pub files_changed: u32,
    pub added: u32,
    pub removed: u32,
    /// e.g. "41 tests passed"
    pub tests: Option<String>,
    /// Optional result table: header columns and rows (first row highlighted
    /// as the new result when `highlight_last`).
    pub table: Option<ResultTable>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResultTable {
    /// (title, width, right-aligned)
    pub cols: Vec<(String, usize, bool)>,
    pub rows: Vec<Vec<String>>,
    /// Index of the row shown as the winner (bold, numbers in turquoise).
    pub best: Option<usize>,
}

/// One block of the transcript; each is preceded by a blank row.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    User(String),
    Thought {
        secs: f64,
        lines: Vec<String>,
    },
    Tools(Vec<ToolLine>),
    Plan {
        items: Vec<PlanItem>,
        hint: Option<String>,
    },
    Diff(Vec<DiffLine>),
    Text(Vec<String>),
    Files(Vec<String>),
    /// `◆ summit  sending 3 sherpas up in parallel — …`
    SummitStart {
        note: String,
    },
    /// `✓ ▲ summit  3 sherpas · 3m 12s` and the per-sherpa checks.
    SummitDone {
        note: String,
        sherpas: Vec<SherpaDone>,
    },
    Card(SummitCard),
    Notice {
        tone: Tone,
        title: String,
        body: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Bad,
    Info,
    Hal,
}

/// The live stage panel (bottom dock while working).
#[derive(Debug, Clone, PartialEq)]
pub struct StageView {
    pub pose: Pose,
    /// Box title, e.g. "◆ carving".
    pub title: String,
    /// Verb in turquoise bold, then the target in white.
    pub verb: String,
    pub target: String,
    pub detail: String,
    /// Progress 0..1, with a label like "86 / ~140 lines".
    pub progress: Option<(f64, String)>,
    /// e.g. "00:12 · 3.1k tokens"
    pub footer: Option<String>,
    /// Streaming preview, e.g. `+ class DevanagariPreTokenizer:` lines.
    pub preview: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PermissionView {
    pub id: String,
    pub title: String,
    pub command: Option<String>,
    pub detail: String,
    pub options: Vec<String>,
    pub selected: usize,
    pub footer: String,
    /// Set when this card asks to route the task up to Claude (screen 10).
    pub route: Option<RouteCard>,
}

/// The "route up to Claude?" card's facts.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteCard {
    /// (lane label, model, cost, note) for local and Claude.
    pub lanes: Vec<(String, String, String, String)>,
    /// What leaves the machine.
    pub leaves: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sherpa {
    pub label: String,
    pub dataset: String,
    pub progress: f64,
    pub activity: String,
    pub pose: Pose,
    /// Cost and tokens so far; empty before its first model reply.
    pub spend: String,
    /// Its model, when it isn't the session's.
    pub model: String,
    /// Chosen with tab: ctrl+k stops this one.
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Dock {
    None,
    Stage(StageView),
    Permission(PermissionView),
    Summit(Vec<Sherpa>),
}

/// Typed events: what happened, never how to draw it.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    SessionStart {
        model: String,
        cwd: String,
    },
    Mode(String),
    UserMessage(String),
    ThinkingStart,
    ThinkingEnd {
        secs: f64,
        summary: Vec<String>,
    },
    ToolCall {
        id: String,
        name: String,
        args: String,
    },
    ToolResult {
        id: String,
        ok: bool,
        result: String,
        cached: bool,
        tone: ResultTone,
    },
    PlanUpdate {
        items: Vec<PlanItem>,
        hint: Option<String>,
    },
    StageProgress(StageView),
    DiffShown(Vec<DiffLine>),
    PermissionRequest(PermissionView),
    PermissionSelect(usize),
    PermissionAnswer {
        id: String,
        choice: usize,
    },
    SummitStart {
        note: String,
        sherpas: Vec<Sherpa>,
    },
    SubagentProgress(Sherpa),
    SummitDone {
        note: String,
        sherpas: Vec<SherpaDone>,
        card: SummitCard,
    },
    AssistantText(Vec<String>),
    FilesTouched(Vec<String>),
    Notice {
        tone: Tone,
        title: String,
        body: String,
    },
    Status {
        activity: String,
        ctx: f64,
        timer: Option<String>,
        tokens: Option<String>,
    },
    TurnEnd,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusBar {
    pub mode: String,
    pub activity: String,
    /// Activity shown in turquoise (waiting on the human) instead of dim.
    pub attention: bool,
    pub ctx: f64,
    pub timer: Option<String>,
    pub tokens: Option<String>,
    pub yeti_on: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub model: String,
    pub cwd: String,
    pub blocks: Vec<Block>,
    pub dock: Dock,
    pub status: StatusBar,
    /// Text typed in the prompt box.
    pub input: String,
    /// Cursor position in `input`, in chars (None = at the end).
    pub input_cursor: Option<usize>,
    pub busy: bool,
    /// When set, `/yeti off`: stage poses become a one-line spinner.
    pub yeti: bool,
    /// ctrl+o: show whole thoughts instead of their first two lines.
    pub expand: bool,
    /// ctrl+t: show the plan block.
    pub show_plan: bool,
    /// Stage panel height while it grows or shrinks (None = full, 14 rows).
    pub stage_h: Option<i32>,
    /// Live app: while HAL works, the plan is pinned above the stage as a
    /// task list instead of sitting in the transcript.
    pub tasks_pinned: bool,
    /// The task list's header note, e.g. "(26s · ↓ 2.1k tokens)".
    pub tasks_note: String,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            model: String::new(),
            cwd: String::new(),
            blocks: vec![],
            dock: Dock::None,
            status: StatusBar {
                mode: "ask mode".into(),
                activity: "idle".into(),
                attention: false,
                ctx: 0.0,
                timer: None,
                tokens: None,
                yeti_on: true,
            },
            input: String::new(),
            input_cursor: None,
            busy: false,
            yeti: true,
            expand: false,
            show_plan: true,
            stage_h: None,
            tasks_pinned: false,
            tasks_note: String::new(),
        }
    }
}

/// The pose that shows a tool at work (one pose per event).
pub fn pose_for_tool(name: &str) -> Pose {
    match name {
        "read" | "read_file" | "view" => Pose::Read,
        "grep" | "glob" | "search" | "find" => Pose::Scout,
        "fetch" | "web" | "web.search" | "web_search" | "web_fetch" => Pose::Web,
        "write" | "edit" | "write_file" | "edit_file" => Pose::Carve,
        "bash" | "run" | "shell" => Pose::Chiya,
        "plan" | "todo" | "todo_write" => Pose::Flags,
        "compact" | "pack" => Pose::Pack,
        "commons" | "commons_search" => Pose::Commons,
        "claude" | "bridge" => Pose::Rope,
        "advisor" => Pose::Lantern,
        "batch" | "delegate" | "schedule" => Pose::Caravan,
        _ => Pose::Think,
    }
}

/// Icon in the tool line, by tool.
pub fn icon_for_tool(name: &str) -> &'static str {
    match name {
        "grep" | "glob" | "search" | "find" => "⌕",
        "read" | "read_file" | "view" => "▤",
        "fetch" | "web" | "web_search" | "web_fetch" => "◎",
        "write" | "edit" | "write_file" | "edit_file" => "▱",
        "bash" | "run" | "shell" => "$",
        "todo" | "todo_write" | "plan" => "☰",
        "delegate" => "⑂",
        _ => "◆",
    }
}

/// Short display name (the bold 6-column function name).
pub fn display_name(name: &str) -> &str {
    match name {
        "read_file" => "read",
        "write_file" => "write",
        "edit_file" => "edit",
        "todo_write" => "plan",
        other => other,
    }
}

impl Session {
    pub fn new(model: &str, cwd: &str) -> Self {
        Session {
            model: model.into(),
            cwd: cwd.into(),
            ..Default::default()
        }
    }

    fn tools_block(&mut self) -> &mut Vec<ToolLine> {
        if !matches!(self.blocks.last(), Some(Block::Tools(_))) {
            self.blocks.push(Block::Tools(vec![]));
        }
        match self.blocks.last_mut() {
            Some(Block::Tools(v)) => v,
            _ => unreachable!(),
        }
    }

    pub fn apply(&mut self, ev: UiEvent) {
        match ev {
            UiEvent::SessionStart { model, cwd } => {
                self.model = model;
                self.cwd = cwd;
            }
            UiEvent::Mode(m) => self.status.mode = m,
            UiEvent::UserMessage(t) => {
                self.blocks.push(Block::User(t));
                self.busy = true;
            }
            UiEvent::ThinkingStart => {
                self.busy = true;
                self.status.activity = "thinking".into();
                self.dock = Dock::Stage(StageView {
                    pose: Pose::Think,
                    title: "◆ thinking".into(),
                    verb: "Thinking".into(),
                    target: String::new(),
                    detail: "eyes up, thought cloud fills".into(),
                    progress: None,
                    footer: None,
                    preview: vec![],
                });
            }
            UiEvent::ThinkingEnd { secs, summary } => {
                self.blocks.push(Block::Thought {
                    secs,
                    lines: summary,
                });
            }
            UiEvent::ToolCall { id, name, args } => {
                let icon = icon_for_tool(&name).to_string();
                let shown = display_name(&name).to_string();
                self.tools_block().push(ToolLine {
                    id,
                    icon,
                    name: shown,
                    args,
                    result: String::new(),
                    mark: ToolMark::Running,
                    result_tone: ResultTone::Dim,
                });
                self.status.activity = crate::sprites::Pose::info(pose_for_tool(&name))
                    .verb
                    .to_lowercase();
            }
            UiEvent::ToolResult {
                id,
                ok,
                result,
                cached,
                tone,
            } => {
                for b in self.blocks.iter_mut().rev() {
                    if let Block::Tools(v) = b
                        && let Some(t) = v.iter_mut().find(|t| t.id == id)
                    {
                        t.mark = if cached {
                            ToolMark::Cached
                        } else if ok {
                            ToolMark::Ok
                        } else {
                            ToolMark::Fail
                        };
                        t.result = result;
                        t.result_tone = if ok { tone } else { ResultTone::Bad };
                        break;
                    }
                }
            }
            UiEvent::PlanUpdate { items, hint } => {
                // One plan block, updated in place.
                if let Some(Block::Plan { items: i, hint: h }) = self
                    .blocks
                    .iter_mut()
                    .rev()
                    .find(|b| matches!(b, Block::Plan { .. }))
                {
                    *i = items;
                    *h = hint;
                } else {
                    self.blocks.push(Block::Plan { items, hint });
                }
            }
            UiEvent::StageProgress(s) => {
                self.status.activity = s.title.trim_start_matches("◆ ").to_string();
                self.status.attention = false;
                self.dock = Dock::Stage(s);
            }
            UiEvent::DiffShown(lines) => self.blocks.push(Block::Diff(lines)),
            UiEvent::PermissionRequest(p) => {
                self.status.activity = "waiting for permission".into();
                self.status.attention = true;
                self.dock = Dock::Permission(p);
            }
            UiEvent::PermissionSelect(i) => {
                if let Dock::Permission(p) = &mut self.dock {
                    p.selected = i.min(p.options.len().saturating_sub(1));
                }
            }
            UiEvent::PermissionAnswer { .. } => {
                self.status.attention = false;
                self.dock = Dock::None;
            }
            UiEvent::SummitStart { note, sherpas } => {
                self.blocks.push(Block::SummitStart { note });
                self.dock = Dock::Summit(sherpas);
            }
            UiEvent::SubagentProgress(s) => {
                if let Dock::Summit(v) = &mut self.dock
                    && let Some(x) = v.iter_mut().find(|x| x.label == s.label)
                {
                    *x = s;
                }
            }
            UiEvent::SummitDone {
                note,
                sherpas,
                card,
            } => {
                self.blocks.push(Block::SummitDone { note, sherpas });
                self.blocks.push(Block::Card(card));
                self.dock = Dock::None;
            }
            UiEvent::AssistantText(lines) => self.blocks.push(Block::Text(lines)),
            UiEvent::FilesTouched(f) => self.blocks.push(Block::Files(f)),
            UiEvent::Notice { tone, title, body } => {
                self.blocks.push(Block::Notice { tone, title, body })
            }
            UiEvent::Status {
                activity,
                ctx,
                timer,
                tokens,
            } => {
                self.status.activity = activity;
                self.status.ctx = ctx;
                self.status.timer = timer;
                self.status.tokens = tokens;
            }
            UiEvent::TurnEnd => {
                self.busy = false;
                self.dock = Dock::None;
                self.status.activity = "idle".into();
                self.status.attention = false;
                self.status.timer = None;
            }
        }
    }
}
