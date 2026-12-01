//! Screen 01: the boot sequence. The mark builds outward from the inner
//! diamond while spinning one full turn, the wordmark types in, the subtitle
//! appears, and the loader fills (reference screens.boot_frame).

use crate::kit::COLS;
use crate::logo3d::Logo3D;
use crate::pyrand::PyRandom;
use crate::term::*;

const WORD: &str = include_str!("../../assets/wordmark.txt");

/// Total length of the intro, seconds.
pub const BOOT_SECS: f64 = 1.6;

fn ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn stars(t: &mut Term, rows: i32, phase: i64) {
    let mut rnd = PyRandom::new(7);
    for _ in 0..70 {
        let x = rnd.randrange(COLS as u32) as i32;
        let y = rnd.randrange(rows as u32) as i32;
        let k = (rnd.random() + phase as f64 * 0.13).rem_euclid(1.0);
        let ch = if k < 0.6 {
            "·"
        } else if k < 0.85 {
            "."
        } else {
            "✦"
        };
        t.put(x, y, ch, if k < 0.6 { FAINT } else { DIM }, None, false);
    }
}

fn wordmark(t: &mut Term, y: i32, upto: f64) {
    let lines: Vec<Vec<char>> = WORD.lines().map(|l| l.chars().collect()).collect();
    let w = lines[0].len() as i32;
    let x0 = (COLS - w) / 2;
    let n = (w as f64 * upto) as i32;
    for (r, line) in lines.iter().enumerate() {
        for (c, &ch) in line.iter().take(n.max(0) as usize).enumerate() {
            if ch != ' ' {
                let col = mix(TURQ, BLUE, c as f64 / w as f64);
                t.put(
                    x0 + c as i32,
                    y + r as i32,
                    &ch.to_string(),
                    col,
                    None,
                    false,
                );
            }
        }
        if n < w {
            t.put(x0 + n, y + r as i32, "▌", WHITE, None, false);
        }
    }
}

/// The boot screen `tt` seconds after launch (0 → 1.6). `model` appears in
/// the loader messages.
pub fn boot_frame(tt: f64, model: &str) -> Term {
    let rows = 42;
    let mut t = Term::with_bg(COLS, rows, SBG);
    stars(&mut t, rows, (tt * 20.0) as i64);
    let spin = ease_out(tt / 1.0);
    let ay = -2.0 * std::f64::consts::PI * (1.0 - spin);
    let reveal = 0.05 + 3.6 * ease_out(tt / 0.8);
    let depth = 0.16 * (1.0 - spin);
    let cells = Logo3D::shared().render(
        t.cols,
        28,
        ay,
        0.0,
        depth,
        if reveal < 3.6 { Some(reveal) } else { None },
        Some(88.0),
        Some(13.5),
    );
    for c in cells {
        t.put(c.x, c.y, &c.ch.to_string(), c.col, None, false);
    }
    if tt >= 0.95 {
        wordmark(&mut t, 26, ((tt - 0.95) / 0.3).min(1.0));
    }
    if tt >= 1.25 {
        let sub = "A G E N T I C   H A R N E S S   ·   I N T E R N A L";
        t.put(
            (COLS - sub.chars().count() as i32) / 2,
            37,
            sub,
            DIM,
            None,
            false,
        );
    }
    let p = (tt / BOOT_SECS).min(1.0);
    let msgs = [
        "verifying HAL membership".to_string(),
        format!("loading {model}"),
        "warming the chiya".to_string(),
        "ready".to_string(),
    ];
    let msg = &msgs[3.min((p * 3.999) as usize)];
    let bw = 40;
    let x0 = (COLS - bw) / 2;
    let filled = (bw as f64 * p) as i32;
    t.put(x0, 39, &"━".repeat(filled as usize), TURQ, None, false);
    t.put(
        x0 + filled,
        39,
        &"━".repeat((bw - filled) as usize),
        FAINT,
        None,
        false,
    );
    let m = format!(
        "{}{msg}{}",
        if p >= 1.0 { "◆ " } else { "◇ " },
        if p >= 1.0 { "" } else { "…" }
    );
    let mn = m.chars().count() as i32;
    t.put(
        (COLS - mn) / 2,
        40,
        &m,
        if p >= 1.0 { TURQ } else { DIM },
        None,
        false,
    );
    t.rput(COLS - 1, 40, &format!("{tt:.2}s"), FAINT, None, false);
    t
}
