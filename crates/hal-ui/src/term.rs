//! The character grid every screen draws into: a port of the reference
//! `engine.Term` (UI/hal-cli-ui/reference/engine.py). Coordinates, string
//! lengths (code points) and colour maths match it exactly, so screens ported
//! line by line land on the same cells.

/// A 24-bit colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// `#RRGGBB` → Rgb, usable in consts.
pub const fn hx(s: &str) -> Rgb {
    const fn nib(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => panic!("bad hex digit"),
        }
    }
    let b = s.as_bytes();
    let o = if b[0] == b'#' { 1 } else { 0 };
    Rgb(
        nib(b[o]) * 16 + nib(b[o + 1]),
        nib(b[o + 2]) * 16 + nib(b[o + 3]),
        nib(b[o + 4]) * 16 + nib(b[o + 5]),
    )
}

/// Linear blend, truncating like the reference's `int()`.
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t) as u8;
    Rgb(ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

impl Rgb {
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }
}

// ---- HAL brand palette (Brand Guidelines p.08–09), spec/palette.json ----
pub const TURQ: Rgb = hx("#40CFDE");
pub const BLUE: Rgb = hx("#106EFD");
pub const NAVY: Rgb = hx("#0B1D3A");
pub const WHITE: Rgb = hx("#FFFFFF");
pub const BLACK: Rgb = hx("#000000");
pub const INDIGO: Rgb = hx("#010546");
pub const VIOLET: Rgb = hx("#640DB9");
pub const CYAN: Rgb = hx("#46B8CA");
pub const LEAF: Rgb = hx("#5E985D");
pub const MOSS: Rgb = hx("#2F5F1D");
pub const TEAL: Rgb = hx("#8BC2C8");
// derived UI tones
pub const BG: Rgb = NAVY;
pub const PANEL: Rgb = hx("#10284D");
pub const BORDER: Rgb = hx("#28467A");
pub const FAINT: Rgb = hx("#22406C");
pub const DIM: Rgb = hx("#7088AE");
pub const FG: Rgb = hx("#DCE6F2");
/// Brand blue lifted for legibility on navy.
pub const BLUE_L: Rgb = hx("#5C9DFF");
pub const VIOLET_L: Rgb = hx("#B08AF0");
pub const LEAF_L: Rgb = hx("#93CB90");
pub const FUR: Rgb = hx("#E9EFF6");
pub const FUR_G: Rgb = hx("#AEBBCC");
/// Diff backgrounds: navy tinted with leaf green / electric violet.
pub fn add_bg() -> Rgb {
    mix(NAVY, LEAF, 0.30)
}
pub fn del_bg() -> Rgb {
    mix(NAVY, VIOLET, 0.40)
}
/// Status bar background.
pub const SBG: Rgb = hx("#081631");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Rgb,
    pub bg: Option<Rgb>,
    pub bold: bool,
    /// Struck through (done tasks).
    pub strike: bool,
    /// How the runtime theme treats this cell (see `Ink`).
    pub ink: Ink,
}

/// How the runtime theme (`crate::theme`) maps a cell's colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Ink {
    /// Text and UI: follows dark/light and the accent.
    #[default]
    Themed,
    /// Pixel art (the yeti): takes the accent but keeps its own shading, so
    /// a white yeti stays white on a light background.
    Art,
    /// Shown exactly (the accent swatches at first boot).
    Exact,
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            ch: ' ',
            fg: FG,
            bg: None,
            bold: false,
            strike: false,
            ink: Ink::Themed,
        }
    }
}

/// Text the terminal must shape itself (Devanagari): placed at a cell,
/// never laid out cell by cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub col: u16,
    pub row: u16,
    pub text: String,
    pub fg: Rgb,
}

/// One styled run for `segs`: (text, fg, bold, bg).
pub type Seg<'a> = (&'a str, Rgb, bool, Option<Rgb>);

#[derive(Debug, Clone)]
pub struct Term {
    pub cols: i32,
    pub rows: i32,
    pub bg: Rgb,
    pub cells: Vec<Cell>,
    pub overlays: Vec<Overlay>,
}

impl Term {
    pub fn new(cols: i32, rows: i32) -> Self {
        Self::with_bg(cols, rows, BG)
    }

    pub fn with_bg(cols: i32, rows: i32, bg: Rgb) -> Self {
        Term {
            cols,
            rows,
            bg,
            cells: vec![Cell::default(); (cols * rows).max(0) as usize],
            overlays: vec![],
        }
    }

    pub fn cell(&self, x: i32, y: i32) -> &Cell {
        &self.cells[(y * self.cols + x) as usize]
    }

    fn cell_mut(&mut self, x: i32, y: i32) -> Option<&mut Cell> {
        if x >= 0 && x < self.cols && y >= 0 && y < self.rows {
            Some(&mut self.cells[(y * self.cols + x) as usize])
        } else {
            None
        }
    }

    /// Write `s` from (x, y); returns the column after it. Characters outside
    /// the grid are dropped, as in the reference.
    pub fn put(&mut self, x: i32, y: i32, s: &str, fg: Rgb, bg: Option<Rgb>, bold: bool) -> i32 {
        let mut n = 0;
        for (i, ch) in s.chars().enumerate() {
            if let Some(c) = self.cell_mut(x + i as i32, y) {
                c.ch = ch;
                c.fg = fg;
                c.bold = bold;
                c.strike = false;
                c.ink = Ink::Themed;
                if bg.is_some() {
                    c.bg = bg;
                }
            }
            n = i as i32 + 1;
        }
        x + n
    }

    /// Like `put`, but the colour is shown exactly, whatever the theme.
    pub fn put_raw(&mut self, x: i32, y: i32, s: &str, fg: Rgb) -> i32 {
        let end = self.put(x, y, s, fg, None, false);
        self.set_ink(x, y, end - x, Ink::Exact);
        end
    }

    /// Mark `w` cells from (x, y) with how the theme treats them.
    pub fn set_ink(&mut self, x: i32, y: i32, w: i32, ink: Ink) {
        for xx in x..x + w {
            if let Some(c) = self.cell_mut(xx, y) {
                c.ink = ink;
            }
        }
    }

    /// Strike through `w` cells from (x, y).
    pub fn strike(&mut self, x: i32, y: i32, w: i32) {
        for xx in x..x + w {
            if let Some(c) = self.cell_mut(xx, y) {
                c.strike = true;
            }
        }
    }

    /// `put` with defaults: no bg, not bold.
    pub fn text(&mut self, x: i32, y: i32, s: &str, fg: Rgb) -> i32 {
        self.put(x, y, s, fg, None, false)
    }

    pub fn segs(&mut self, mut x: i32, y: i32, parts: &[Seg]) -> i32 {
        for &(t, fg, b, bg) in parts {
            x = self.put(x, y, t, fg, bg, b);
        }
        x
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, bg: Rgb) {
        for yy in y..y + h {
            for xx in x..x + w {
                if let Some(c) = self.cell_mut(xx, yy) {
                    c.bg = Some(bg);
                }
            }
        }
    }

    /// Right-aligned so the text ends at column `xr` (exclusive).
    pub fn rput(&mut self, xr: i32, y: i32, s: &str, fg: Rgb, bg: Option<Rgb>, bold: bool) {
        let n = s.chars().count() as i32;
        self.put(xr - n, y, s, fg, bg, bold);
    }

    /// Rounded box. `title` sits at x+2, `rtitle` is right-aligned.
    #[allow(clippy::too_many_arguments)]
    pub fn boxed(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        fg: Rgb,
        title: Option<&str>,
        tfg: Rgb,
        rtitle: Option<&str>,
        rfg: Rgb,
        bg: Option<Rgb>,
    ) {
        if let Some(b) = bg {
            // A box with a ground of its own hides what is under it.
            self.cover(x, y, w, h);
            let blank = " ".repeat(w.max(0) as usize);
            for yy in y..y + h {
                self.put(x, yy, &blank, fg, None, false);
            }
            self.fill(x, y, w, h, b);
        }
        let bar = "─".repeat((w - 2).max(0) as usize);
        self.put(x, y, &format!("╭{bar}╮"), fg, None, false);
        for yy in y + 1..y + h - 1 {
            self.put(x, yy, "│", fg, None, false);
            self.put(x + w - 1, yy, "│", fg, None, false);
        }
        self.put(x, y + h - 1, &format!("╰{bar}╯"), fg, None, false);
        if let Some(t) = title.filter(|t| !t.is_empty()) {
            self.put(x + 2, y, &format!(" {t} "), tfg, None, true);
        }
        if let Some(r) = rtitle.filter(|r| !r.is_empty()) {
            let n = r.chars().count() as i32;
            self.put(x + w - 3 - n, y, &format!(" {r} "), rfg, None, false);
        }
    }

    /// The common box: border colour, optional titles in the default colours.
    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        fg: Rgb,
        title: Option<&str>,
        rtitle: Option<&str>,
    ) {
        self.boxed(x, y, w, h, fg, title, TURQ, rtitle, DIM, None);
    }

    pub fn hline(&mut self, x: i32, y: i32, w: i32, fg: Rgb, ch: char) {
        let s: String = std::iter::repeat_n(ch, w.max(0) as usize).collect();
        self.put(x, y, &s, fg, None, false);
    }

    pub fn overlay(&mut self, col: i32, row: i32, text: &str, fg: Rgb) {
        self.overlays.push(Overlay {
            col: col as u16,
            row: row as u16,
            text: text.into(),
            fg,
        });
    }

    /// Drop complex-script overlays that overlap a rectangle (a popup
    /// drawn over them would otherwise show them through).
    pub fn cover(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.overlays.retain(|o| {
            let (c, r) = (o.col as i32, o.row as i32);
            let end = c + unicode_width::UnicodeWidthStr::width(o.text.as_str()) as i32;
            !(r >= y && r < y + h && end > x && c < x + w)
        });
    }

    /// Plain text of one row (for tests and debugging).
    pub fn row_text(&self, y: i32) -> String {
        (0..self.cols).map(|x| self.cell(x, y).ch).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_truncates_like_python() {
        // python: tuple(int(a + (b - a) * .16)) for NAVY → TURQ
        assert_eq!(mix(NAVY, TURQ, 0.16), Rgb(19, 57, 84));
        assert_eq!(add_bg(), hx("#234144"));
        assert_eq!(del_bg(), hx("#2E166C"));
    }

    #[test]
    fn a_box_with_a_ground_hides_what_is_under_it() {
        let mut t = Term::new(20, 4);
        t.put(0, 1, "abcdefghijklmnopqrst", FG, None, false);
        t.boxed(2, 0, 10, 3, TURQ, None, TURQ, None, DIM, Some(BG));
        assert_eq!(t.row_text(1), "ab│        │mnopqrst");
    }

    #[test]
    fn put_box_and_rput() {
        let mut t = Term::new(20, 4);
        assert_eq!(t.put(1, 0, "◆ HAL", TURQ, None, true), 6);
        t.rput(19, 1, "end", DIM, None, false);
        assert_eq!(
            t.row_text(1)
                .trim_end()
                .chars()
                .rev()
                .take(3)
                .collect::<String>(),
            "dne"
        );
        t.frame(0, 2, 10, 2, BORDER, Some("x"), None);
        assert_eq!(
            t.row_text(2).chars().take(10).collect::<String>(),
            "╭─ x ────╮"
        );
        // writes past the edge are dropped, not wrapped
        t.put(18, 0, "abcd", FG, None, false);
        assert_eq!(t.cell(19, 0).ch, 'b');
    }
}
