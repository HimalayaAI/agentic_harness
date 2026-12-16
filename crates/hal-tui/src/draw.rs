//! Draw a `hal_ui::Term` grid into a ratatui buffer.
//!
//! Every screen is laid out on the 112-column reference grid. Wider terminals
//! centre it; narrower ones below 80 columns get a polite panel instead.
//! Colour: 24-bit when the terminal says so (COLORTERM), otherwise the nearest
//! xterm-256 colour; NO_COLOR drops colour entirely.

use hal_ui::term::{Rgb, Term};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    Ansi256,
    None,
}

impl ColorMode {
    pub fn detect() -> Self {
        if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            return ColorMode::None;
        }
        let ct = std::env::var("COLORTERM").unwrap_or_default();
        if ct.contains("truecolor") || ct.contains("24bit") {
            ColorMode::TrueColor
        } else {
            ColorMode::Ansi256
        }
    }

    pub fn color(self, c: Rgb) -> Option<Color> {
        match self {
            ColorMode::TrueColor => Some(Color::Rgb(c.0, c.1, c.2)),
            ColorMode::Ansi256 => Some(Color::Indexed(xterm256(c))),
            ColorMode::None => None,
        }
    }
}

/// Nearest xterm-256 colour: the 6×6×6 cube or the grey ramp, whichever is
/// closer in RGB distance.
pub fn xterm256(Rgb(r, g, b): Rgb) -> u8 {
    const STEPS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let q = |v: u8| -> usize {
        let v = v as i32;
        (0..6).min_by_key(|&i| (STEPS[i] - v).abs()).unwrap()
    };
    let (qr, qg, qb) = (q(r), q(g), q(b));
    let cube = (STEPS[qr], STEPS[qg], STEPS[qb]);
    let cube_idx = 16 + 36 * qr + 6 * qg + qb;
    let avg = (r as i32 + g as i32 + b as i32) / 3;
    let gi = ((avg - 8).max(0) / 10).min(23);
    let grey = 8 + gi * 10;
    let d = |(a, b2, c): (i32, i32, i32)| {
        let (dr, dg, db) = (a - r as i32, b2 - g as i32, c - b as i32);
        dr * dr + dg * dg + db * db
    };
    if d((grey, grey, grey)) < d(cube) {
        (232 + gi) as u8
    } else {
        cube_idx as u8
    }
}

/// Where a `Term` lands inside `area`: centred horizontally, top-aligned.
pub fn placement(t: &Term, area: Rect) -> (u16, u16) {
    let x = area.x + area.width.saturating_sub(t.cols as u16) / 2;
    (x, area.y)
}

/// Complex-script text to print straight to the terminal after a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Raw {
    pub x: u16,
    pub y: u16,
    pub text: String,
    pub fg: Option<Color>,
    pub bg: Option<Color>,
}

/// Print the frame's complex-script runs over their reserved cells. The
/// terminal shapes Devanagari itself (conjuncts, vowel signs), which a
/// cell-by-cell buffer can't express without leaving holes.
pub fn print_raw(raws: &[Raw]) -> std::io::Result<()> {
    use crossterm::style::{
        Attribute, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
    };
    use crossterm::{cursor::MoveTo, queue};
    use std::io::Write;
    if raws.is_empty() {
        return Ok(());
    }
    let ct = |c: Color| match c {
        Color::Rgb(r, g, b) => crossterm::style::Color::Rgb { r, g, b },
        Color::Indexed(i) => crossterm::style::Color::AnsiValue(i),
        _ => crossterm::style::Color::Reset,
    };
    let mut out = std::io::stdout();
    for r in raws {
        queue!(out, MoveTo(r.x, r.y), SetAttribute(Attribute::Reset))?;
        if let Some(c) = r.fg {
            queue!(out, SetForegroundColor(ct(c)))?;
        }
        if let Some(c) = r.bg {
            queue!(out, SetBackgroundColor(ct(c)))?;
        }
        queue!(out, Print(&r.text), ResetColor)?;
    }
    out.flush()
}

/// Copy rows `[skip, skip + area.height)` of `t` into `buf`, centred in
/// `area`. Cells outside the grid get the grid's background. Returns the
/// complex-script runs for [`print_raw`] once the frame is flushed.
pub fn blit(t: &Term, buf: &mut Buffer, area: Rect, skip: i32, mode: ColorMode) -> Vec<Raw> {
    // The runtime theme (light/dark, accent) maps colours here, in one
    // place; the identity for the default theme (hal_ui::theme).
    let mut th = hal_ui::theme::Mapper::new(hal_ui::theme::current());
    let bg_all = mode.color(th.color(t.bg));
    // Paint the whole area in the base background first.
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            if let Some(c) = buf.cell_mut((x, y)) {
                c.set_char(' ');
                c.set_style(Style::default().bg(bg_all.unwrap_or(Color::Reset)));
            }
        }
    }
    let (ox, oy) = placement(t, area);
    for row in 0..area.height as i32 {
        let ty = row + skip;
        if ty < 0 || ty >= t.rows {
            continue;
        }
        for tx in 0..t.cols {
            let x = ox as i32 + tx;
            if x >= (area.x + area.width) as i32 {
                break;
            }
            let cell = t.cell(tx, ty);
            let mut st = Style::default();
            let (fg, bg) = th.ink(cell.ink, cell.fg, cell.bg, t.bg);
            if let Some(fg) = mode.color(fg) {
                st = st.fg(fg);
            }
            match cell.bg.and_then(|_| mode.color(bg)).or(bg_all) {
                Some(bg) => st = st.bg(bg),
                None => st = st.bg(Color::Reset),
            }
            if cell.bold {
                st = st.add_modifier(Modifier::BOLD);
            }
            if cell.strike {
                st = st.add_modifier(Modifier::CROSSED_OUT);
            }
            if let Some(c) = buf.cell_mut((x as u16, oy + row as u16)) {
                c.set_char(cell.ch);
                c.set_style(st);
            }
        }
    }
    // Complex-script text (Devanagari) is handed to the terminal as a whole
    // string, never laid out cell by cell. Its cells are reserved as hidden
    // blanks: they differ from plain blanks, so when the text goes away the
    // buffer diff repaints them and no stale glyphs are left behind.
    let mut raws = vec![];
    for o in &t.overlays {
        let ty = o.row as i32 - skip;
        if ty < 0 || ty >= area.height as i32 {
            continue;
        }
        let (x, y) = (ox + o.col, oy + ty as u16);
        let w = unicode_width::UnicodeWidthStr::width(o.text.as_str()) as u16 + 1;
        let st = Style::default()
            .bg(bg_all.unwrap_or(Color::Reset))
            .add_modifier(Modifier::HIDDEN);
        for xx in x..(x + w).min(area.x + area.width) {
            if let Some(c) = buf.cell_mut((xx, y)) {
                c.set_char(' ');
                c.set_style(st);
            }
        }
        raws.push(Raw {
            x,
            y,
            text: o.text.clone(),
            fg: mode.color(th.ink(hal_ui::Ink::Themed, o.fg, None, t.bg).0),
            bg: bg_all,
        });
    }
    raws
}

/// The panel shown below 80 columns.
pub fn too_narrow(buf: &mut Buffer, area: Rect, mode: ColorMode) {
    let th = hal_ui::theme::current();
    let bg = mode
        .color(th.color(hal_ui::term::NAVY))
        .unwrap_or(Color::Reset);
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            if let Some(c) = buf.cell_mut((x, y)) {
                c.set_char(' ');
                c.set_style(Style::default().bg(bg));
            }
        }
    }
    let lines = [
        "◆ HAL needs a wider window".to_string(),
        format!("{} columns now · 80 at least · 112 is best", area.width),
    ];
    for (i, l) in lines.iter().enumerate() {
        let w = l.chars().count() as u16;
        let x = area.x + area.width.saturating_sub(w) / 2;
        let y = area.y + area.height / 2 + i as u16;
        let fg = if i == 0 {
            hal_ui::term::TURQ
        } else {
            hal_ui::term::DIM
        };
        let mut st = Style::default().bg(bg);
        if let Some(c) = mode.color(th.cell(fg, hal_ui::term::NAVY).0) {
            st = st.fg(c);
        }
        if y < area.y + area.height {
            buf.set_string(x, y, l, st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_256() {
        assert_eq!(xterm256(Rgb(0, 0, 0)), 16);
        assert_eq!(xterm256(Rgb(255, 255, 255)), 231);
        assert_eq!(xterm256(Rgb(255, 0, 0)), 196);
        // By RGB distance brand navy is closest to the dark grey 234
        // (#1C1C1C), not to the cube's blue #00005F.
        assert_eq!(xterm256(hal_ui::term::NAVY), 234);
    }

    #[test]
    fn blit_centres_and_keeps_colours() {
        let mut t = Term::new(10, 2);
        t.put(0, 0, "◆ HAL", hal_ui::term::TURQ, None, true);
        let area = Rect::new(0, 0, 20, 2);
        let mut buf = Buffer::empty(area);
        blit(&t, &mut buf, area, 0, ColorMode::TrueColor);
        let c = &buf[(5, 0)];
        assert_eq!(c.symbol(), "◆");
        assert_eq!(c.fg, Color::Rgb(0x40, 0xCF, 0xDE));
        assert!(c.modifier.contains(Modifier::BOLD));
        let mut buf = Buffer::empty(area);
        blit(&t, &mut buf, area, 0, ColorMode::None);
        assert_eq!(buf[(5, 0)].fg, Color::Reset);
    }
}
