//! The boot intro and `hal yeti` (screens 01 and 33) on a live terminal.

use crate::draw::{self, ColorMode};
use anyhow::Result;
use crossterm::event::{Event, EventStream, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures::StreamExt;
use hal_ui::screens::{boot, sheet};
use ratatui::Terminal;
use ratatui::backend::Backend;
use ratatui::backend::CrosstermBackend;
use std::time::{Duration, Instant};

/// `HAL_REDUCE_MOTION=1` (or the older HAL_REDUCED_MOTION) holds one frame.
pub fn reduce_motion() -> bool {
    ["HAL_REDUCE_MOTION", "HAL_REDUCED_MOTION"]
        .iter()
        .any(|k| std::env::var(k).is_ok_and(|v| !v.is_empty() && v != "0"))
}

/// Play the boot sequence at 25 fps. Any key skips it. Ends on the final,
/// face-on frame for a moment, as the reference GIF does.
pub async fn play_boot<B: Backend>(
    term: &mut Terminal<B>,
    events: &mut EventStream,
    model: &str,
) -> Result<()>
where
    B::Error: Send + Sync + 'static,
{
    let mode = ColorMode::detect();
    let start = Instant::now();
    let hold_until = boot::BOOT_SECS + 0.35;
    let mut tick = tokio::time::interval(Duration::from_millis(40));
    let reduce = reduce_motion();
    loop {
        let tt = if reduce {
            boot::BOOT_SECS
        } else {
            start.elapsed().as_secs_f64()
        };
        let frame = boot::boot_frame(tt.min(boot::BOOT_SECS), model);
        term.draw(|f| {
            let area = f.area();
            draw::blit(&frame, f.buffer_mut(), area, 0, mode);
        })?;
        if tt >= hold_until || (reduce && start.elapsed().as_secs_f64() > 0.4) {
            return Ok(());
        }
        tokio::select! {
            _ = tick.tick() => {}
            Some(Ok(ev)) = events.next() => {
                if matches!(ev, Event::Key(k) if k.kind == KeyEventKind::Press) {
                    return Ok(());
                }
            }
        }
    }
}

/// `hal yeti`: every pose, animating. ↑↓/PgUp/PgDn scroll, q or esc quits.
/// Animation pauses while the terminal is unfocused and holds one frame with
/// HAL_REDUCE_MOTION.
pub async fn yeti_sheet() -> Result<()> {
    enable_raw_mode()?;
    let mut out = std::io::stdout();
    execute!(
        out,
        EnterAlternateScreen,
        crossterm::event::EnableFocusChange
    )?;
    let restore = || {
        let _ = execute!(
            std::io::stdout(),
            crossterm::event::DisableFocusChange,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
    };
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(
            std::io::stdout(),
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
        prev(info);
    }));
    let result = async {
        let mut term = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
        term.clear()?;
        let mode = ColorMode::detect();
        let mut events = EventStream::new();
        // The reference GIF runs at 260 ms per frame (~4 fps).
        let mut tick = tokio::time::interval(Duration::from_millis(260));
        let reduce = reduce_motion();
        let (mut frame, mut scroll, mut focused) = (0u32, 0i32, true);
        loop {
            let t = sheet::yeti_sheet(frame);
            let mut raws = vec![];
            term.draw(|f| {
                let area = f.area();
                if area.width < 80 {
                    draw::too_narrow(f.buffer_mut(), area, mode);
                    return;
                }
                let max = (t.rows - area.height as i32).max(0);
                scroll = scroll.clamp(0, max);
                raws = draw::blit(&t, f.buffer_mut(), area, scroll, mode);
            })?;
            draw::print_raw(&raws)?;
            tokio::select! {
                _ = tick.tick() => {
                    if focused && !reduce {
                        frame = frame.wrapping_add(1);
                    }
                }
                Some(Ok(ev)) = events.next() => match ev {
                    Event::Key(k) if k.kind == KeyEventKind::Press => match k.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Down | KeyCode::Char('j') => scroll += 1,
                        KeyCode::Up | KeyCode::Char('k') => scroll -= 1,
                        KeyCode::PageDown | KeyCode::Char(' ') => scroll += sheet::CARD_H,
                        KeyCode::PageUp => scroll -= sheet::CARD_H,
                        KeyCode::Home => scroll = 0,
                        KeyCode::End => scroll = i32::MAX / 2,
                        _ => {}
                    },
                    Event::FocusLost => focused = false,
                    Event::FocusGained => focused = true,
                    _ => {}
                },
            }
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    restore();
    result
}

/// `hal demo <id|all>`: plays the scripted events for a mockup through the
/// real event bus and screens, then keeps animating. → / space next,
/// ← previous, r replay, q quits.
pub async fn demo(ids: Vec<&'static str>) -> Result<()> {
    use hal_ui::demo as d;
    use hal_ui::model::Session;
    use hal_ui::screens::core;
    enable_raw_mode()?;
    execute!(
        std::io::stdout(),
        EnterAlternateScreen,
        crossterm::event::EnableFocusChange
    )?;
    let restore = || {
        let _ = execute!(
            std::io::stdout(),
            crossterm::event::DisableFocusChange,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
    };
    let result = async {
        let mut term = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
        term.clear()?;
        let mode = ColorMode::detect();
        let mut events = EventStream::new();
        let mut tick = tokio::time::interval(Duration::from_millis(260));
        let reduce = reduce_motion();
        let (mut idx, mut frame, mut focused) = (0usize, 0u32, true);
        // Scripted playback for the core screens.
        let script = |id: &str| -> Option<Vec<d::Step>> {
            Some(match id {
                "03_working" => d::working(0),
                "04_edit_permission" => d::edit_permission(),
                "05_summit_subagents" => d::summit(0),
                "06_summit_done" => d::done(),
                _ => return None,
            })
        };
        let mut steps: Vec<d::Step> = script(ids[0]).unwrap_or_default();
        let mut session = Session::default();
        let mut next_at = Instant::now();
        let mut boot_start = Instant::now();
        loop {
            let id = ids[idx];
            // Advance the script by wall-clock time: each step waits its
            // delay, then applies.
            while !steps.is_empty() && Instant::now() >= next_at + Duration::from_millis(steps[0].0)
            {
                next_at += Duration::from_millis(steps[0].0);
                let (_, ev) = steps.remove(0);
                session.apply(ev);
            }
            let t = if id == "01_boot" {
                let tt = boot_start
                    .elapsed()
                    .as_secs_f64()
                    .min(hal_ui::screens::boot::BOOT_SECS);
                hal_ui::screens::boot::boot_frame(tt, d::MODEL)
            } else if !steps.is_empty() {
                core::session(&session, d::rows_for(id), frame)
            } else {
                d::render(id, frame).unwrap_or_else(|| hal_ui::Term::new(112, 40))
            };
            let mut raws = vec![];
            term.draw(|f| {
                let area = f.area();
                if area.width < 80 {
                    draw::too_narrow(f.buffer_mut(), area, mode);
                    return;
                }
                raws = draw::blit(&t, f.buffer_mut(), area, 0, mode);
            })?;
            draw::print_raw(&raws)?;
            let mut jump: Option<isize> = None;
            tokio::select! {
                _ = tick.tick() => {
                    if focused && !reduce {
                        frame = frame.wrapping_add(1);
                    }
                }
                Some(Ok(ev)) = events.next() => match ev {
                    Event::Key(k) if k.kind == KeyEventKind::Press => match k.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Right | KeyCode::Char(' ') | KeyCode::Char('n') => jump = Some(1),
                        KeyCode::Left | KeyCode::Char('p') => jump = Some(-1),
                        KeyCode::Char('r') => jump = Some(0),
                        _ => {}
                    },
                    Event::FocusLost => focused = false,
                    Event::FocusGained => focused = true,
                    _ => {}
                },
            }
            if let Some(j) = jump {
                idx = (idx as isize + j).rem_euclid(ids.len() as isize) as usize;
                steps = script(ids[idx]).unwrap_or_default();
                session = Session::default();
                next_at = Instant::now();
                boot_start = Instant::now();
                frame = 0;
            }
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    restore();
    result
}

/// First boot and `hal setup`: the boot logo (when `intro`), then the setup
/// screen. Each choice is applied as the live theme so the whole screen
/// previews it. Returns None if the user cancelled (esc / ctrl+c); the
/// theme in force before is restored in that case.
pub async fn setup(
    current: Option<hal_ui::profile::Profile>,
    intro: bool,
    model: &str,
) -> Result<Option<(hal_ui::profile::Profile, Option<String>)>> {
    use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, KeyCode, KeyModifiers};
    use hal_ui::screens::setup::{Key, Outcome, Setup};
    let before = hal_ui::theme::current();
    enable_raw_mode()?;
    execute!(
        std::io::stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste
    )?;
    let restore = || {
        let _ = execute!(
            std::io::stdout(),
            DisableBracketedPaste,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
    };
    let result = async {
        let mut term = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
        term.clear()?;
        let mut events = EventStream::new();
        if intro {
            play_boot(&mut term, &mut events, model).await?;
        }
        let mode = ColorMode::detect();
        let mut s = Setup::new(current);
        let mut tick = tokio::time::interval(Duration::from_millis(260));
        let reduce = reduce_motion();
        let mut frame = 0u32;
        loop {
            hal_ui::theme::set(s.preview());
            let grid = s.draw(if reduce { 0 } else { frame });
            term.draw(|f| {
                let area = f.area();
                if area.width < 80 {
                    draw::too_narrow(f.buffer_mut(), area, mode);
                } else {
                    draw::blit(&grid, f.buffer_mut(), area, 0, mode);
                }
            })?;
            let key = tokio::select! {
                _ = tick.tick() => { frame = frame.wrapping_add(1); None }
                ev = events.next() => match ev {
                    Some(Ok(Event::Key(k))) if k.kind == KeyEventKind::Press => {
                        if k.modifiers.contains(KeyModifiers::CONTROL)
                            && matches!(k.code, KeyCode::Char('c') | KeyCode::Char('d'))
                        {
                            return Ok(None);
                        }
                        match k.code {
                            KeyCode::Up => Some(Key::Up),
                            KeyCode::Down | KeyCode::Tab => Some(Key::Down),
                            KeyCode::Left => Some(Key::Left),
                            KeyCode::Right => Some(Key::Right),
                            KeyCode::Enter => Some(Key::Enter),
                            KeyCode::Esc => Some(Key::Esc),
                            KeyCode::Backspace => Some(Key::Backspace),
                            KeyCode::Char(c) => Some(Key::Char(c)),
                            _ => None,
                        }
                    }
                    Some(Ok(Event::Paste(p))) => Some(Key::Paste(p)),
                    Some(Ok(_)) => None,
                    _ => return Ok(None),
                },
            };
            if let Some(k) = key {
                match s.key(k) {
                    Outcome::Continue => {}
                    Outcome::Cancel => return Ok(None),
                    Outcome::Done { profile, invite } => return Ok(Some((profile, invite))),
                }
            }
        }
    }
    .await;
    restore();
    match &result {
        Ok(Some((p, _))) => hal_ui::theme::set(p.theme),
        _ => hal_ui::theme::set(before),
    }
    result
}
