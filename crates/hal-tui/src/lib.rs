//! HAL terminal UI. The agent runs on its own task; the UI listens to its
//! events (adapted onto `hal_ui::model`'s bus in `live`) and draws `hal_ui`
//! screens, so typing, scrolling and mode switches never wait on the model.

pub mod cases;
pub mod draw;
mod helpers;
mod input;
pub mod live;
pub mod models;
mod palette;
pub mod panels;
pub mod showcase;

use anyhow::Result;
use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, EnableBracketedPaste, EnableFocusChange, Event,
    EventStream, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures::StreamExt;
use hal_core::{Agent, AgentEvent};
use hal_proto::{Block as PBlock, KnownBlock, Role};
use hal_ui::model::{Block, ResultTone, ToolLine, ToolMark, display_name, icon_for_tool};
use hal_ui::screens::core::{HomeView, Trek, TrekItem};
use live::{Action, Live};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use live::Budget;

enum Cmd {
    Submit(String),
    /// The model picker chose another provider and model.
    SetProvider(Arc<dyn hal_providers::Provider>, String),
    SetEffort(Option<String>),
    Clear,
    Resume(Box<hal_core::SessionLog>, Vec<hal_proto::Message>),
    /// `/claude`: route the next task to Claude.
    Claude,
    /// Take over MCP servers and connections that changed.
    Connections,
}

/// Fetches the gateway budget; called at startup and after every turn.
pub type BudgetSource = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Budget>> + Send>>
        + Send
        + Sync,
>;

/// Uploads a session log's new lines after each turn (session sync).
pub type SyncSource = Arc<
    dyn Fn(std::path::PathBuf) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

#[derive(Default, Clone)]
pub struct TuiOpts {
    pub budget: Option<BudgetSource>,
    pub sync: Option<SyncSource>,
    /// Play the boot intro first (interactive terminals, not --no-intro).
    pub intro: bool,
    /// Home screen: what this machine is connected to (gateway, servers…).
    pub connected: Vec<String>,
    /// Status-bar badge on home, e.g. "HAL org" or "local".
    pub badge: String,
    /// Org functions the user's role hides (hal_proto::functions ids).
    pub hidden: Vec<String>,
    /// Where `/model` gets providers and models (None: a preview).
    pub models: Option<Arc<dyn models::ModelSource>>,
    /// Live panels for slash commands (None: previews).
    pub panels: Option<Arc<dyn panels::PanelSource>>,
    /// Makes test cases from turns (None: not here).
    pub cases: Option<Arc<dyn cases::CaseSource>>,
}

/// Results of the picker's background work.
enum UiMsg {
    Groups(Vec<models::Group>),
    Picked(Result<(models::Pick, Arc<dyn hal_providers::Provider>, String), String>),
    Added(Result<String, String>),
    Panel(String, panels::Panel),
    Applied(String, Result<panels::Applied, String>),
    /// A test case is on offer, or no longer.
    Case(Option<cases::Offer>),
    CaseSaved(Result<String, String>),
    /// A study started (its id), or why not.
    StudyStarted(Result<String, String>),
    /// The question and the answer.
    Studied(String, Vec<String>),
}

/// `/home/u/code/x` → `~/code/x`.
pub fn tilde(p: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && p.starts_with(&h) => format!("~{}", &p[h.len()..]),
        _ => p.to_string(),
    }
}

fn age(t: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(t)
        .unwrap_or_default()
        .as_secs();
    match secs {
        0..3600 => format!("{}m ago", (secs / 60).max(1)),
        3600..86_400 => format!("{}h ago", secs / 3600),
        86_400..172_800 => "yesterday".into(),
        _ => {
            let days = secs / 86_400;
            if days < 7 {
                format!("{days} days ago")
            } else {
                format!("{}w ago", days / 7)
            }
        }
    }
}

/// Saved sessions in this workspace, newest first, with their files: the
/// home screen shows three, the trek menu (←) all of them up to `limit`.
pub fn load_treks(ws: &Path, skip: Option<&str>, limit: usize) -> Vec<(TrekItem, PathBuf)> {
    let dir = hal_core::SessionLog::sessions_dir(ws);
    let mut files: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .map(|r| {
            r.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut out = vec![];
    for (mtime, path) in files {
        if skip.is_some_and(|s| path.to_string_lossy().contains(s)) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(item) = parse_trek(&raw, age(mtime)) {
            out.push((item, path));
        }
        if out.len() == limit {
            break;
        }
    }
    out
}

/// One session log → its menu entry (None when the user never said anything).
fn parse_trek(raw: &str, when: String) -> Option<TrekItem> {
    let mut it = TrekItem {
        when,
        ..Default::default()
    };
    let mut title = None;
    let mut ending = None;
    for line in raw.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match v["type"].as_str() {
            Some("meta") => {
                it.model = v["model"].as_str().unwrap_or("").to_string();
                // "2026-12-01T23:56:51+05:45" → "2026-12-01 23:56"
                let c = v["created"].as_str().unwrap_or("");
                if c.len() >= 16 {
                    it.started = format!("{} {}", &c[..10], &c[11..16]);
                }
            }
            Some("usage") => it.cost_usd += v["cost_usd"].as_f64().unwrap_or(0.0),
            Some("note") if v["level"] == "end" => {
                ending = v["text"].as_str().map(str::to_owned);
            }
            _ => {}
        }
        let Some(content) = v["message"]["content"].as_array() else {
            continue;
        };
        if v["message"]["role"] == "user" {
            let text = content.iter().find_map(|b| {
                b["text"]
                    .as_str()
                    .filter(|t| !t.starts_with("<env>") && !t.starts_with("<system-reminder>"))
            });
            if let Some(t) = text {
                it.turns += 1;
                title.get_or_insert_with(|| t.to_string());
            }
        } else {
            for b in content {
                match b["type"].as_str() {
                    Some("tool_use") => it.tool_calls += 1,
                    Some("text") => {
                        let t = b["text"].as_str().unwrap_or("").trim();
                        if let Some(first) = t.lines().find(|l| !l.trim().is_empty()) {
                            it.last_reply = first.trim().to_string();
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    it.title = title?.lines().next().unwrap_or("").to_string();
    (it.status, it.done) = match ending.as_deref() {
        Some(e) if e.starts_with("Done") => ("✓ summit".to_string(), true),
        Some(e) if e.starts_with("Interrupted") => ("◐ paused".to_string(), false),
        Some(_) => ("✗ stopped".to_string(), false),
        None => ("◐ unfinished".to_string(), false),
    };
    Some(it)
}

/// A menu entry as the home screen's "Your recent treks" row.
pub fn trek_row(it: &TrekItem) -> Trek {
    Trek {
        when: it.when.clone(),
        title: it.title.clone(),
        status: it.status.clone(),
        done: it.done,
    }
}

/// Rebuild the transcript of a resumed session.
fn replay(live: &mut Live, messages: &[hal_proto::Message]) {
    let mut n = 0;
    for m in messages {
        match m.role {
            Role::User => {
                for b in &m.content {
                    if let PBlock::Known(KnownBlock::Text { text, .. }) = b
                        && !text.starts_with("<env>")
                        && !text.starts_with("<system-reminder>")
                    {
                        live.s
                            .blocks
                            .push(Block::User(text.lines().next().unwrap_or("").to_string()));
                    }
                }
            }
            Role::Assistant => {
                let text = m.text();
                if !text.trim().is_empty() {
                    live.s
                        .blocks
                        .push(Block::Text(live::wrap(text.trim(), 106)));
                }
                let calls = m.tool_calls();
                if !calls.is_empty() {
                    live.s.blocks.push(Block::Tools(
                        calls
                            .iter()
                            .map(|c| ToolLine {
                                id: c.id.clone(),
                                icon: icon_for_tool(&c.name).into(),
                                name: display_name(&c.name).into(),
                                args: c
                                    .input
                                    .get("path")
                                    .or_else(|| c.input.get("command"))
                                    .or_else(|| c.input.get("pattern"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                result: String::new(),
                                mark: ToolMark::Ok,
                                result_tone: ResultTone::Dim,
                            })
                            .collect(),
                    ));
                }
            }
            _ => {}
        }
        n += 1;
    }
    if n > 0 {
        live.started = true;
        live.s.blocks.push(Block::Notice {
            tone: hal_ui::model::Tone::Info,
            title: format!("Resumed a session with {n} messages"),
            body: String::new(),
        });
    }
}

pub async fn run(agent: Agent, opts: TuiOpts) -> Result<()> {
    let mode = agent.mode.clone();
    let model = agent.cfg.model.clone();
    let research_on = agent.bridge.is_none() && agent.tools.get("research_start").is_some();
    let batch_on = agent.bridge.is_none() && agent.tools.get(hal_core::delegate::NAME).is_some();
    let backend = agent.provider.label();
    let sandbox = agent.ctx.sandbox.active();
    let ws = agent.ctx.workspace.clone();
    let cwd = tilde(&ws.display().to_string());
    let session_id = agent.session_id().map(str::to_owned);
    let window = agent
        .provider
        .context_window()
        .or(agent.cfg.compact_trigger_tokens)
        .unwrap_or(200_000);
    let user = std::env::var("USER").unwrap_or_else(|_| "you".into());
    let treks = load_treks(&ws, session_id.as_deref(), 50);
    let home = HomeView {
        member: user,
        member_note: if opts.budget.is_some() {
            "  · HAL gateway".into()
        } else {
            "  · local session".into()
        },
        model: model.clone(),
        model_note: format!("  · {backend} · {}k ctx", window / 1000),
        cwd: cwd.clone(),
        mode: live::mode_phrase(mode.get()).into(),
        yeti: true,
        recent: treks.iter().take(3).map(|t| trek_row(&t.0)).collect(),
        skills: vec![],
        connected: opts.connected.clone(),
        ctx: 0.0,
        badge: if opts.badge.is_empty() {
            "HAL org".into()
        } else {
            opts.badge.clone()
        },
        input: String::new(),
        mode_label: format!("{} mode", mode.get().label()),
        input_cursor: None,
        picker: None,
        trek_hint: false,
    };
    let mut app = Live::new(mode, &model, &cwd, home, sandbox);
    app.window = window;
    app.treks = treks;
    app.ws = Some(ws.clone());
    app.hidden = opts.hidden.clone();
    app.batch_on = batch_on;
    app.research_on = research_on;
    app.cases_on = opts.cases.is_some();
    app.models_on = opts.models.is_some();
    let panel_source = opts.panels.clone();
    app.panel_names = [
        "skills", "settings", "commons", "mcp", "eco", "research", "improve", "study", "chiya",
        "admin", "verify",
    ]
    .into_iter()
    .filter(|n| panel_source.as_ref().is_some_and(|p| p.has(n)))
    .map(str::to_string)
    .collect();
    let model_source = opts.models.clone();
    let (ui_tx, mut ui_rx) = tokio::sync::mpsc::unbounded_channel::<UiMsg>();
    let load_groups = {
        let src = model_source.clone();
        let tx = ui_tx.clone();
        move || {
            if let Some(src) = src.clone() {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(UiMsg::Groups(src.groups().await));
                });
            }
        }
    };
    let connections = agent.connections.clone();
    app.current_log = agent.session_path().map(Path::to_path_buf);
    // ~/.hal/org/policy.toml (screen 14), else the example org policy.
    app.policy = std::env::var("HOME")
        .ok()
        .and_then(|h| std::fs::read_to_string(format!("{h}/.hal/org/policy.toml")).ok())
        .and_then(|s| hal_ui::policy::Policy::from_toml(&s).ok())
        .unwrap_or_else(hal_ui::policy::Policy::example);
    if std::env::var("HAL_YETI").is_ok_and(|v| v == "off") {
        app.s.yeti = false;
    }
    replay(&mut app, &agent.messages);
    for n in &agent.notes {
        app.startup_note(n);
    }

    let (budget_tx, mut budget_rx) = mpsc::unbounded_channel::<Budget>();
    let refresh_budget = {
        let src = opts.budget.clone();
        move || {
            if let Some(src) = src.clone() {
                let tx = budget_tx.clone();
                tokio::spawn(async move {
                    if let Some(b) = src().await {
                        let _ = tx.send(b);
                    }
                });
            }
        }
    };
    refresh_budget();

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<Cmd>();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
    // Connect in the background; the agent takes the result between turns.
    let refresh_connections = {
        let tx = cmd_tx.downgrade();
        move || {
            if let Some(c) = connections.clone().filter(|c| c.changed()) {
                let tx = tx.clone();
                tokio::spawn(async move {
                    c.current().await;
                    if let Some(tx) = tx.upgrade() {
                        let _ = tx.send(Cmd::Connections);
                    }
                });
            }
        }
    };
    let cancel: Arc<Mutex<CancellationToken>> = Arc::new(Mutex::new(CancellationToken::new()));
    let cancel2 = cancel.clone();
    let cost = Arc::new(Mutex::new(0.0f64));
    let cost2 = cost.clone();
    let (cases, case_tx) = (opts.cases.clone(), ui_tx.clone());
    let agent_task = tokio::spawn(async move {
        let mut agent = agent;
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                Cmd::Submit(text) => {
                    let token = CancellationToken::new();
                    *cancel2.lock().unwrap() = token.clone();
                    if let Some(c) = &cases
                        && c.begin(&text).await
                    {
                        let _ = case_tx.send(UiMsg::Case(None));
                    }
                    agent.sync_connections(&ev_tx, &token).await;
                    let end = agent.run_turn(&text, &ev_tx, &token).await;
                    *cost2.lock().unwrap() = agent.session_cost;
                    if let Some(c) = cases.clone() {
                        c.end(end == hal_core::EndReason::Done, &agent.facts).await;
                        let tx = case_tx.clone();
                        tokio::spawn(async move {
                            if let Some(o) = c.offer().await {
                                let _ = tx.send(UiMsg::Case(Some(o)));
                            }
                        });
                    }
                }
                Cmd::Connections => {
                    agent
                        .sync_connections(&ev_tx, &CancellationToken::new())
                        .await;
                }
                Cmd::Clear => {
                    agent.messages.clear();
                    agent.ctx.todos.lock().unwrap().clear();
                    if let Some(c) = &cases {
                        c.reset();
                    }
                }
                Cmd::Resume(log, messages) => {
                    agent.resume(*log, messages);
                    if let Some(c) = &cases {
                        c.reset();
                    }
                }
                Cmd::SetProvider(p, m) => agent.set_provider(p, m),
                Cmd::SetEffort(e) => agent.set_effort(e),
                Cmd::Claude => {
                    if !agent.request_claude() {
                        let _ = ev_tx.send(AgentEvent::Notice {
                            level: hal_core::NoticeLevel::Warn,
                            text: "no Claude lane: log in with `hal login`, or set ANTHROPIC_API_KEY, to route tasks to Claude".into(),
                        });
                    }
                }
            }
        }
    });

    // Terminal setup with guaranteed restore, including on panic.
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableFocusChange
    )?;
    let enhanced = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    if enhanced {
        let _ = execute!(
            stdout,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        );
    }
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore(enhanced);
        prev_hook(info);
    }));
    let mut term = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
    term.clear()?;
    let mut events = EventStream::new();
    if opts.intro {
        // No term.clear() here: ratatui's clear() reads the cursor position,
        // and with the event stream running that reply never arrives. The
        // next frame repaints every cell anyway.
        showcase::play_boot(&mut term, &mut events, &model).await?;
        // One blank frame wipes the logo through the diff (no cursor query).
        let blank = hal_ui::Term::new(1, 1);
        term.draw(|f| {
            let area = f.area();
            draw::blit(&blank, f.buffer_mut(), area, 1, draw::ColorMode::detect());
        })?;
    }
    let mode_c = draw::ColorMode::detect();
    // The yeti runs at ~4 fps (the reference GIFs use 260 ms frames).
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut follow = tokio::time::interval(Duration::from_secs(3));
    let result: Result<()> = async {
        loop {
            let mut raws = vec![];
            term.draw(|f| {
                let area = f.area();
                if area.width < 80 {
                    draw::too_narrow(f.buffer_mut(), area, mode_c);
                    return;
                }
                let t = app.render(area.width.min(112) as i32, area.height as i32);
                raws = draw::blit(&t, f.buffer_mut(), area, 0, mode_c);
            })?;
            draw::print_raw(&raws)?;
            tokio::select! {
                Some(b) = budget_rx.recv() => app.set_budget(b),
                Some(ev) = ev_rx.recv() => {
                    let mut ended = matches!(ev, AgentEvent::TurnEnded { .. });
                    let mut next = app.on_agent_event(ev);
                    // Drain bursts of stream deltas before redrawing.
                    while let Ok(ev) = ev_rx.try_recv() {
                        ended |= matches!(ev, AgentEvent::TurnEnded { .. });
                        if let Some(n) = app.on_agent_event(ev) { next = Some(n); }
                    }
                    if ended {
                        refresh_budget();
                        // Session sync runs in the background; failures
                        // never interrupt work.
                        if let (Some(sync), Some(log)) = (opts.sync.clone(), app.current_log.clone()) {
                            tokio::spawn(sync(log));
                        }
                    }
                    if let Some(text) = next {
                        app.begin_turn(&text);
                        let _ = cmd_tx.send(Cmd::Submit(live::to_send(text)));
                    }
                }
                Some(Ok(ev)) = events.next() => {
                    let action = match ev {
                        Event::Key(k) => app.on_key(k),
                        Event::Paste(s) => {
                            if let Some(p) = app.model_picker.as_mut() { p.paste(&s); }
                            else { app.input.insert_str(&s.replace("\r\n", "\n").replace('\r', "\n")); }
                            Action::None
                        }
                        Event::FocusLost => { app.focused = false; Action::None }
                        Event::FocusGained => { app.focused = true; Action::None }
                        _ => Action::None,
                    };
                    match action {
                        Action::Submit(text) => {
                            app.begin_turn(&text);
                            let _ = cmd_tx.send(Cmd::Submit(text));
                        }
                        Action::Batch(task) => {
                            app.begin_turn(&format!("/batch {task}"));
                            let _ = cmd_tx.send(Cmd::Submit(live::to_send(format!("/batch {task}"))));
                        }
                        Action::Research(goal) => {
                            app.begin_turn(&format!("/research {goal}"));
                            let _ = cmd_tx.send(Cmd::Submit(live::to_send(format!("/research {goal}"))));
                        }
                        Action::Study(line) => {
                            if let Some(src) = panel_source.clone() {
                                let tx = ui_tx.clone();
                                tokio::spawn(async move {
                                    let r = src.study(&line).await;
                                    let _ = tx.send(UiMsg::StudyStarted(r.clone()));
                                    if let Ok(id) = r {
                                        let a = src.study_result(&id).await;
                                        let _ = tx.send(UiMsg::Studied(line, a));
                                    }
                                });
                            }
                        }
                        Action::Interrupt => cancel.lock().unwrap().cancel(),
                        Action::Clear => { let _ = cmd_tx.send(Cmd::Clear); }
                        Action::Quit => break,
                        Action::Claude(msg) => {
                            let _ = cmd_tx.send(Cmd::Claude);
                            if let Some(text) = msg && !app.busy() {
                                app.begin_turn(&text);
                                let _ = cmd_tx.send(Cmd::Submit(text));
                            }
                        }
                        Action::Resume(path) => match hal_core::SessionLog::open(&path) {
                            Ok((log, mut msgs)) => {
                                hal_core::session::repair_dangling(&mut msgs);
                                app.reset_session(path);
                                replay(&mut app, &msgs);
                                let _ = cmd_tx.send(Cmd::Resume(Box::new(log), msgs));
                            }
                            Err(e) => app.say(format!("couldn't open that trek: {e}")),
                        },
                        Action::OpenModels => {
                            if let (Some(src), Some(p)) = (&model_source, app.model_picker.as_mut()) {
                                p.prefs = src.prefs();
                                p.can_add = src.can_add();
                                p.current = Some(models::Pick { provider: String::new(), model: app.s.model.clone() });
                                if let Some(c) = src.prefs().recent.first().filter(|r| r.model == app.s.model) {
                                    p.current = Some(c.clone());
                                }
                            }
                            load_groups();
                        }
                        Action::PickModel(pick) => {
                            if let Some(src) = model_source.clone() {
                                app.say(format!("switching to {} …", pick.model));
                                let tx = ui_tx.clone();
                                tokio::spawn(async move {
                                    let r = src.connect(&pick).await.map(|(p, m)| (pick, p, m));
                                    let _ = tx.send(UiMsg::Picked(r));
                                });
                            }
                        }
                        Action::AddProvider(np) => {
                            if let Some(src) = model_source.clone() {
                                let tx = ui_tx.clone();
                                tokio::spawn(async move { let _ = tx.send(UiMsg::Added(src.add(np).await)); });
                            }
                        }
                        Action::OpenPanel(name, arg) => {
                            if let Some(src) = panel_source.clone() {
                                let tx = ui_tx.clone();
                                tokio::spawn(async move {
                                    let p = src.panel(&name, arg).await;
                                    let _ = tx.send(UiMsg::Panel(name, p));
                                });
                            }
                        }
                        Action::ApplyPanel(name, key, values) => {
                            if let Some(src) = panel_source.clone() {
                                let tx = ui_tx.clone();
                                let arg = app.panel.as_ref().and_then(|v| v.arg.clone());
                                tokio::spawn(async move {
                                    let r = src.apply(&name, &key, values).await;
                                    let _ = tx.send(UiMsg::Applied(name.clone(), r));
                                    // Reload: shows what was saved (or puts a
                                    // refused change back).
                                    let p = src.panel(&name, arg).await;
                                    let _ = tx.send(UiMsg::Panel(name, p));
                                });
                            }
                        }
                        Action::SaveCase => {
                            if let Some(c) = opts.cases.clone() {
                                let tx = ui_tx.clone();
                                tokio::spawn(async move { let _ = tx.send(UiMsg::CaseSaved(c.save().await)); });
                            }
                        }
                        Action::Effort(e) => { let _ = cmd_tx.send(Cmd::SetEffort(e)); }
                        Action::SavePrefs(p) => {
                            if let Some(src) = &model_source { src.save_prefs(&p); }
                        }
                        Action::None => {}
                    }
                }
                Some(m) = ui_rx.recv() => match m {
                    UiMsg::Groups(g) => {
                        if let Some(p) = app.model_picker.as_mut() { p.groups = Some(g); }
                    }
                    UiMsg::Picked(Ok((pick, p, model))) => {
                        let _ = cmd_tx.send(Cmd::SetProvider(p, model.clone()));
                        if let Some(src) = &model_source {
                            let mut prefs = src.prefs();
                            prefs.used(&pick);
                            src.save_prefs(&prefs);
                        }
                        app.s.model = model.clone();
                        app.home.model = model.clone();
                        app.say(format!("now using {model} ({}) from the next message", pick.provider));
                    }
                    UiMsg::Picked(Err(e)) => app.say(format!("couldn't switch models: {e}")),
                    UiMsg::Added(Ok(name)) => {
                        if let Some(p) = app.model_picker.as_mut() {
                            p.form = None;
                            p.groups = None;
                            p.query.clear();
                        }
                        app.say(format!("connected {name}; its models are listed in /model"));
                        load_groups();
                    }
                    UiMsg::Panel(name, p) => {
                        if let Some(v) = app.panel.as_mut().filter(|v| v.name == name) {
                            v.loaded(p);
                        }
                    }
                    UiMsg::StudyStarted(r) => app.study_started(r),
                    UiMsg::Studied(q, a) => app.arrived.push((q, a)),
                    UiMsg::Applied(name, r) => {
                        if let Ok(a) = &r
                            && let Some(e) = a.effort.clone()
                        {
                            let _ = cmd_tx.send(Cmd::SetEffort(e));
                        }
                        refresh_connections();
                        if let Some(v) = app.panel.as_mut().filter(|v| v.name == name) {
                            v.applied(&r);
                        }
                    }
                    UiMsg::Case(o) => app.offer_case(o),
                    UiMsg::CaseSaved(r) => app.case_saved(r),
                    UiMsg::Added(Err(e)) => {
                        if let Some(f) = app.model_picker.as_mut().and_then(|p| p.form.as_mut()) {
                            f.busy = false;
                            f.error = Some(e);
                        }
                    }
                },
                _ = tick.tick() => {
                    app.tick();
                    // Changes made with `hal mcp` or `hal eco` elsewhere.
                    refresh_connections();
                }
                _ = follow.tick() => {
                    if let (Some(v), Some(src)) = (app.panel.as_ref().filter(|v| v.follows()), panel_source.clone()) {
                        let (tx, name, arg) = (ui_tx.clone(), v.name.clone(), v.arg.clone());
                        tokio::spawn(async move {
                            let p = src.panel(&name, arg).await;
                            let _ = tx.send(UiMsg::Panel(name, p));
                        });
                    }
                }
                // ~30 fps redraws while the stage grows or shrinks.
                _ = tokio::time::sleep(Duration::from_millis(33)), if app.animating() => {}
            }
        }
        Ok(())
    }
    .await;

    cancel.lock().unwrap().cancel();
    restore(enhanced);
    drop(cmd_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), agent_task).await;
    let spent = *cost.lock().unwrap();
    if let Some(id) = session_id {
        eprintln!("session {id} saved · ${spent:.4} · resume with: hal --resume");
    }
    result
}

fn restore(enhanced: bool) {
    let mut out = std::io::stdout();
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(
        out,
        DisableFocusChange,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
    let _ = disable_raw_mode();
}
