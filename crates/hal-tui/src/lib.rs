//! HAL terminal UI. The agent runs on its own task; the UI talks to it over
//! channels, so typing, scrolling and mode switches never wait on the model.

mod app;
pub mod draw;
mod input;
mod palette;
pub mod showcase;
mod ui;
mod wrap;
pub mod yeti;

use anyhow::Result;
use app::{Action, App};
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, Event, EventStream, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures::StreamExt;
use hal_core::{Agent, AgentEvent};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

enum Cmd {
    Submit(String),
    Clear,
}

pub use app::Budget;

/// Fetches the gateway budget; called at startup and after every turn.
pub type BudgetSource = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Budget>> + Send>>
        + Send
        + Sync,
>;

#[derive(Default, Clone)]
pub struct TuiOpts {
    pub budget: Option<BudgetSource>,
    /// Play the boot intro first (interactive terminals, not --no-intro).
    pub intro: bool,
}

pub async fn run(agent: Agent, opts: TuiOpts) -> Result<()> {
    let mode = agent.mode.clone();
    let model = agent.cfg.model.clone();
    let boot_model = model.clone();
    let backend = agent.provider.label();
    let sandbox = agent.ctx.sandbox.active();
    let workspace = agent.ctx.workspace.display().to_string();
    let session_id = agent.session_id().map(str::to_owned);
    let resumed = agent.messages.len();
    let window = agent
        .provider
        .context_window()
        .or(agent.cfg.compact_trigger_tokens)
        .unwrap_or(200_000);
    let mut app = App::new(
        mode,
        model,
        backend,
        sandbox,
        &workspace,
        session_id.clone(),
    );
    app.context_window = window;
    if resumed > 0 {
        app.entries.push(app::Entry::Info(format!(
            "resumed session with {resumed} messages"
        )));
    }
    if !sandbox {
        app.entries.push(app::Entry::Notice(
            hal_core::NoticeLevel::Warn,
            "sandbox is off: shell commands will ask before running".into(),
        ));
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
    let cancel: Arc<Mutex<CancellationToken>> = Arc::new(Mutex::new(CancellationToken::new()));
    let cancel2 = cancel.clone();
    let cost = Arc::new(Mutex::new(0.0f64));
    let cost2 = cost.clone();

    let agent_task = tokio::spawn(async move {
        let mut agent = agent;
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                Cmd::Submit(text) => {
                    let token = CancellationToken::new();
                    *cancel2.lock().unwrap() = token.clone();
                    agent.run_turn(&text, &ev_tx, &token).await;
                    *cost2.lock().unwrap() = agent.session_cost;
                }
                Cmd::Clear => {
                    agent.messages.clear();
                    agent.ctx.todos.lock().unwrap().clear();
                }
            }
        }
    });

    // Terminal setup with guaranteed restore, including on panic.
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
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
        showcase::play_boot(&mut term, &mut events, &boot_model).await?;
        term.clear()?;
    }
    let mut tick = tokio::time::interval(Duration::from_millis(100)); // ≤10 fps
    let result: Result<()> = async {
        loop {
            term.draw(|f| ui::draw(f, &app))?;
            tokio::select! {
                Some(b) = budget_rx.recv() => app.set_budget(b),
                Some(ev) = ev_rx.recv() => {
                    let ended = matches!(ev, AgentEvent::TurnEnded { .. });
                    let mut next = app.on_agent_event(ev);
                    // Drain bursts of stream deltas before redrawing.
                    let mut ended = ended;
                    while let Ok(ev) = ev_rx.try_recv() {
                        ended |= matches!(ev, AgentEvent::TurnEnded { .. });
                        if let Some(n) = app.on_agent_event(ev) { next = Some(n); }
                    }
                    if ended {
                        refresh_budget();
                    }
                    if let Some(text) = next {
                        app.begin_turn(&text);
                        let _ = cmd_tx.send(Cmd::Submit(text));
                    }
                }
                Some(Ok(ev)) = events.next() => {
                    let action = match ev {
                        Event::Key(k) => app.on_key(k),
                        Event::Paste(s) => { app.input.insert_str(&s.replace("\r\n", "\n").replace('\r', "\n")); Action::None }
                        _ => Action::None,
                    };
                    match action {
                        Action::Submit(text) => {
                            app.begin_turn(&text);
                            let _ = cmd_tx.send(Cmd::Submit(text));
                        }
                        Action::Interrupt => cancel.lock().unwrap().cancel(),
                        Action::Clear => { let _ = cmd_tx.send(Cmd::Clear); }
                        Action::Quit => break,
                        Action::None => {}
                    }
                }
                _ = tick.tick() => { app.tick = app.tick.wrapping_add(1); }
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
        DisableBracketedPaste,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
    let _ = disable_raw_mode();
}
