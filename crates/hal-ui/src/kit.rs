//! Reusable widgets (reference/kit.py, plus the variants screens.py defines
//! for the core session screens). Every widget draws at the exact columns of
//! the reference. Widths come from the grid (`t.cols`), which is `COLS` for
//! every reference screen, so narrower live terminals reflow instead of clip.

use crate::sprites::{self, Pose};
use crate::term::*;

pub const COLS: i32 = 112;

pub const OK: Rgb = LEAF_L;
pub const WARN: Rgb = hx("#F2C46D");
pub const BAD: Rgb = hx("#F28B9B");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Admin,
    Engineer,
    Researcher,
    Intern,
    Guest,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::Admin => "Admin",
            Role::Engineer => "Engineer",
            Role::Researcher => "Researcher",
            Role::Intern => "Intern",
            Role::Guest => "Guest",
        }
    }
    pub fn color(self) -> Rgb {
        match self {
            Role::Admin => VIOLET_L,
            Role::Engineer => BLUE_L,
            Role::Researcher => TURQ,
            Role::Intern => LEAF_L,
            Role::Guest => hx("#C9D6E3"),
        }
    }
    pub fn parse(s: &str) -> Option<Role> {
        [
            Role::Admin,
            Role::Engineer,
            Role::Researcher,
            Role::Intern,
            Role::Guest,
        ]
        .into_iter()
        .find(|r| r.label().eq_ignore_ascii_case(s))
    }
}

/// The 10 teams and their fixed badge colours (spec/palette.json).
pub fn team_color(name: &str) -> Rgb {
    match name {
        "Vision" => hx("#7FB2FF"),
        "Voice" => hx("#B08AF0"),
        "Pretraining" => hx("#46B8CA"),
        "Embedding" => hx("#8BC2C8"),
        "Tokenizer" => hx("#40CFDE"),
        "Benchmark" => hx("#93CB90"),
        "Safety & Align" => hx("#F28B9B"),
        "Project Dev" => hx("#F2C46D"),
        "Agentic" => hx("#5C9DFF"),
        "Fullstack" => hx("#C9D6E3"),
        _ => DIM,
    }
}

/// ` text ` in bold, navy on a colour. Returns the next column.
pub fn badge(t: &mut Term, x: i32, y: i32, text: &str, fg: Rgb, bg: Rgb) -> i32 {
    t.put(x, y, &format!(" {text} "), fg, Some(bg), true)
}

pub fn role(t: &mut Term, x: i32, y: i32, r: Role) -> i32 {
    badge(t, x, y, r.label(), NAVY, r.color())
}

/// Line meter: `━` filled on `─` empty.
pub fn meter(t: &mut Term, x: i32, y: i32, w: i32, p: f64, col: Rgb, back: Rgb) -> i32 {
    let n = ((w as f64 * p).round_ties_even() as i32).clamp(0, w);
    t.put(x, y, &"━".repeat(n as usize), col, None, false);
    t.put(x + n, y, &"─".repeat((w - n) as usize), back, None, false);
    x + w
}

/// Block meter: `▰` done, `▱` to go.
pub fn blocks(t: &mut Term, x: i32, y: i32, n: i32, k: i32, col: Rgb) {
    t.put(x, y, &"▰".repeat(k.max(0) as usize), col, None, false);
    t.put(
        x + k,
        y,
        &"▱".repeat((n - k).max(0) as usize),
        FAINT,
        None,
        false,
    );
}

/// Key-value row: dim key, value at `kw`, faint note after.
#[allow(clippy::too_many_arguments)]
pub fn kv(t: &mut Term, x: i32, y: i32, k: &str, v: &str, kw: i32, vfg: Rgb, note: Option<&str>) {
    t.put(x, y, k, DIM, None, false);
    let e = t.put(x + kw, y, v, vfg, None, false);
    if let Some(n) = note {
        t.put(e + 2, y, n, FAINT, None, false);
    }
}

/// kit.header: `◆ HAL  v0.1.0   <model>   <cwd>` and, on the right, the user
/// and their role badge.
pub fn header(t: &mut Term, model: &str, who: &str, r: Role) {
    let cwd = "   ~/code/nepali-tokenizer   ";
    t.segs(
        1,
        0,
        &[
            ("◆ HAL", TURQ, true, None),
            ("  v0.1.0   ", DIM, false, None),
            (model, BLUE_L, false, None),
            (cwd, DIM, false, None),
        ],
    );
    let wn = who.chars().count() as i32;
    let rn = r.label().chars().count() as i32;
    let x = t.put(
        t.cols - 3 - wn - rn - 3,
        0,
        &format!("{who} "),
        FG,
        None,
        false,
    );
    role(t, x, 0, r);
}

/// kit.header with the reference defaults (claude-sonnet-5-5, anisha, Researcher).
pub fn header_default(t: &mut Term) {
    header(t, "claude-sonnet-5-5", "anisha", Role::Researcher);
}

/// screens.header: no user on the right.
pub fn header_plain(t: &mut Term, model: &str, cwd: &str) {
    let cwd = format!("   {cwd}");
    t.segs(
        1,
        0,
        &[
            ("◆ HAL", TURQ, true, None),
            ("  v0.1.0   ", DIM, false, None),
            (model, BLUE_L, false, None),
            (&cwd, DIM, false, None),
        ],
    );
}

/// The user's message on a full-width panel bar.
pub fn user(t: &mut Term, y: i32, text: &str) {
    t.fill(0, y, t.cols, 1, PANEL);
    t.segs(
        1,
        y,
        &[(" ❯ ", TURQ, true, None), (text, WHITE, false, None)],
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolState {
    Ok,
    Run,
    Fail,
    Wait,
    Cache,
}

/// kit.tool: state mark, icon, bold name in 7 columns, args, right-aligned result.
#[allow(clippy::too_many_arguments)]
pub fn tool(
    t: &mut Term,
    y: i32,
    ic: &str,
    fn_: &str,
    arg: &str,
    res: &str,
    state: ToolState,
    x: i32,
) {
    let (m, mc) = match state {
        ToolState::Ok => ("✓ ", OK),
        ToolState::Run => ("◐ ", TURQ),
        ToolState::Fail => ("✗ ", BAD),
        ToolState::Wait => ("○ ", FAINT),
        ToolState::Cache => ("◆ ", VIOLET_L),
    };
    let ic = format!("{ic} ");
    let name = format!("{fn_:<7}");
    let arg = format!(" {arg}");
    t.segs(
        x,
        y,
        &[
            (m, mc, false, None),
            (&ic, TURQ, false, None),
            (&name, WHITE, true, None),
            (&arg, FG, false, None),
        ],
    );
    if !res.is_empty() {
        t.rput(
            t.cols - 3,
            y,
            res,
            if state == ToolState::Fail { BAD } else { DIM },
            None,
            false,
        );
    }
}

/// kit.prompt: 3-row box; the placeholder shows a block cursor on its first letter.
pub fn prompt(t: &mut Term, y: i32, text: &str, ph: bool) {
    t.frame(1, y, t.cols - 2, 3, BORDER, None, None);
    t.put(3, y + 1, "❯", TURQ, None, true);
    let first: String = text.chars().take(1).collect();
    let rest: String = text.chars().skip(1).collect();
    if ph {
        t.put(5, y + 1, &first, NAVY, Some(TURQ), false);
        t.put(6, y + 1, &rest, DIM, None, false);
    } else {
        t.put(5, y + 1, text, FG, None, false);
        t.put(
            5 + text.chars().count() as i32,
            y + 1,
            " ",
            NAVY,
            Some(TURQ),
            false,
        );
    }
}

/// screens.prompt_box (core screens): placeholder dim with a block cursor on
/// its first letter, or typed text with a turquoise block after it.
pub fn prompt_box(t: &mut Term, y: i32, text: &str, placeholder: bool, cursor: bool) {
    t.frame(1, y, t.cols - 2, 3, BORDER, None, None);
    t.put(3, y + 1, "❯", TURQ, None, true);
    t.put(
        5,
        y + 1,
        text,
        if placeholder { DIM } else { FG },
        None,
        false,
    );
    if cursor {
        let x = 5 + if placeholder {
            0
        } else {
            text.chars().count() as i32
        };
        if placeholder {
            let first: String = text.chars().take(1).collect();
            t.put(x, y + 1, &first, NAVY, Some(TURQ), false);
        } else {
            t.put(x, y + 1, "█", TURQ, None, false);
        }
    }
}

/// Prompt box with typed text and the cursor at char index `cur` (None =
/// at the end). The cursor cell shows the character under it inverted; at
/// the end it is a block, exactly as `prompt_box`. Text wider than the box
/// scrolls so the cursor stays in view.
pub fn prompt_input(t: &mut Term, y: i32, text: &str, cur: Option<usize>) {
    t.frame(1, y, t.cols - 2, 3, BORDER, None, None);
    t.put(3, y + 1, "❯", TURQ, None, true);
    let chars: Vec<char> = text.chars().collect();
    let cur = cur.unwrap_or(chars.len()).min(chars.len());
    let w = (t.cols - 8).max(1) as usize; // x = 5 .. cols - 3
    let start = (cur + 1).saturating_sub(w);
    let shown: String = chars[start..].iter().take(w).collect();
    t.put(5, y + 1, &shown, FG, None, false);
    if start > 0 {
        t.put(5, y + 1, "…", DIM, None, false);
    }
    let x = 5 + (cur - start) as i32;
    match chars.get(cur) {
        Some(c) => t.put(x, y + 1, &c.to_string(), NAVY, Some(TURQ), false),
        None => t.put(x, y + 1, "█", TURQ, None, false),
    };
}

/// Status bar: left segments on the bar colour, dim right text.
pub fn status(t: &mut Term, y: i32, left: &[(&str, Rgb, bool)], right: &str) {
    t.put(0, y, &" ".repeat(t.cols as usize), FG, Some(SBG), false);
    let segs: Vec<Seg> = left.iter().map(|&(s, c, b)| (s, c, b, Some(SBG))).collect();
    t.segs(1, y, &segs);
    if !right.is_empty() {
        t.rput(t.cols - 1, y, right, DIM, Some(SBG), false);
    }
}

/// Numbered options; the selected one is tinted, marked `❯` and bold.
pub fn opts(t: &mut Term, x: i32, y: i32, items: &[&str], sel: usize, w: i32) {
    for (i, o) in items.iter().enumerate() {
        let yy = y + i as i32;
        if i == sel {
            t.fill(x, yy, w, 1, mix(NAVY, TURQ, 0.16));
            let n = format!("❯ {}. ", i + 1);
            t.segs(x, yy, &[(&n, TURQ, true, None), (o, WHITE, true, None)]);
        } else {
            let n = format!("  {}. ", i + 1);
            t.segs(x, yy, &[(&n, DIM, false, None), (o, FG, false, None)]);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Bad,
    Info,
    Hal,
}

impl Tone {
    pub fn color(self) -> Rgb {
        match self {
            Tone::Ok => OK,
            Tone::Warn => WARN,
            Tone::Bad => BAD,
            Tone::Info => TURQ,
            Tone::Hal => VIOLET_L,
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Tone::Ok => "✓",
            Tone::Warn => "▲",
            Tone::Bad => "✗",
            Tone::Info | Tone::Hal => "◆",
        }
    }
}

/// One or two rows on a 12% tint of the tone, with a `▌` edge bar.
pub fn toast(t: &mut Term, x: i32, y: i32, w: i32, kind: Tone, title: &str, body: &str) {
    let col = kind.color();
    t.fill(
        x,
        y,
        w,
        if body.is_empty() { 1 } else { 2 },
        mix(NAVY, col, 0.12),
    );
    t.put(x, y, "▌", col, None, false);
    let ic = format!("{} ", kind.icon());
    t.segs(
        x + 2,
        y,
        &[(&ic, col, true, None), (title, WHITE, true, None)],
    );
    if !body.is_empty() {
        t.put(x + 4, y + 1, body, FG, None, false);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

/// A table cell: text, colour, bold, and whether it renders as a badge.
#[derive(Debug, Clone)]
pub struct TCell {
    pub text: String,
    pub fg: Rgb,
    pub bold: bool,
    pub badge: bool,
}

impl TCell {
    pub fn plain(s: &str) -> Self {
        TCell {
            text: s.into(),
            fg: FG,
            bold: false,
            badge: false,
        }
    }
    pub fn col(s: &str, fg: Rgb) -> Self {
        TCell {
            text: s.into(),
            fg,
            bold: false,
            badge: false,
        }
    }
    pub fn bold(s: &str, fg: Rgb) -> Self {
        TCell {
            text: s.into(),
            fg,
            bold: true,
            badge: false,
        }
    }
    pub fn badge(s: &str, bg: Rgb) -> Self {
        TCell {
            text: s.into(),
            fg: bg,
            bold: false,
            badge: true,
        }
    }
}

/// Table with a dim header, a faint rule, zebra rows; returns the next row.
pub fn table(
    t: &mut Term,
    x: i32,
    mut y: i32,
    cols: &[(&str, i32, Align)],
    rows: &[Vec<TCell>],
    hdr: bool,
    zebra: bool,
) -> i32 {
    let total: i32 = cols.iter().map(|c| c.1 + 2).sum();
    if hdr {
        let mut cx = x;
        for &(title, w, al) in cols {
            let s = pad(title, w as usize, al);
            t.put(cx, y, &s, DIM, None, false);
            cx += w + 2;
        }
        t.hline(x, y + 1, total - 2, FAINT, '─');
        y += 2;
    }
    for (ri, r) in rows.iter().enumerate() {
        let mut cx = x;
        if zebra && ri % 2 == 1 {
            t.fill(x - 1, y, total, 1, mix(NAVY, PANEL, 0.6));
        }
        for (&(_, w, al), cell) in cols.iter().zip(r) {
            let s: String = cell.text.chars().take(w as usize).collect();
            let s = pad(&s, w as usize, al);
            if cell.badge {
                badge(t, cx, y, &cell.text, NAVY, cell.fg);
            } else {
                t.put(cx, y, &s, cell.fg, None, cell.bold);
            }
            cx += w + 2;
        }
        y += 1;
    }
    y
}

fn pad(s: &str, w: usize, al: Align) -> String {
    match al {
        Align::Left => format!("{s:<w$}"),
        Align::Right => format!("{s:>w$}"),
    }
}

/// A line in the stage panel: plain dim text or styled segments.
pub enum StageLine<'a> {
    Dim(&'a str),
    Segs(Vec<Seg<'a>>),
}

/// The stage: a bordered box with the mascot on the left and the verb, detail
/// lines, meter and footer from column 40. Where the active work animates.
#[allow(clippy::too_many_arguments)]
pub fn stage(
    t: &mut Term,
    y: i32,
    h: i32,
    pose: Pose,
    title: &str,
    verb: &[Seg],
    lines: &[StageLine],
    frame: u32,
    rt: &str,
    col: Rgb,
    tfg: Rgb,
) {
    t.boxed(
        1,
        y,
        t.cols - 2,
        h,
        col,
        Some(title),
        tfg,
        Some(rt),
        DIM,
        None,
    );
    sprites::draw(t, 4, y + 1, pose, frame);
    t.segs(40, y + 2, verb);
    for (i, ln) in lines.iter().enumerate() {
        let yy = y + 3 + i as i32;
        match ln {
            StageLine::Dim(s) => {
                t.put(40, yy, s, DIM, None, false);
            }
            StageLine::Segs(s) => {
                t.segs(40, yy, s);
            }
        }
    }
}
