//! Runtime theme: dark or light, plus an accent colour.
//!
//! Screens keep drawing in the reference palette (dark navy, turquoise), so
//! the reference tests still pin every cell. The theme is one pure colour map
//! applied where the grid meets the terminal (`hal-tui`'s `draw::blit`):
//! - **accent:** colours in the brand turquoise→blue family are rotated to
//!   the accent's hue, so gradients keep their shape;
//! - **light:** neutrals (backgrounds, text, borders) flip lightness, and
//!   saturated colours darken so they read on a light background. Each cell
//!   is then checked: if its text would read worse than in the dark theme,
//!   the text's lightness is flipped back (`Theme::cell`).
//!
//! The default (dark + turquoise) is the identity, byte for byte.

use crate::term::{Rgb, TURQ};
use std::sync::RwLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shade {
    #[default]
    Dark,
    Light,
}

impl Shade {
    pub fn parse(s: &str) -> Option<Shade> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Shade::Dark),
            "light" => Some(Shade::Light),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Shade::Dark => "dark",
            Shade::Light => "light",
        }
    }
}

/// The accent presets offered at first boot. Any `#RRGGBB` works too.
pub const ACCENTS: [(&str, Rgb); 6] = [
    ("turquoise", TURQ),
    ("blue", Rgb(0x4C, 0x8D, 0xFF)),
    ("violet", Rgb(0x9B, 0x6B, 0xF2)),
    ("green", Rgb(0x4F, 0xBF, 0x7A)),
    ("amber", Rgb(0xF2, 0xA9, 0x3B)),
    ("rose", Rgb(0xF0, 0x62, 0x92)),
];

/// `"violet"` or `"#9B6BF2"` → the colour.
pub fn parse_accent(s: &str) -> Option<Rgb> {
    let s = s.trim();
    if let Some((_, c)) = ACCENTS.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
        return Some(*c);
    }
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// A preset's name, else `#RRGGBB`.
pub fn accent_label(c: Rgb) -> String {
    ACCENTS
        .iter()
        .find(|(_, a)| *a == c)
        .map(|(n, _)| n.to_string())
        .unwrap_or_else(|| c.hex())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub shade: Shade,
    pub accent: Rgb,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            shade: Shade::Dark,
            accent: TURQ,
        }
    }
}

static CURRENT: RwLock<Theme> = RwLock::new(Theme {
    shade: Shade::Dark,
    accent: TURQ,
});

/// Make `t` the theme every frame is drawn with from now on.
pub fn set(t: Theme) {
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = t;
}

pub fn current() -> Theme {
    *CURRENT.read().unwrap_or_else(|e| e.into_inner())
}

impl Theme {
    pub fn is_identity(&self) -> bool {
        *self == Theme::default()
    }

    /// Map one colour, with no knowledge of what it sits on.
    pub fn color(&self, c: Rgb) -> Rgb {
        if self.is_identity() {
            return c;
        }
        let (mut h, mut s, mut l) = hsl(c);
        if self.accent != TURQ
            && s > 0.3
            && (0.22..0.75).contains(&l)
            && (160.0..=240.0).contains(&h)
        {
            let (ah, asat, _) = hsl(self.accent);
            let (th, tsat, _) = hsl(TURQ);
            h = (h + ah - th).rem_euclid(360.0);
            s = (s * asat / tsat).clamp(0.0, 1.0);
        }
        if self.shade == Shade::Light {
            if s < 0.35 || !(0.3..=0.82).contains(&l) {
                l = 1.0 - l;
                s *= if l > 0.8 { 0.35 } else { 0.7 };
            } else {
                l = (l * 0.7).min(0.40);
            }
        }
        from_hsl(h, s, l)
    }

    /// Pixel art: the accent applies, dark/light doesn't.
    pub fn art(&self, c: Rgb) -> Rgb {
        Theme {
            shade: Shade::Dark,
            accent: self.accent,
        }
        .color(c)
    }

    /// The colours to draw a grid cell with, by its `Ink`. `page` is the
    /// grid's background (used when the cell has none of its own).
    pub fn ink(&self, ink: crate::term::Ink, fg: Rgb, bg: Option<Rgb>, page: Rgb) -> (Rgb, Rgb) {
        use crate::term::Ink;
        match ink {
            Ink::Themed => self.cell(fg, bg.unwrap_or(page)),
            Ink::Art => (
                self.art(fg),
                bg.map(|b| self.art(b)).unwrap_or_else(|| self.color(page)),
            ),
            Ink::Exact => (fg, bg.unwrap_or_else(|| self.color(page))),
        }
    }

    /// Map a cell's text and background together. If the mapped text reads
    /// worse than it did in the reference theme (capped at WCAG 4.5:1), its
    /// lightness is nudged, keeping its hue, until it reads as well again:
    /// e.g. white text on a turquoise badge stays light on dark teal, and a
    /// sprite's two half-block colours stay apart after an accent rotation.
    pub fn cell(&self, fg: Rgb, bg: Rgb) -> (Rgb, Rgb) {
        if self.is_identity() {
            return (fg, bg);
        }
        let (f, b) = (self.color(fg), self.color(bg));
        let want = contrast(fg, bg).min(4.5);
        if contrast(f, b) + 0.05 >= want {
            return (f, b);
        }
        let (h, s, l) = hsl(f);
        let mut best = f;
        for step in 1..=25 {
            for dir in [1.0, -1.0] {
                let l2 = l + dir * 0.04 * step as f64;
                if !(0.0..=1.0).contains(&l2) {
                    continue;
                }
                let c = from_hsl(h, s, l2);
                if contrast(c, b) + 0.05 >= want {
                    return (c, b);
                }
                if contrast(c, b) > contrast(best, b) {
                    best = c;
                }
            }
        }
        (best, b)
    }
}

/// `Theme::ink` with a cache: a frame has a few hundred distinct colour
/// pairs but thousands of cells, and the legibility search isn't free.
pub struct Mapper {
    theme: Theme,
    cache: std::collections::HashMap<InkKey, (Rgb, Rgb)>,
}

/// (ink, fg, cell bg, page bg).
type InkKey = (crate::term::Ink, Rgb, Option<Rgb>, Rgb);

impl Mapper {
    pub fn new(theme: Theme) -> Self {
        Mapper {
            theme,
            cache: Default::default(),
        }
    }

    pub fn theme(&self) -> Theme {
        self.theme
    }

    pub fn ink(
        &mut self,
        ink: crate::term::Ink,
        fg: Rgb,
        bg: Option<Rgb>,
        page: Rgb,
    ) -> (Rgb, Rgb) {
        if self.theme.is_identity() {
            return (fg, bg.unwrap_or(page));
        }
        let th = self.theme;
        *self
            .cache
            .entry((ink, fg, bg, page))
            .or_insert_with(|| th.ink(ink, fg, bg, page))
    }

    pub fn color(&mut self, c: Rgb) -> Rgb {
        self.ink(crate::term::Ink::Themed, c, Some(c), c).1
    }
}

/// WCAG 2 contrast ratio (1 → 21).
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    fn lum(Rgb(r, g, b): Rgb) -> f64 {
        let ch = |v: u8| {
            let c = v as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
    }
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn hsl(Rgb(r, g, b): Rgb) -> (f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let l = (mx + mn) / 2.0;
    let d = mx - mn;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if mx == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s.clamp(0.0, 1.0), l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let v = |t: f64| ((t + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb(v(r), v(g), v(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::{BG, BLUE, DIM, FG, PANEL, WHITE};

    fn light(accent: Rgb) -> Theme {
        Theme {
            shade: Shade::Light,
            accent,
        }
    }

    #[test]
    fn default_is_identity() {
        let t = Theme::default();
        for c in [BG, FG, TURQ, BLUE, DIM, Rgb(1, 2, 3)] {
            assert_eq!(t.color(c), c);
            assert_eq!(t.cell(c, BG), (c, BG));
        }
    }

    #[test]
    fn light_background_is_light_and_text_reads() {
        let t = light(TURQ);
        let (fg, bg) = t.cell(FG, BG);
        assert!(hsl(bg).2 > 0.85, "bg {}", bg.hex());
        assert!(contrast(fg, bg) >= 7.0, "{} on {}", fg.hex(), bg.hex());
        let (dim, _) = t.cell(DIM, BG);
        assert!(contrast(dim, bg) >= 3.0);
        let (acc, _) = t.cell(TURQ, BG);
        assert!(contrast(acc, bg) >= 3.0, "accent {}", acc.hex());
        assert!(hsl(t.color(PANEL)).2 > 0.8);
    }

    #[test]
    fn accent_rotates_the_brand_family() {
        for (name, a) in ACCENTS {
            let t = Theme {
                shade: Shade::Dark,
                accent: a,
            };
            let got = hsl(t.color(TURQ)).0;
            let want = hsl(a).0;
            let d = (got - want).abs().min(360.0 - (got - want).abs());
            assert!(d < 3.0, "{name}: hue {got} vs {want}");
            // Backgrounds and neutrals keep their colour.
            assert_eq!(t.color(BG), BG);
        }
    }

    #[test]
    fn badge_text_stays_legible() {
        let t = light(TURQ);
        let (f, b) = t.cell(WHITE, TURQ);
        assert!(contrast(f, b) >= 3.0, "{} on {}", f.hex(), b.hex());
    }

    #[test]
    fn accent_parsing() {
        assert_eq!(parse_accent("Violet"), Some(ACCENTS[2].1));
        assert_eq!(parse_accent("#40cfde"), Some(TURQ));
        assert_eq!(parse_accent("#40cfd"), None);
        assert_eq!(parse_accent("mauve"), None);
        assert_eq!(accent_label(TURQ), "turquoise");
        assert_eq!(accent_label(Rgb(1, 2, 3)), "#010203");
    }
}
