//! The yeti (findings/10 §F, screen 33): a 12×12-pixel sprite drawn with
//! half-blocks as 12×6 cells. Brand at the edges only: the welcome banner and
//! the rail, never prompts or errors.
//!
//! Tiers (detected once; override with HAL_GRAPHICS=truecolor|256|none):
//! truecolor half-blocks, 256-colour half-blocks, or nothing.
//! Motion: only the Working pose animates (a 1-pixel bob at ~2.5 Hz), and
//! not at all with HAL_REDUCED_MOTION.

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

pub const CELLS_W: u16 = 12;
pub const CELLS_H: u16 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pose {
    Idle,
    /// Animated while the agent works; the value is the animation tick.
    Working(u64),
    /// Waiting for the human (an approval is open).
    Waiting,
    /// The task finished: arms up, once.
    Summit,
    /// The turn ended in an error, refusal or budget stop.
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    TrueColor,
    Ansi256,
    Off,
}

pub fn detect() -> Tier {
    match std::env::var("HAL_GRAPHICS").as_deref() {
        Ok("none" | "off" | "ascii") => return Tier::Off,
        Ok("256") => return Tier::Ansi256,
        Ok("truecolor" | "24bit") => return Tier::TrueColor,
        _ => {}
    }
    let ct = std::env::var("COLORTERM").unwrap_or_default();
    if ct.contains("truecolor") || ct.contains("24bit") {
        return Tier::TrueColor;
    }
    let term = std::env::var("TERM").unwrap_or_default();
    if term.contains("256color") || term.contains("kitty") || term.contains("alacritty") {
        Tier::Ansi256
    } else if term.is_empty() || term == "dumb" || term == "linux" {
        Tier::Off
    } else {
        Tier::Ansi256
    }
}

// Pixel legend. '.' is transparent (the terminal background shows through).
fn rgb(c: char) -> Option<(u8, u8, u8)> {
    Some(match c {
        'W' => (238, 243, 248), // fur
        'S' => (170, 190, 214), // fur in shadow
        'F' => (96, 126, 160),  // face
        'E' => (16, 24, 38),    // eyes
        'M' => (48, 58, 80),    // mouth
        'P' => (236, 132, 150), // cheeks
        'B' => (64, 207, 222),  // HAL turquoise (sweat drop, flag)
        'R' => (16, 110, 253),  // HAL blue (flag pole)
        _ => return None,
    })
}

const IDLE: [&str; 12] = [
    "...WWWWWW...",
    "..WWWWWWWW..",
    ".WWWFFFFWWW.",
    ".WWFFFFFFWW.",
    ".WWFEFFEFWW.",
    ".WWPFFFFPWW.",
    "..WWFMMFWW..",
    ".SWWWWWWWWS.",
    "SWWWWWWWWWWS",
    "SWSWWWWWWSWS",
    "..WWW..WWW..",
    ".SSSS..SSSS.",
];

const WAITING: [&str; 12] = [
    "...WWWWWW...",
    "..WWWWWWWW..",
    ".WWWFFFFWWW.",
    ".WWFFFFFFWW.",
    ".WWFFEFFEWW.",
    ".WWPFFFFPWW.",
    "..WWFFMFWW..",
    ".SWWWWWWWWS.",
    "SWWWWWWWWWWS",
    "SWSWWWWWWSWS",
    "..WWW..WWW..",
    ".SSSS..SSSS.",
];

const SUMMIT: [&str; 12] = [
    "R..WWWWWW...",
    "RBBWWWWWWW..",
    "RWWWFFFFWWWS",
    "RWWFFFFFFWWS",
    ".WWFEFFEFWW.",
    ".WWPFFFFPWW.",
    "..WWMMMMWW..",
    "..WWWWWWWW..",
    "..WWWWWWWW..",
    "..WSWWWWSW..",
    "..WWW..WWW..",
    ".SSSS..SSSS.",
];

const ERROR: [&str; 12] = [
    "...WWWWWW...",
    "..WWWWWWWWB.",
    ".WWWFFFFWWWB",
    ".WWFFFFFFWW.",
    ".WWFMFFMFWW.",
    ".WWFFFFFFWW.",
    "..WWFMMFWW..",
    ".SWWWWWWWWS.",
    "SWWWWWWWWWWS",
    "SWSWWWWWWSWS",
    "..WWW..WWW..",
    ".SSSS..SSSS.",
];

fn pixels(pose: Pose) -> Vec<String> {
    let base: &[&str; 12] = match pose {
        Pose::Idle | Pose::Working(_) => &IDLE,
        Pose::Waiting => &WAITING,
        Pose::Summit => &SUMMIT,
        Pose::Error => &ERROR,
    };
    let mut rows: Vec<String> = base.iter().map(|s| s.to_string()).collect();
    if let Pose::Working(t) = pose {
        // Bob: every other beat the whole yeti rises one pixel, and it blinks
        // now and then.
        if (t / 4) % 2 == 1 {
            rows.remove(0);
            rows.push("............".into());
        }
        if t % 40 >= 38 {
            for r in rows.iter_mut() {
                *r = r.replace('E', "F");
            }
        }
    }
    rows
}

fn color(c: (u8, u8, u8), tier: Tier) -> Color {
    match tier {
        Tier::TrueColor => Color::Rgb(c.0, c.1, c.2),
        _ => Color::Indexed(xterm256(c)),
    }
}

/// Nearest xterm-256 colour: the 6×6×6 cube, or the grey ramp for greys.
pub fn xterm256((r, g, b): (u8, u8, u8)) -> u8 {
    let (ri, gi, bi) = (r as i32, g as i32, b as i32);
    if (ri - gi).abs() < 10 && (gi - bi).abs() < 10 {
        let avg = (ri + gi + bi) / 3;
        if avg < 8 {
            return 16;
        }
        if avg > 238 {
            return 231;
        }
        return (232 + (avg - 8) / 10) as u8;
    }
    let q = |v: i32| ((v as f32 / 255.0) * 5.0).round() as u8;
    16 + 36 * q(ri) + 6 * q(gi) + q(bi)
}

/// The sprite as `CELLS_H` lines of `CELLS_W` cells, or nothing when off.
pub fn lines(pose: Pose, tier: Tier) -> Vec<Line<'static>> {
    if tier == Tier::Off {
        return vec![];
    }
    let px = pixels(pose);
    let grid: Vec<Vec<char>> = px.iter().map(|r| r.chars().collect()).collect();
    (0..CELLS_H as usize)
        .map(|row| {
            let top = &grid[row * 2];
            let bot = &grid[row * 2 + 1];
            let spans: Vec<Span<'static>> = (0..CELLS_W as usize)
                .map(|c| match (rgb(top[c]), rgb(bot[c])) {
                    (None, None) => Span::raw(" "),
                    (Some(t), None) => Span::styled("▀", Style::default().fg(color(t, tier))),
                    (None, Some(b)) => Span::styled("▄", Style::default().fg(color(b, tier))),
                    (Some(t), Some(b)) if t == b => {
                        Span::styled("█", Style::default().fg(color(t, tier)))
                    }
                    (Some(t), Some(b)) => {
                        Span::styled("▀", Style::default().fg(color(t, tier)).bg(color(b, tier)))
                    }
                })
                .collect();
            Line::from(spans)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pose_is_a_full_grid() {
        for p in [
            Pose::Idle,
            Pose::Working(0),
            Pose::Working(4),
            Pose::Working(39),
            Pose::Waiting,
            Pose::Summit,
            Pose::Error,
        ] {
            let px = pixels(p);
            assert_eq!(px.len(), 12, "{p:?}");
            assert!(px.iter().all(|r| r.chars().count() == 12), "{p:?}: {px:?}");
            assert!(
                px.iter()
                    .flat_map(|r| r.chars())
                    .all(|c| c == '.' || rgb(c).is_some()),
                "{p:?}"
            );
            let l = lines(p, Tier::TrueColor);
            assert_eq!(l.len(), 6);
            assert!(l.iter().all(|l| l.width() == 12));
        }
        assert!(lines(Pose::Idle, Tier::Off).is_empty());
    }

    #[test]
    fn working_bobs_and_idle_does_not() {
        assert_ne!(pixels(Pose::Working(0)), pixels(Pose::Working(4)));
        assert_eq!(pixels(Pose::Idle), IDLE.map(String::from).to_vec());
    }

    #[test]
    fn grey_maps_to_the_grey_ramp() {
        assert_eq!(xterm256((0, 0, 0)), 16);
        assert_eq!(xterm256((255, 255, 255)), 231);
        assert!((232..=255).contains(&xterm256((128, 128, 128))));
        assert_eq!(xterm256((255, 0, 0)), 196);
    }
}
