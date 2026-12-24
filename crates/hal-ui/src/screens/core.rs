//! The core session screens (02 home, 03 working, 04 edit + permission,
//! 05 summit, 06 done), drawn from state rather than hard-coded, with the
//! exact columns and colours of reference/screens.py.
//!
//! Layout: header on row 0; the transcript from row 1, every block preceded
//! by one blank row; a dock above the prompt (stage, permission card or the
//! summit mountain); the prompt box, an optional hint row and the status bar
//! at the bottom. Their rows depend on the dock, as in the mockups.

use crate::kit::{self, COLS};
use crate::model::*;
use crate::sprites::{self, Pose};
use crate::term::*;

pub const VERSION: &str = "v0.1.0";

/// Below the reference width, two-column panels (mascot + text) become one
/// column: no sprite, text from column 4.
fn wide(t: &Term) -> bool {
    t.cols >= COLS
}

/// Text column for panels: 40 beside the mascot, 4 when reflowed.
fn tx(t: &Term) -> i32 {
    if wide(t) { 40 } else { 4 }
}

/// Fit `s` into `n` cells, ending in `…` when cut (never wraps).
pub fn fit(s: &str, n: i32) -> String {
    let n = n.max(0) as usize;
    if s.chars().count() <= n {
        return s.to_string();
    }
    if n == 0 {
        return String::new();
    }
    let mut out: String = s.chars().take(n - 1).collect();
    out.push('…');
    out
}

// ------------------------------------------------------------------- blocks

fn mark(m: ToolMark) -> (&'static str, Rgb) {
    match m {
        ToolMark::Ok => ("✓ ", LEAF_L),
        ToolMark::Running => ("◐ ", TURQ),
        ToolMark::Fail => ("✗ ", kit::BAD),
        ToolMark::Waiting => ("○ ", FAINT),
        ToolMark::Cached => ("◆ ", VIOLET_L),
    }
}

const PYKW: [&str; 11] = [
    "def", "return", "if", "self", "import", "from", "class", "for", "in", "not", "None",
];

/// Tokenise like `re.findall(r'"[^"]*"|\w+|\s+|[^\w\s]', s)`.
fn py_tokens(s: &str) -> Vec<String> {
    let cs: Vec<char> = s.chars().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = vec![];
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '"'
            && let Some(j) = cs[i + 1..].iter().position(|&d| d == '"')
        {
            out.push(cs[i..i + j + 2].iter().collect());
            i += j + 2;
        } else if word(c) {
            let j = cs[i..]
                .iter()
                .position(|&d| !word(d))
                .map_or(cs.len(), |p| i + p);
            out.push(cs[i..j].iter().collect());
            i = j;
        } else if c.is_whitespace() {
            let j = cs[i..]
                .iter()
                .position(|d| !d.is_whitespace())
                .map_or(cs.len(), |p| i + p);
            out.push(cs[i..j].iter().collect());
            i = j;
        } else {
            out.push(c.to_string());
            i += 1;
        }
    }
    out
}

fn is_identifier(s: &str) -> bool {
    let mut it = s.chars();
    it.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && it.all(|c| c.is_alphanumeric() || c == '_')
}

/// Python-ish syntax colours for code in diffs and previews.
pub fn code(t: &mut Term, mut x: i32, y: i32, s: &str, base: Rgb, bg: Option<Rgb>) {
    for tok in py_tokens(s) {
        let c = if tok.starts_with('"') {
            TEAL
        } else if PYKW.contains(&tok.as_str()) {
            BLUE_L
        } else if tok.chars().next().is_some_and(char::is_uppercase) && is_identifier(&tok) {
            TURQ
        } else {
            base
        };
        x = t.put(x, y, &tok, c, bg, false);
    }
}

/// Blank rows before a block: one, except a diff, which hangs off the edit
/// line above it.
pub fn block_gap(b: &Block) -> i32 {
    if matches!(b, Block::Diff(_)) { 0 } else { 1 }
}

/// Height of a block in rows (without its leading blank row).
pub fn block_height(b: &Block) -> i32 {
    block_height_x(b, true)
}

/// Height with thoughts collapsed to two lines unless `expand`.
pub fn block_height_x(b: &Block, expand: bool) -> i32 {
    match b {
        Block::Thought { lines, .. } if !expand => 1 + lines.len().min(2) as i32,
        Block::User(_) | Block::Files(_) | Block::SummitStart { .. } => 1,
        Block::Thought { lines, .. } => 1 + lines.len() as i32,
        Block::Tools(v) => v.len() as i32,
        Block::Plan { items, .. } => 1 + items.len() as i32,
        Block::Diff(lines) => lines.len() as i32 + 2,
        Block::Text(lines) => lines.len() as i32,
        Block::SummitDone { sherpas, .. } => {
            1 + if one_line(sherpas) {
                1
            } else {
                sherpas.len() as i32
            }
        }
        Block::Card(_) => 16,
        Block::Notice { body, .. } => {
            if body.is_empty() {
                1
            } else {
                2
            }
        }
    }
}

pub fn draw_block(t: &mut Term, y: i32, b: &Block, frame: u32, yeti: bool) {
    draw_block_x(t, y, b, frame, yeti, true)
}

pub fn draw_block_x(t: &mut Term, y: i32, b: &Block, frame: u32, yeti: bool, expand: bool) {
    match b {
        Block::User(text) => {
            let w = t.cols - 5;
            kit::user(t, y, &fit(text, w))
        }
        Block::Thought { secs, lines } => {
            let label = format!("Thought for {secs:.1}s");
            t.segs(
                2,
                y,
                &[("◆ ", VIOLET_L, false, None), (&label, DIM, false, None)],
            );
            let w = t.cols - 5;
            let n = if expand {
                lines.len()
            } else {
                lines.len().min(2)
            };
            for (i, l) in lines.iter().take(n).enumerate() {
                t.put(4, y + 1 + i as i32, &fit(l, w), FAINT, None, false);
            }
        }
        Block::Tools(v) => {
            for (i, tl) in v.iter().enumerate() {
                let yy = y + i as i32;
                let (m, mc) = mark(tl.mark);
                let ic = format!("{} ", tl.icon);
                let name = format!("{:<6}", tl.name);
                let room = t.cols - 3 - tl.result.chars().count() as i32 - 2 - 13;
                let arg = format!(" {}", fit(&tl.args, room));
                t.segs(
                    2,
                    yy,
                    &[
                        (m, mc, false, None),
                        (&ic, TURQ, false, None),
                        (&name, WHITE, true, None),
                        (&arg, FG, false, None),
                    ],
                );
                if !tl.result.is_empty() {
                    let col = match tl.result_tone {
                        ResultTone::Dim => DIM,
                        ResultTone::Ok => LEAF_L,
                        ResultTone::Bad => kit::BAD,
                    };
                    t.rput(t.cols - 3, yy, &tl.result, col, None, false);
                }
            }
        }
        Block::Plan { items, hint } => {
            let n = items.len();
            let k = items.iter().filter(|i| i.state == PlanState::Done).count();
            let done = "▰".repeat(k);
            let todo = "▱".repeat(n - k);
            let frac = format!("  {k}/{n}");
            t.segs(
                2,
                y,
                &[
                    ("☰ ", TURQ, false, None),
                    ("plan", WHITE, true, None),
                    ("  ", DIM, false, None),
                    (&done, TURQ, false, None),
                    (&todo, FAINT, false, None),
                    (&frac, DIM, false, None),
                ],
            );
            for (i, it) in items.iter().enumerate() {
                let (m, c, mc) = match it.state {
                    PlanState::Done => ("✓ ", DIM, LEAF_L),
                    PlanState::Active => ("◐ ", WHITE, TURQ),
                    PlanState::Todo => ("○ ", FG, FAINT),
                };
                let yy = y + 1 + i as i32;
                let end = t.segs(4, yy, &[(m, mc, true, None), (&it.text, c, false, None)]);
                if it.state == PlanState::Active
                    && let Some(h) = hint
                {
                    t.put(50.max(end + 2), yy, h, TURQ, None, false);
                }
            }
        }
        Block::Diff(lines) => {
            t.frame(3, y, t.cols - 6, lines.len() as i32 + 2, BORDER, None, None);
            for (i, l) in lines.iter().enumerate() {
                let yy = y + 1 + i as i32;
                let bg = match l.kind {
                    DiffKind::Add => Some(add_bg()),
                    DiffKind::Del => Some(del_bg()),
                    DiffKind::Ctx => None,
                };
                if let Some(b) = bg {
                    t.fill(4, yy, t.cols - 8, 1, b);
                }
                t.put(5, yy, &format!("{:>3}", l.n), DIM, bg, false);
                let (k, kc) = match l.kind {
                    DiffKind::Add => ("+", LEAF_L),
                    DiffKind::Del => ("-", VIOLET_L),
                    DiffKind::Ctx => (" ", VIOLET_L),
                };
                t.put(9, yy, k, kc, bg, true);
                code(t, 11, yy, &l.text, FG, bg);
            }
        }
        Block::Text(lines) => {
            let w = t.cols - 3;
            for (i, l) in lines.iter().enumerate() {
                t.put(2, y + i as i32, &fit(l, w), FG, None, false);
            }
        }
        Block::Files(files) => {
            let mut segs: Vec<Seg> = vec![("Files  ", DIM, false, None)];
            for (i, f) in files.iter().enumerate() {
                if i > 0 {
                    segs.push(("  ·  ", FAINT, false, None));
                }
                segs.push((f, TURQ, false, None));
            }
            t.segs(2, y, &segs);
        }
        Block::SummitStart { note } => {
            let n = format!("  {note}");
            t.segs(
                2,
                y,
                &[
                    ("◆ ", TURQ, false, None),
                    ("summit", WHITE, true, None),
                    (&n, DIM, false, None),
                ],
            );
        }
        Block::SummitDone { note, sherpas } => {
            let one = one_line(sherpas);
            let n = format!("  {note}");
            t.segs(
                2,
                y,
                &[
                    ("✓ ", LEAF_L, false, None),
                    ("▲ ", TURQ, false, None),
                    ("summit", WHITE, true, None),
                    (&n, DIM, false, None),
                ],
            );
            let labels: Vec<String> = sherpas
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let mark = if s.ok { "✓" } else { "×" };
                    let gap = if i == 0 || !one { "" } else { "    " };
                    format!("{gap}{mark} {} ", s.label)
                })
                .collect();
            let tint = |s: &SherpaDone| if s.ok { LEAF_L } else { DIM };
            if !one {
                for (i, (l, s)) in labels.iter().zip(sherpas).enumerate() {
                    let name = fit(&s.name, t.cols - 12);
                    let segs = [
                        (l.as_str(), tint(s), false, None),
                        (&name, DIM, false, None),
                    ];
                    t.segs(4, y + 1 + i as i32, &segs);
                }
                return;
            }
            let mut segs: Vec<Seg> = vec![];
            for (l, s) in labels.iter().zip(sherpas) {
                segs.push((l, tint(s), false, None));
                segs.push((&s.name, DIM, false, None));
            }
            t.segs(4, y + 1, &segs);
        }
        Block::Card(c) => draw_card(t, y, c, frame, yeti),
        Block::Notice { tone, title, body } => {
            let tone = match tone {
                Tone::Ok => kit::Tone::Ok,
                Tone::Warn => kit::Tone::Warn,
                Tone::Bad => kit::Tone::Bad,
                Tone::Info => kit::Tone::Info,
                Tone::Hal => kit::Tone::Hal,
            };
            kit::toast(t, 2, y, t.cols - 4, tone, title, body);
        }
    }
}

/// Whether the finished sherpas fit on one row of the narrowest screen;
/// otherwise each gets its own.
fn one_line(sherpas: &[SherpaDone]) -> bool {
    let w = |s: &SherpaDone| s.label.chars().count() + s.name.chars().count() + 7;
    sherpas.iter().map(w).sum::<usize>() <= 78
}

fn pad(s: &str, w: usize, right: bool) -> String {
    if right {
        format!("{s:>w$}")
    } else {
        format!("{s:<w$}")
    }
}

fn draw_card(t: &mut Term, y: i32, c: &SummitCard, frame: u32, yeti: bool) {
    let rt = format!("{} · {}", c.elapsed, c.tokens);
    t.boxed(
        1,
        y,
        t.cols - 2,
        16,
        TURQ,
        Some("▲ Summit reached"),
        TURQ,
        Some(&rt),
        DIM,
        None,
    );
    if yeti && wide(t) {
        sprites::draw(t, 4, y + 2, Pose::Summit, frame);
    }
    let tx = tx(t);
    t.segs(tx, y + 2, &[(&c.headline, WHITE, true, None)]);
    let files = format!(
        "{} file{} changed  ",
        c.files_changed,
        if c.files_changed == 1 { "" } else { "s" }
    );
    let add = format!("+{}", c.added);
    let del = format!(" −{}", c.removed);
    let tests = c
        .tests
        .as_ref()
        .map(|s| format!("   ·   {s}"))
        .unwrap_or_default();
    t.segs(
        tx,
        y + 3,
        &[
            (&files, DIM, false, None),
            (&add, LEAF_L, false, None),
            (&del, VIOLET_L, false, None),
            (&tests, DIM, false, None),
        ],
    );
    let mut ny = y + 5;
    if let Some(tb) = &c.table {
        let hdr: String = tb.cols.iter().map(|(h, w, r)| pad(h, *w, *r)).collect();
        t.put(tx, y + 5, &hdr, DIM, None, false);
        t.hline(tx, y + 6, hdr.chars().count() as i32, FAINT, '─');
        for (ri, row) in tb.rows.iter().enumerate() {
            let yy = y + 7 + ri as i32;
            if tb.best == Some(ri) {
                let cells: Vec<String> = row
                    .iter()
                    .zip(&tb.cols)
                    .map(|(v, (_, w, r))| pad(v, *w, *r))
                    .collect();
                let mut segs: Vec<Seg> = vec![];
                for (ci, s) in cells.iter().enumerate() {
                    // Winning numbers in turquoise; the last column (cost of the
                    // win, e.g. speed) stays plain.
                    let (col, bold) = if ci == 0 {
                        (WHITE, true)
                    } else if ci + 1 < cells.len() {
                        (TURQ, true)
                    } else {
                        (FG, false)
                    };
                    segs.push((s, col, bold, None));
                }
                t.segs(tx, yy, &segs);
            } else {
                let line: String = row
                    .iter()
                    .zip(&tb.cols)
                    .map(|(v, (_, w, r))| pad(v, *w, *r))
                    .collect();
                t.put(tx, yy, &line, FG, None, false);
            }
        }
        ny = y + 7 + tb.rows.len() as i32 + 1;
    }
    for (i, n) in c.notes.iter().enumerate() {
        t.put(tx, ny + 2 * i as i32, n, FAINT, None, false);
    }
}

// --------------------------------------------------------------------- docks

/// Stage panel, 14 rows: the active work, animated.
pub fn draw_stage(t: &mut Term, y: i32, s: &StageView, frame: u32, yeti: bool) {
    let rt = if s.pose == Pose::Idle {
        "⏎ to send"
    } else {
        "esc to interrupt"
    };
    t.boxed(
        1,
        y,
        t.cols - 2,
        14,
        BORDER,
        Some(&s.title),
        TURQ,
        Some(rt),
        DIM,
        None,
    );
    let x = if yeti && wide(t) {
        sprites::draw(t, 4, y + 1, s.pose, frame);
        40
    } else {
        // `/yeti off` (or a narrow window): a one-line spinner and the verb.
        let sp = ['◐', '◓', '◑', '◒'][(frame % 4) as usize];
        t.put(4, y + 2, &format!("{sp} "), TURQ, None, false);
        6
    };
    let verb = format!("{} ", s.verb);
    let target = fit(&s.target, t.cols - x - 3 - verb.chars().count() as i32);
    t.segs(
        x,
        y + 2,
        &[(&verb, TURQ, true, None), (&target, WHITE, false, None)],
    );
    t.put(x, y + 3, &fit(&s.detail, t.cols - x - 3), DIM, None, false);
    if let Some((p, label)) = &s.progress {
        let bw = 40.min(t.cols - x - 20);
        let n = ((bw as f64) * p) as i32;
        t.put(
            x,
            y + 5,
            &"━".repeat(n.clamp(0, bw) as usize),
            TURQ,
            None,
            false,
        );
        t.put(
            x + n,
            y + 5,
            &"─".repeat((bw - n).max(0) as usize),
            FAINT,
            None,
            false,
        );
        t.put(x + bw + 2, y + 5, label, DIM, None, false);
    }
    if let Some(f) = &s.footer {
        t.put(x, y + 6, f, FAINT, None, false);
    }
    for (i, (prefix, codeline)) in s.preview.iter().take(5).enumerate() {
        let room = t.cols - x - 3 - prefix.chars().count() as i32;
        t.segs(
            x,
            y + 8 + i as i32,
            &[
                (prefix, LEAF_L, false, None),
                (&fit(codeline, room), FG, false, None),
            ],
        );
    }
}

/// The stage at any height from 3 to 14 rows: full at 14, the compact
/// "ready" strip with the mini yeti at 6 or less, and in between the full
/// panel cut like a closing curtain (for the grow/shrink transition).
pub fn draw_stage_h(t: &mut Term, y: i32, s: &StageView, frame: u32, yeti: bool, h: i32) {
    if h >= 14 {
        return draw_stage(t, y, s, frame, yeti);
    }
    if h <= 6 && s.pose == Pose::Idle {
        let h = h.max(3);
        t.boxed(
            1,
            y,
            t.cols - 2,
            h,
            BORDER,
            Some("◆ ready"),
            TURQ,
            Some("⏎ to send"),
            DIM,
            None,
        );
        let x = if yeti && h >= 6 {
            sprites::mini(t, 4, y + 1);
            14
        } else {
            4
        };
        let note = fit("breathes and blinks as you type", t.cols - x - 3);
        if h >= 4 {
            t.segs(x, y + h / 2 - 1, &[("Ready", TURQ, true, None)]);
            t.put(x, y + h / 2, &note, DIM, None, false);
        } else {
            t.segs(x, y + 1, &[("Ready", TURQ, true, None)]);
        }
        return;
    }
    let h = h.max(2);
    let mut full = Term::new(t.cols, 14);
    draw_stage(&mut full, 0, s, frame, yeti);
    paste(t, &full, 0, y, h - 1);
    let bar = "─".repeat((t.cols - 4).max(0) as usize);
    t.put(1, y + h - 1, &format!("╰{bar}╯"), BORDER, None, false);
}

/// Rows the pinned task list needs (header + items, at most `cap` items).
pub fn task_list_height(items: &[PlanItem], cap: usize) -> i32 {
    1 + items.len().min(cap) as i32
}

/// Which items the task list shows when there are more than `cap`: the one
/// in progress and those still to do come first, then the latest done
/// ones. Returns the shown indices (in order) and the hidden ones.
fn task_rows(items: &[PlanItem], cap: usize) -> (Vec<usize>, Vec<usize>) {
    if items.len() <= cap {
        return ((0..items.len()).collect(), vec![]);
    }
    let room = cap - 1; // one row says what was folded away
    let is = |i: &usize, st: PlanState| items[*i].state == st;
    let done_latest: Vec<usize> = (0..items.len())
        .rev()
        .filter(|i| is(i, PlanState::Done))
        .collect();
    // In progress, the last one finished (for context), what's left, then
    // older finished ones.
    let mut order: Vec<usize> = (0..items.len())
        .filter(|i| is(i, PlanState::Active))
        .collect();
    order.extend(done_latest.first());
    order.extend((0..items.len()).filter(|i| is(i, PlanState::Todo)));
    order.extend(done_latest.iter().skip(1));
    let mut shown: Vec<usize> = order[..room].to_vec();
    shown.sort_unstable();
    let hidden = (0..items.len()).filter(|i| !shown.contains(i)).collect();
    (shown, hidden)
}

/// The task list pinned above the stage while HAL works, Claude Code style:
/// ✔ done (grey, struck through), ◼ in progress (blue box, white),
/// ◻ still to do (white).
pub fn draw_task_list(
    t: &mut Term,
    y: i32,
    items: &[PlanItem],
    cap: usize,
    verb: &str,
    note: &str,
    frame: u32,
) {
    const SPIN: [&str; 8] = ["✻", "✶", "✳", "✢", "·", "✢", "✳", "✶"];
    let k = items.iter().filter(|i| i.state == PlanState::Done).count();
    let verb = if verb.is_empty() { "Working" } else { verb };
    t.segs(
        2,
        y,
        &[
            (SPIN[frame as usize % SPIN.len()], hx("#E8A46A"), true, None),
            (" ", FG, false, None),
            (&format!("{verb}…"), hx("#E8A46A"), true, None),
            (&format!(" {note}"), DIM, false, None),
        ],
    );
    t.rput(
        t.cols - 3,
        y,
        &format!("{k}/{} done", items.len()),
        FAINT,
        None,
        false,
    );
    let (shown, hidden) = task_rows(items, cap);
    let w = t.cols - 10;
    let mut yy = y + 1;
    for &i in &shown {
        let it = &items[i];
        let text = fit(&it.text, w);
        match it.state {
            PlanState::Done => {
                t.put(4, yy, "✔", LEAF_L, None, false);
                t.put(6, yy, &text, DIM, None, false);
                t.strike(6, yy, text.chars().count() as i32);
            }
            PlanState::Active => {
                t.put(4, yy, "◼", BLUE_L, None, false);
                t.put(6, yy, &text, WHITE, None, true);
            }
            PlanState::Todo => {
                t.put(4, yy, "◻", WHITE, None, false);
                t.put(6, yy, &text, WHITE, None, false);
            }
        }
        yy += 1;
    }
    if !hidden.is_empty() {
        let d = hidden
            .iter()
            .filter(|&&i| items[i].state == PlanState::Done)
            .count();
        let n = hidden.len();
        let s = if n == 1 { "" } else { "s" };
        let msg = if d == n {
            format!("… +{n} task{s} (done)")
        } else {
            format!("… +{n} more task{s} ({d} done)")
        };
        t.put(4, yy, &msg, DIM, None, false);
    }
}

/// Permission card, 17 rows.
pub fn draw_permission(t: &mut Term, y: i32, p: &PermissionView, frame: u32, yeti: bool) {
    if let Some(r) = &p.route {
        return draw_route(t, y, p, r);
    }
    t.boxed(
        1,
        y,
        t.cols - 2,
        17,
        TURQ,
        Some("◆ permission"),
        TURQ,
        None,
        DIM,
        None,
    );
    if yeti && wide(t) {
        sprites::draw(t, 4, y + 2, Pose::Ask, frame);
    }
    let x = tx(t);
    let room = t.cols - x - 2;
    t.put(x, y + 2, &fit(&p.title, room), WHITE, None, true);
    let mut ny = y + 4;
    if let Some(cmd) = &p.command {
        let cmd = fit(cmd, room - 2);
        t.fill(x, ny, cmd.chars().count() as i32 + 2, 1, PANEL);
        t.put(x + 1, ny, &cmd, FG, Some(PANEL), false);
        ny += 1;
    }
    t.put(x, ny, &fit(&p.detail, room), DIM, None, false);
    let fitted: Vec<String> = p.options.iter().map(|o| fit(o, room - 6)).collect();
    let opts: Vec<&str> = fitted.iter().map(String::as_str).collect();
    kit::opts(t, x, ny + 2, &opts, p.selected, 60.min(room));
    let after = ny + 2 + opts.len() as i32 + 1;
    t.put(
        x,
        after,
        "↑↓ select   ⏎ confirm   esc cancel",
        FAINT,
        None,
        false,
    );
    t.put(x, after + 2, &fit(&p.footer, room), FAINT, None, false);
}

/// "Route up to Claude?" (screen 10's card, in the permission card's 17
/// rows): the reason, both lanes with cost, what leaves the machine, and the
/// choices.
fn draw_route(t: &mut Term, y: i32, p: &PermissionView, r: &RouteCard) {
    t.boxed(
        1,
        y,
        t.cols - 2,
        17,
        TURQ,
        Some("◆ route up to Claude?"),
        TURQ,
        Some("↑↓ ⏎ · esc keeps it local"),
        DIM,
        None,
    );
    let room = t.cols - 8;
    t.put(4, y + 2, &fit(&p.title, room), WHITE, None, true);
    t.put(4, y + 3, &fit(&p.detail, room), FG, None, false);
    for (i, (lane, model, cost, note)) in r.lanes.iter().enumerate() {
        let yy = y + 5 + i as i32;
        let claude = lane == "claude";
        let name = format!("{lane:<7}{}", fit(model, 24));
        t.put(
            4,
            yy,
            &format!("{name:<31}"),
            if claude { WHITE } else { FG },
            None,
            claude,
        );
        t.put(
            36,
            yy,
            &format!("{cost:>9}"),
            if claude { TURQ } else { kit::OK },
            None,
            false,
        );
        t.put(48, yy, &fit(note, t.cols - 52), DIM, None, false);
    }
    t.put(4, y + 8, "leaves this machine", DIM, None, false);
    let mut lines: Vec<String> = r.leaves.iter().take(1).cloned().collect();
    if r.leaves.len() > 1 {
        lines.push(r.leaves[1..].join(" · "));
    }
    for (i, l) in lines.iter().enumerate() {
        t.segs(
            6,
            y + 9 + i as i32,
            &[
                ("· ", FAINT, false, None),
                (&fit(l, room - 4), FG, false, None),
            ],
        );
    }
    let fitted: Vec<String> = p.options.iter().map(|o| fit(o, room - 6)).collect();
    let opts: Vec<&str> = fitted.iter().map(String::as_str).collect();
    kit::opts(t, 4, y + 12, &opts, p.selected, 70.min(room));
}

/// The summit mountain with sherpas climbing (26 rows). Progress is altitude
/// toward 8,848 m.
pub fn draw_summit(t: &mut Term, y: i32, sherpas: &[Sherpa]) {
    t.boxed(
        1,
        y,
        t.cols - 2,
        26,
        BORDER,
        Some("◆ summit"),
        TURQ,
        Some("▲ 8,848 m = done"),
        DIM,
        None,
    );
    if !wide(t) {
        // One column: the legend only.
        legend(t, y, sherpas, 7);
        return;
    }
    let (top, bot) = (y + 4, y + 23);
    let (x0, x1, pk) = (9, 73, 41);
    let height = |x: i32| -> f64 {
        let main = (1.0 - (x - pk).abs() as f64 / 28.0).max(0.0).powf(1.25);
        let sub = 0.56 * (1.0 - (x - 61).abs() as f64 / 12.0).max(0.0).powf(1.2);
        let sub2 = 0.40 * (1.0 - (x - 19).abs() as f64 / 11.0).max(0.0).powf(1.2);
        main.max(sub).max(sub2).min(1.0)
    };
    let span = (bot - top) * 2;
    let mut surf = std::collections::HashMap::new();
    for x in x0 - 4..x1 + 6 {
        let h = height(x);
        if h <= 0.005 {
            continue;
        }
        let th = ((1.0 - h) * span as f64).round_ties_even() as i32;
        let (ry, half) = (top + th / 2, th % 2);
        surf.insert(x, ry + if half == 1 { 1 } else { 0 });
        for yy in ry..=bot {
            let lv = (bot - yy) as f64 / (bot - top) as f64;
            let mut col = mix(mix(NAVY, BLUE, 0.35), TEAL, lv * 0.9);
            if lv > 0.74 {
                col = mix(col, WHITE, (lv - 0.74) * 2.6);
            }
            if yy == ry && half == 1 {
                t.put(x, yy, "▄", col, None, false);
            } else {
                t.fill(x, yy, 1, 1, col);
                if (bot - yy) % 4 == 2 && yy > ry {
                    t.put(x, yy, "─", mix(col, WHITE, 0.25), Some(col), false);
                }
            }
        }
    }
    let speak = surf[&pk];
    t.put(pk, speak - 1, "▲", WHITE, None, true);
    t.put(pk + 1, speak - 2, "⚑", TURQ, None, false);
    for (alt, lab) in [(1.0, "8848"), (0.68, "6000"), (0.34, "3000"), (0.0, "   0")] {
        let yy = (bot as f64 - alt * (bot - top) as f64).round_ties_even() as i32;
        t.put(2, yy, &format!("{lab} ┤"), DIM, None, false);
    }
    t.put(x0, bot + 1, "△ base camp", DIM, None, false);
    for (i, s) in sherpas.iter().enumerate() {
        let p = s.progress.min(0.97);
        // As in the mockup: the first sherpa takes the left flank, the next
        // two the right, then they alternate.
        let side = match i {
            0 => -1,
            1 | 2 => 1,
            _ if i % 2 == 1 => -1,
            _ => 1,
        };
        let mut x = if side < 0 { x0 } else { x1 };
        if side < 0 {
            for xx in x0..=pk {
                x = xx;
                if height(xx) >= p {
                    break;
                }
            }
        } else {
            let mut xx = x1;
            while xx > pk - 1 {
                x = xx;
                if height(xx) >= p {
                    break;
                }
                xx -= 1;
            }
        }
        let yy = surf.get(&x).copied().unwrap_or(bot) - 4;
        if side < 0 {
            sprites::mini(t, x - 8, yy);
            t.put(x - 12, yy + 1, &s.label, NAVY, Some(TURQ), true);
        } else {
            sprites::mini(t, x + 1, yy);
            t.put(x - 3, yy + 1, &s.label, NAVY, Some(TURQ), true);
        }
    }
    legend(t, y, sherpas, 82);
}

fn legend(t: &mut Term, y: i32, sherpas: &[Sherpa], lx: i32) {
    t.put(lx, y + 2, "Sherpas", WHITE, None, true);
    // Four helpers fit when packed a row tighter.
    let gap = if sherpas.len() > 3 { 5 } else { 6 };
    for (i, s) in sherpas.iter().enumerate() {
        let yy = y + 4 + i as i32 * gap;
        let p = s.progress.min(0.99);
        sprites::mini(t, lx - 3, yy);
        t.put(lx + 6, yy, &s.label, NAVY, Some(TURQ), true);
        if s.focused {
            t.put(lx + 5, yy, "▸", WHITE, None, true);
            t.put(lx + 9, yy, &s.dataset, WHITE, None, true);
        } else {
            t.put(lx + 9, yy, &s.dataset, FG, None, false);
        }
        let alt = format!("{} m", thousands((p * 8848.0) as i64));
        let x = t.segs(
            lx + 6,
            yy + 1,
            &[("▲ ", TURQ, false, None), (&alt, WHITE, true, None)],
        );
        if !s.model.is_empty() {
            // The prefix every Claude model shares says nothing here.
            let m = s.model.strip_prefix("claude-").unwrap_or(&s.model);
            let m = fit(&format!(" · {m}"), t.cols - 2 - x);
            t.put(x, yy + 1, &m, CYAN, None, false);
        }
        let bw = 22;
        let n = (bw as f64 * p) as i32;
        t.put(lx + 6, yy + 2, &"━".repeat(n as usize), TURQ, None, false);
        t.put(
            lx + 6 + n,
            yy + 2,
            &"─".repeat((bw - n) as usize),
            FAINT,
            None,
            false,
        );
        // What it has spent, once it has; until then what it's doing.
        if s.spend.is_empty() {
            let verb = s.pose.info().verb.to_lowercase();
            t.put(lx + 6, yy + 3, &verb, CYAN, None, false);
        } else {
            t.put(lx + 6, yy + 3, &s.spend, CYAN, None, false);
        }
        let act: String = s.activity.chars().take(23).collect();
        t.put(lx + 6, yy + 4, &act, DIM, None, false);
    }
}

pub fn thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

// -------------------------------------------------------------------- chrome

/// `▰▰▱▱…` for a context fraction, 10 blocks.
pub fn ctx_bar(ctx: f64) -> String {
    let k = ((ctx * 10.0).round_ties_even() as usize).min(10);
    format!("{}{}", "▰".repeat(k), "▱".repeat(10 - k))
}

fn status_right(s: &Session) -> String {
    let pct = (s.status.ctx * 100.0).round_ties_even() as i64;
    let base = format!("ctx {} {pct}%", ctx_bar(s.status.ctx));
    match (&s.dock, &s.status.timer) {
        (Dock::Summit(_), _) => format!("{base} "),
        (_, Some(t)) if s.busy || !matches!(s.dock, Dock::None) => format!("{base}   {t} "),
        _ => format!("{base}   ◆ yeti {} ", if s.yeti { "on" } else { "off" }),
    }
}

/// The working session screen (03/04/05/06) at the reference width.
pub fn session(s: &Session, rows: i32, frame: u32) -> Term {
    session_w(s, COLS, rows, frame)
}

/// The working session screen, `cols` × `rows` (cols ≤ 112 reflows).
pub fn session_w(s: &Session, cols: i32, rows: i32, frame: u32) -> Term {
    let mut t = Term::new(cols.min(COLS), rows);
    kit::header_plain(&mut t, &s.model, &s.cwd);
    // Bottom chrome positions by dock (see module docs).
    let (dock_h, prompt_y, hints_y): (i32, i32, Option<i32>) = match &s.dock {
        Dock::Stage(_) => (
            s.stage_h.unwrap_or(14).clamp(3, 14),
            rows - 6,
            Some(rows - 3),
        ),
        Dock::Permission(_) => (17, rows - 5, None),
        Dock::Summit(_) => (26, rows - 7, Some(rows - 4)),
        Dock::None => (0, rows - 5, None),
    };
    // The stage sits flush on the prompt box; cards keep one blank row.
    let dock_y = prompt_y
        - dock_h
        - if matches!(s.dock, Dock::Permission(_) | Dock::Summit(_)) {
            1
        } else {
            0
        };
    let mut area_end = if dock_h > 0 { dock_y } else { prompt_y }; // exclusive
    // While HAL works, the live app pins the plan above the stage.
    let pinned = s
        .blocks
        .iter()
        .rev()
        .find_map(|b| match b {
            Block::Plan { items, .. } if !items.is_empty() => Some(items),
            _ => None,
        })
        .filter(|_| s.tasks_pinned && s.busy && s.show_plan);
    let cap = 8.min(((area_end - 1) / 3).max(2) as usize);
    let tasks_y = pinned.map(|items| {
        let y = area_end - 1 - task_list_height(items, cap);
        area_end = y;
        y
    });
    // Transcript: lay out every block, then show the tail that fits.
    let shown: Vec<&Block> = s
        .blocks
        .iter()
        .filter(|b| s.show_plan && pinned.is_none() || !matches!(b, Block::Plan { .. }))
        .collect();
    let mut total = 0;
    for b in &shown {
        total += block_gap(b) + block_height_x(b, s.expand);
    }
    let mut tr = Term::new(t.cols, total.max(1));
    let mut yy = 0;
    for b in &shown {
        yy += block_gap(b);
        draw_block_x(&mut tr, yy, b, frame, s.yeti, s.expand);
        yy += block_height_x(b, s.expand);
    }
    let avail = area_end - 1;
    let skip = (total - avail).max(0);
    paste(&mut t, &tr, skip, 1, avail);
    if let (Some(items), Some(ty)) = (pinned, tasks_y) {
        let verb = match &s.dock {
            Dock::Stage(st) => st.verb.as_str(),
            _ => "",
        };
        draw_task_list(&mut t, ty, items, cap, verb, &s.tasks_note, frame);
    }
    match &s.dock {
        Dock::Stage(st) => draw_stage_h(&mut t, dock_y, st, frame, s.yeti, dock_h),
        Dock::Permission(p) => draw_permission(&mut t, dock_y, p, frame, s.yeti),
        Dock::Summit(sh) => draw_summit(&mut t, dock_y, sh),
        Dock::None => {}
    }
    let (ph, placeholder, cursor) = match &s.dock {
        _ if !s.input.is_empty() => (s.input.as_str(), false, true),
        Dock::Stage(_) if !s.busy => ("Ask HAL to build, fix or explain something…", true, true),
        Dock::Stage(_) => (
            "queue a follow-up…  (HAL is working — messages are queued)",
            true,
            true,
        ),
        Dock::Permission(_) => ("waiting for your answer above…", true, false),
        Dock::Summit(_) => ("queue a follow-up…", true, true),
        Dock::None => ("Ask HAL to build, fix or explain something…", true, true),
    };
    if s.input.is_empty() {
        kit::prompt_box(&mut t, prompt_y, ph, placeholder, cursor);
    } else {
        kit::prompt_input(&mut t, prompt_y, ph, s.input_cursor);
    }
    if let Some(hy) = hints_y {
        let hints = match &s.dock {
            Dock::Summit(_) => "tab focus a sherpa   ctrl+k stop one   esc stop all",
            Dock::Stage(_) if !s.busy => {
                "⏎ send   ⇧⏎ newline   / commands   ⇧tab mode   ← treks   ctrl+o expand thoughts"
            }
            _ => "⇧tab mode   esc stop   ctrl+o expand thoughts   ctrl+t toggle plan",
        };
        t.put(3, hy, hints, FAINT, None, false);
    }
    let right = status_right(s);
    match &s.dock {
        Dock::Summit(sh) => {
            let lead = format!("{} sherpas climbing", sh.len());
            let mut tail = String::new();
            if let Some(tm) = &s.status.timer {
                tail.push_str(&format!("  ·  {tm}"));
            }
            if let Some(tk) = &s.status.tokens {
                tail.push_str(&format!("  ·  {tk}"));
            }
            kit::status(
                &mut t,
                rows - 1,
                &[("◆ ", TURQ, false), (&lead, FG, false), (&tail, DIM, false)],
                &right,
            );
        }
        _ => {
            let act = format!("  ·  {}", s.status.activity);
            kit::status(
                &mut t,
                rows - 1,
                &[
                    ("◆ ", TURQ, false),
                    (&s.status.mode, FG, false),
                    (&act, if s.status.attention { TURQ } else { DIM }, false),
                ],
                &right,
            );
        }
    }
    t
}

/// Copy `rows` rows of `src` starting at `src_y` into `dst` at `dst_y`.
pub fn paste(dst: &mut Term, src: &Term, src_y: i32, dst_y: i32, rows: i32) {
    for r in 0..rows {
        let sy = src_y + r;
        let dy = dst_y + r;
        if sy < 0 || sy >= src.rows || dy < 0 || dy >= dst.rows {
            continue;
        }
        for x in 0..dst.cols.min(src.cols) {
            let c = *src.cell(x, sy);
            dst.cells[(dy * dst.cols + x) as usize] = c;
        }
    }
    for o in &src.overlays {
        let sy = o.row as i32;
        if sy >= src_y && sy < src_y + rows {
            let mut o = o.clone();
            o.row = (sy - src_y + dst_y) as u16;
            dst.overlays.push(o);
        }
    }
}

// ---------------------------------------------------------------------- home

#[derive(Debug, Clone, PartialEq)]
pub struct Trek {
    pub when: String,
    pub title: String,
    pub status: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HomeView {
    pub member: String,
    pub member_note: String,
    pub model: String,
    pub model_note: String,
    pub cwd: String,
    pub mode: String,
    pub yeti: bool,
    pub recent: Vec<Trek>,
    pub skills: Vec<String>,
    pub connected: Vec<String>,
    pub ctx: f64,
    pub badge: String,
    pub input: String,
    /// Cursor position in `input`, in chars (None = at the end).
    pub input_cursor: Option<usize>,
    /// The trek menu opened with ← (live app only; not in the mockup).
    pub picker: Option<TrekPicker>,
    /// Show the "← all treks" hint (live app only; not in the mockup).
    pub trek_hint: bool,
    /// Status bar mode label, e.g. "ask mode".
    pub mode_label: String,
}

/// One saved session, as the trek menu shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrekItem {
    pub when: String,
    pub title: String,
    /// "✓ summit", "◐ paused", "◐ unfinished", "✗ stopped".
    pub status: String,
    pub done: bool,
    pub model: String,
    /// Messages the user sent.
    pub turns: usize,
    pub tool_calls: usize,
    pub cost_usd: f64,
    /// HAL's last words in that session.
    pub last_reply: String,
    /// e.g. "Dec 1, 23:56".
    pub started: String,
}

/// The trek menu: every saved session in this workspace, filtered as you type.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrekPicker {
    pub items: Vec<TrekItem>,
    /// Index into the filtered list.
    pub sel: usize,
    pub query: String,
    /// ctrl+x pressed once: the selected trek is marked for deletion.
    pub armed: bool,
}

impl TrekPicker {
    /// Indices of the items matching the query (case-insensitive, every word).
    pub fn filtered(&self) -> Vec<usize> {
        let q = self.query.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        (0..self.items.len())
            .filter(|&i| {
                let hay =
                    format!("{} {}", self.items[i].title, self.items[i].last_reply).to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect()
    }

    /// The selected item's index into `items`.
    pub fn selected(&self) -> Option<usize> {
        self.filtered().get(self.sel).copied()
    }
}

/// The trek menu, `h` rows tall at row `y`: a filter line, the list, and a
/// preview of the selected trek with the mini yeti.
pub fn draw_trek_picker(t: &mut Term, y: i32, h: i32, p: &TrekPicker) {
    if h < 10 {
        return;
    }
    // The home screen's Devanagari overlay would print over the panel.
    t.overlays
        .retain(|o| (o.row as i32) < y || (o.row as i32) >= y + h);
    let w = t.cols - 2;
    let shown = p.filtered();
    let count = if p.query.is_empty() {
        format!("{} in this workspace", p.items.len())
    } else {
        format!("{} of {}", shown.len(), p.items.len())
    };
    // Blank the home screen under the panel (fill only sets colours).
    for yy in y..y + h {
        t.put(1, yy, &" ".repeat(w as usize), FG, Some(BG), false);
    }
    t.boxed(
        1,
        y,
        w,
        h,
        BORDER,
        Some("◆ your treks"),
        TURQ,
        Some(&count),
        DIM,
        Some(BG),
    );
    // Filter line.
    t.put(3, y + 1, "⌕", TURQ, None, true);
    if p.query.is_empty() {
        t.put(5, y + 1, "t", NAVY, Some(TURQ), false);
        t.put(6, y + 1, "ype to filter", DIM, None, false);
    } else {
        let q = fit(&p.query, w - 40);
        t.put(5, y + 1, &q, FG, None, false);
        t.put(5 + q.chars().count() as i32, y + 1, "█", TURQ, None, false);
    }
    let keys: &[Seg] = if p.armed {
        &[
            ("ctrl+x", hx("#F08080"), true, None),
            (" again to delete   ", DIM, false, None),
            ("any key", FG, false, None),
            (" keeps it", DIM, false, None),
        ]
    } else {
        &[
            ("↑↓", FG, false, None),
            (" choose  ", DIM, false, None),
            ("⏎", FG, false, None),
            (" resume  ", DIM, false, None),
            ("^x^x", FG, false, None),
            (" delete  ", DIM, false, None),
            ("esc", FG, false, None),
            (" close", DIM, false, None),
        ]
    };
    let kw: i32 = keys.iter().map(|s| s.0.chars().count() as i32).sum();
    t.segs(t.cols - 3 - kw, y + 1, keys);
    t.put(2, y + 2, &"─".repeat((w - 2) as usize), FAINT, None, false);
    // The list, scrolled to keep the selection in view.
    let preview_h = 5;
    let list_y = y + 3;
    let list_h = h - 3 - 1 - preview_h - 1;
    let sep_y = list_y + list_h;
    if shown.is_empty() {
        let msg = if p.items.is_empty() {
            "No treks left in this workspace.".to_string()
        } else {
            format!("No treks match “{}”.", p.query)
        };
        t.put(5, list_y + 1, &msg, DIM, None, false);
    }
    let first = (p.sel as i32 - list_h + 1).max(0) as usize;
    for (row, &i) in shown.iter().skip(first).take(list_h as usize).enumerate() {
        let it = &p.items[i];
        let yy = list_y + row as i32;
        let on = first + row == p.sel;
        let danger = on && p.armed;
        if on {
            let tint = if danger {
                mix(NAVY, hx("#F08080"), 0.18)
            } else {
                mix(NAVY, TURQ, 0.16)
            };
            t.fill(2, yy, w - 2, 1, tint);
        }
        let turns = format!("{} turn{}", it.turns, if it.turns == 1 { "" } else { "s" });
        let right_w = 12 + 14;
        let title = fit(&it.title, t.cols - 3 - 16 - right_w - 2);
        let mark = if danger {
            ("✗ ", hx("#F08080"), true, None)
        } else if on {
            ("❯ ", TURQ, true, None)
        } else {
            ("  ", FAINT, false, None)
        };
        t.segs(
            3,
            yy,
            &[
                mark,
                (&format!("{:<9}  ", it.when), DIM, false, None),
                (&title, if on { WHITE } else { FG }, on, None),
            ],
        );
        t.rput(t.cols - 3 - 14, yy, &turns, DIM, None, false);
        let sc = if it.done {
            LEAF_L
        } else if it.status.starts_with('✗') {
            hx("#F08080")
        } else {
            TURQ
        };
        t.put(t.cols - 3 - 12, yy, &it.status, sc, None, false);
    }
    if shown.len() > list_h as usize {
        let more = format!("{} more ↓", shown.len() - first - list_h as usize);
        if first + (list_h as usize) < shown.len() {
            t.rput(t.cols - 3, sep_y - 1, &more, FAINT, None, false);
        }
    }
    // Preview of the selected trek.
    t.put(2, sep_y, &"─".repeat((w - 2) as usize), FAINT, None, false);
    let py = sep_y + 1;
    let Some(i) = shown.get(p.sel).copied() else {
        return;
    };
    let it = &p.items[i];
    sprites::mini(t, 4, py);
    let x = 15;
    let tw = t.cols - x - 3;
    if p.armed {
        t.segs(x, py, &[("Delete this trek?", hx("#F08080"), true, None)]);
        t.put(
            x,
            py + 1,
            &fit(
                &format!(
                    "“{}” and its log are removed from this machine. This can't be undone.",
                    it.title
                ),
                tw,
            ),
            FG,
            None,
            false,
        );
        t.put(
            x,
            py + 2,
            "Press ctrl+x again to delete, or any other key to keep it.",
            DIM,
            None,
            false,
        );
        return;
    }
    t.put(x, py, &fit(&it.title, tw), WHITE, None, true);
    if !it.last_reply.is_empty() {
        t.segs(
            x,
            py + 1,
            &[
                ("HAL  ", TURQ, true, None),
                (&fit(&it.last_reply, tw - 5), FG, false, None),
            ],
        );
    }
    let mut facts = vec![];
    if !it.started.is_empty() {
        facts.push(it.started.clone());
    }
    if !it.model.is_empty() {
        facts.push(it.model.clone());
    }
    facts.push(format!(
        "{} tool call{}",
        it.tool_calls,
        if it.tool_calls == 1 { "" } else { "s" }
    ));
    if it.cost_usd >= 0.005 {
        facts.push(format!("${:.2}", it.cost_usd));
    }
    t.put(x, py + 2, &fit(&facts.join("  ·  "), tw), DIM, None, false);
    let (next, nc) = if it.done {
        ("⏎ to pick up where it ended", DIM)
    } else {
        ("⏎ to resume — it didn't reach the summit", TURQ)
    };
    t.put(x, py + 3, next, nc, None, false);
}

/// Screen 02: home after boot.
pub fn home(h: &HomeView, rows: i32, frame: u32) -> Term {
    home_w(h, COLS, rows, frame)
}

pub fn home_w(h: &HomeView, cols: i32, rows: i32, frame: u32) -> Term {
    let mut t = Term::new(cols.min(COLS), rows);
    let rt = format!("open source · {VERSION}");
    t.boxed(
        1,
        1,
        t.cols - 2,
        15,
        BORDER,
        Some("HAL"),
        TURQ,
        Some(&rt),
        DIM,
        None,
    );
    if h.yeti && wide(&t) {
        sprites::draw(&mut t, 4, 2, Pose::Idle, frame);
    }
    let x0 = tx(&t);
    t.segs(x0, 3, &[("Namaste! I'm HAL.", WHITE, true, None)]);
    let intro = fit(
        "An open-source research agent that runs on your machine.",
        t.cols - x0 - 2,
    );
    t.put(x0, 4, &intro, DIM, None, false);
    let yeti_note = if h.yeti {
        "  (/yeti off for plain output)"
    } else {
        "  (/yeti on for the mascot)"
    };
    let rowsv = [
        ("member ", h.member.as_str(), h.member_note.as_str()),
        ("model  ", h.model.as_str(), h.model_note.as_str()),
        ("cwd    ", h.cwd.as_str(), ""),
        ("mode   ", h.mode.as_str(), "  (⇧tab to switch)"),
        ("yeti   ", if h.yeti { "on" } else { "off" }, yeti_note),
    ];
    for (i, (k, v, s)) in rowsv.iter().enumerate() {
        let room = t.cols - x0 - 2 - 7 - v.chars().count() as i32;
        let s = fit(s, room);
        t.segs(
            x0,
            6 + i as i32,
            &[
                (k, DIM, false, None),
                (v, TURQ, false, None),
                (&s, FAINT, false, None),
            ],
        );
    }
    t.put(3, 17, "Try", DIM, None, false);
    let mut x = 7;
    for (c, d) in [
        ("/plan", "prayer flags"),
        ("/summit", "parallel sherpas"),
        ("/chiya", "background jobs"),
        ("/pack", "compact context"),
    ] {
        let dd = format!(" {d}   ");
        x = t.segs(x, 17, &[(c, TURQ, true, None), (&dd, DIM, false, None)]);
    }
    t.segs(
        3,
        18,
        &[
            ("@", TURQ, true, None),
            (" attach a file   ", DIM, false, None),
            ("!", TURQ, true, None),
            (" run shell   ", DIM, false, None),
            ("?", TURQ, true, None),
            (" help", DIM, false, None),
        ],
    );
    t.put(3, 20, "Small Today, Limitless Tomorrow.", FG, None, false);
    t.put(36, 20, "·", FAINT, None, false);
    t.overlay(38, 20, "हाम्रो AI, राम्रो AI", TEAL);
    t.put(3, 22, "Your recent treks", WHITE, None, true);
    if !h.recent.is_empty() && h.trek_hint {
        t.segs(
            t.cols - 3 - 16,
            22,
            &[
                ("←", TURQ, true, None),
                (" all your treks", DIM, false, None),
            ],
        );
    }
    if h.recent.is_empty() {
        t.put(
            3,
            23,
            "No treks yet in this workspace. Ask HAL something to start one.",
            DIM,
            None,
            false,
        );
    }
    for (i, r) in h.recent.iter().take(3).enumerate() {
        let when = format!("{:<9}  ", r.when);
        let yy = 23 + i as i32;
        let title = fit(
            &r.title,
            t.cols - 3 - 16 - r.status.chars().count() as i32 - 2,
        );
        t.segs(
            3,
            yy,
            &[
                ("◆ ", FAINT, false, None),
                (&when, DIM, false, None),
                (&title, FG, false, None),
            ],
        );
        t.rput(
            t.cols - 3,
            yy,
            &r.status,
            if r.done { LEAF_L } else { TURQ },
            None,
            false,
        );
    }
    t.put(3, 27, "Team", WHITE, None, true);
    let skills = if h.skills.is_empty() {
        "none shared yet".to_string()
    } else {
        h.skills.join(" · ")
    };
    t.segs(
        3,
        28,
        &[
            ("◆ ", FAINT, false, None),
            ("shared skills  ", DIM, false, None),
            (&skills, TURQ, false, None),
        ],
    );
    let conn = if h.connected.is_empty() {
        "nothing connected".to_string()
    } else {
        h.connected.join(" · ")
    };
    let conn = fit(&conn, t.cols - 3 - 17 - 1);
    t.segs(
        3,
        29,
        &[
            ("◆ ", FAINT, false, None),
            ("connected      ", DIM, false, None),
            (&conn, FG, false, None),
        ],
    );
    t.put(
        3,
        31,
        "Sessions stay on this machine unless you sync them to your org.",
        FAINT,
        None,
        false,
    );
    let py = rows - 5;
    if let Some(p) = &h.picker {
        draw_trek_picker(&mut t, 16, py - 16, p);
    }
    if h.input.is_empty() {
        kit::prompt_box(
            &mut t,
            py,
            "Ask HAL to build, fix or explain something…",
            true,
            true,
        );
    } else {
        kit::prompt_input(&mut t, py, &h.input, h.input_cursor);
    }
    t.put(
        3,
        rows - 2,
        "⏎ send   ⇧⏎ newline   / commands   @ files   esc interrupt",
        FAINT,
        None,
        false,
    );
    let model = format!("  ·  {}", h.model);
    let pct = (h.ctx * 100.0).round_ties_even() as i64;
    let right = format!("ctx {} {pct}%   ◆ {} ", ctx_bar(h.ctx), h.badge);
    kit::status(
        &mut t,
        rows - 1,
        &[
            ("◆ ", TURQ, false),
            (&h.mode_label, FG, false),
            (&model, DIM, false),
        ],
        &right,
    );
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_matches_python_regex() {
        assert_eq!(
            py_tokens(r#"  text = f("NFC", x_1)"#),
            vec![
                "  ", "text", " ", "=", " ", "f", "(", "\"NFC\"", ",", " ", "x_1", ")"
            ]
        );
        // An unclosed quote is a lone punctuation token.
        assert_eq!(py_tokens("a\"b"), vec!["a", "\"", "b"]);
        assert_eq!(thousands(6371), "6,371");
        assert_eq!(ctx_bar(0.18), "▰▰▱▱▱▱▱▱▱▱");
    }
}
