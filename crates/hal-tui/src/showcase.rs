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
            term.draw(|f| {
                let area = f.area();
                if area.width < 80 {
                    draw::too_narrow(f.buffer_mut(), area, mode);
                    return;
                }
                let max = (t.rows - area.height as i32).max(0);
                scroll = scroll.clamp(0, max);
                draw::blit(&t, f.buffer_mut(), area, scroll, mode);
            })?;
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
