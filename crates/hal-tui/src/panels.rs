//! Live screens for slash commands (`/skills`, `/settings`, `/commons`,
//! `/mcp`, `/chiya`, `/admin`): the CLI fills a [`Panel`] with real data
//! ([`PanelSource`]); this draws it and scrolls it. Nothing here is sample
//! data: what a panel can't know, it says.

use async_trait::async_trait;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hal_ui::kit::{BAD, OK, WARN};
use hal_ui::screens::core;
use hal_ui::term::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Strong,
    Dim,
    Accent,
    Good,
    Warn,
    Bad,
}

impl Tone {
    fn color(self) -> Rgb {
        match self {
            Tone::Normal => FG,
            Tone::Strong => WHITE,
            Tone::Dim => DIM,
            Tone::Accent => TURQ,
            Tone::Good => OK,
            Tone::Warn => WARN,
            Tone::Bad => BAD,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub tone: Tone,
}

pub fn cell(text: impl Into<String>, tone: Tone) -> Cell {
    Cell {
        text: text.into(),
        tone,
    }
}

/// A heading, an optional note, and a table (or just lines: one column).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Section {
    pub heading: String,
    pub note: String,
    pub cols: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// Shown when there are no rows.
    pub empty: String,
}

impl Section {
    pub fn new(heading: impl Into<String>) -> Self {
        Self {
            heading: heading.into(),
            ..Default::default()
        }
    }
    pub fn note(mut self, n: impl Into<String>) -> Self {
        self.note = n.into();
        self
    }
    pub fn cols(mut self, c: &[&str]) -> Self {
        self.cols = c.iter().map(|s| s.to_string()).collect();
        self
    }
    pub fn empty(mut self, e: impl Into<String>) -> Self {
        self.empty = e.into();
        self
    }
    pub fn row(mut self, r: Vec<Cell>) -> Self {
        self.rows.push(r);
        self
    }
    /// A two-column "key  value" row.
    pub fn kv(self, k: &str, v: impl Into<String>, tone: Tone) -> Self {
        self.row(vec![cell(k, Tone::Dim), cell(v, tone)])
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Panel {
    pub title: String,
    pub subtitle: String,
    pub sections: Vec<Section>,
    /// Commands that act on what's shown: (command, what it does).
    pub hints: Vec<(String, String)>,
}

#[async_trait]
pub trait PanelSource: Send + Sync {
    /// Whether `/name` is a live panel.
    fn has(&self, name: &str) -> bool;
    async fn panel(&self, name: &str, arg: Option<String>) -> Panel;
}

/// An open panel: None while loading.
#[derive(Debug, Clone)]
pub struct View {
    pub name: String,
    pub panel: Option<Panel>,
    pub scroll: i32,
}

/// One drawn line: segments at columns.
type Line = Vec<(i32, String, Rgb, bool)>;

impl View {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            panel: None,
            scroll: 0,
        }
    }

    /// Returns true when the panel should close.
    pub fn on_key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc | KeyCode::Char('q') => return true,
            KeyCode::Char('c') if ctrl => return true,
            KeyCode::Up | KeyCode::Char('k') => self.scroll -= 1,
            KeyCode::Down | KeyCode::Char('j') => self.scroll += 1,
            KeyCode::PageUp => self.scroll -= 10,
            KeyCode::PageDown | KeyCode::Char(' ') => self.scroll += 10,
            KeyCode::Home | KeyCode::Char('g') => self.scroll = 0,
            KeyCode::End | KeyCode::Char('G') => self.scroll = i32::MAX / 2,
            _ => {}
        }
        self.scroll = self.scroll.max(0);
        false
    }

    fn lines(p: &Panel, w: i32) -> Vec<Line> {
        let mut out: Vec<Line> = vec![];
        for s in &p.sections {
            if !out.is_empty() {
                out.push(vec![]);
            }
            out.push(vec![(0, s.heading.clone(), TURQ, true)]);
            if !s.note.is_empty() {
                for l in wrap(&s.note, w) {
                    out.push(vec![(0, l, DIM, false)]);
                }
            }
            if s.rows.is_empty() {
                if !s.empty.is_empty() {
                    for l in wrap(&s.empty, w - 2) {
                        out.push(vec![(2, l, DIM, false)]);
                    }
                }
                continue;
            }
            let n = s
                .rows
                .iter()
                .map(Vec::len)
                .max()
                .unwrap_or(0)
                .max(s.cols.len());
            // Column widths: content width, the last column takes the rest.
            let mut widths = vec![0i32; n];
            for (i, c) in s.cols.iter().enumerate() {
                widths[i] = widths[i].max(c.chars().count() as i32);
            }
            for r in &s.rows {
                for (i, c) in r.iter().enumerate() {
                    widths[i] = widths[i].max(c.text.chars().count() as i32);
                }
            }
            let cap = (w / n.max(1) as i32).max(12);
            let mut xs = vec![2i32; n];
            for i in 1..n {
                let prev = if i < n {
                    widths[i - 1].min(cap.max(24))
                } else {
                    0
                };
                xs[i] = xs[i - 1] + prev + 3;
            }
            let width_of = |i: usize| -> i32 {
                if i + 1 == n {
                    w - xs[i]
                } else {
                    xs[i + 1] - xs[i] - 2
                }
            };
            if !s.cols.is_empty() {
                out.push(
                    s.cols
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (xs[i], core::fit(c, width_of(i)), DIM, false))
                        .collect(),
                );
            }
            for r in &s.rows {
                out.push(
                    r.iter()
                        .enumerate()
                        .filter(|(_, c)| !c.text.is_empty())
                        .map(|(i, c)| {
                            (
                                xs[i],
                                core::fit(&c.text, width_of(i).max(1)),
                                c.tone.color(),
                                c.tone == Tone::Strong,
                            )
                        })
                        .collect(),
                );
            }
        }
        if !p.hints.is_empty() {
            out.push(vec![]);
            out.push(vec![(0, "do more".into(), TURQ, true)]);
            let kw = p
                .hints
                .iter()
                .map(|(k, _)| k.chars().count() as i32)
                .max()
                .unwrap_or(0)
                .min(w / 2);
            for (k, v) in &p.hints {
                out.push(vec![
                    (2, core::fit(k, kw), FG, false),
                    (kw + 5, core::fit(v, w - kw - 5), DIM, false),
                ]);
            }
        }
        out
    }

    pub fn draw(&self, t: &mut Term) {
        let (cols, rows) = (t.cols, t.rows);
        let w = (cols - 4).min(120);
        let x = (cols - w) / 2;
        t.cover(0, 0, cols, rows);
        let blank = " ".repeat(cols as usize);
        for y in 0..rows {
            t.put(0, y, &blank, FG, Some(BG), false);
        }
        let title = format!("/{}", self.name);
        let mut tx = t.put(x, 1, &title, WHITE, None, true) + 2;
        if let Some(p) = &self.panel {
            if !p.title.is_empty() {
                tx = t.put(tx, 1, &p.title, TURQ, None, true) + 2;
            }
            t.put(tx, 1, &core::fit(&p.subtitle, x + w - tx), DIM, None, false);
        }
        t.hline(x, 2, w, BORDER, '─');
        let body_top = 3;
        let body_h = rows - body_top - 2;
        match &self.panel {
            None => {
                t.put(x, body_top + 1, "loading…", DIM, None, false);
            }
            Some(p) => {
                let lines = Self::lines(p, w);
                let max = (lines.len() as i32 - body_h).max(0);
                let top = self.scroll.min(max);
                for (i, l) in lines
                    .iter()
                    .skip(top as usize)
                    .take(body_h as usize)
                    .enumerate()
                {
                    for (cx, s, c, b) in l {
                        t.put(x + cx, body_top + i as i32, s, *c, None, *b);
                    }
                }
                if max > 0 {
                    t.rput(
                        x + w,
                        rows - 2,
                        &format!(
                            "{}–{} of {}",
                            top + 1,
                            (top + body_h).min(lines.len() as i32),
                            lines.len()
                        ),
                        DIM,
                        None,
                        false,
                    );
                }
            }
        }
        t.hline(x, rows - 2, w - 14, BORDER, '─');
        t.put(
            x,
            rows - 1,
            "esc back · ↑↓ pgup pgdn scroll",
            DIM,
            None,
            false,
        );
    }
}

fn wrap(s: &str, w: i32) -> Vec<String> {
    let w = w.max(10) as usize;
    let mut out = vec![];
    for para in s.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > w {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Panel {
        Panel {
            title: "skills".into(),
            subtitle: "3 loaded".into(),
            sections: vec![
                Section::new("Loaded")
                    .cols(&["skill", "scope", "what it does"])
                    .row(vec![
                        cell("review", Tone::Strong),
                        cell("built in", Tone::Accent),
                        cell("look at a diff for bugs", Tone::Normal),
                    ]),
                Section::new("Problems").empty("none"),
            ],
            hints: vec![("hal skills show NAME".into(), "read one".into())],
        }
    }

    #[test]
    fn draws_tables_empty_notes_and_hints() {
        let mut v = View::new("skills");
        let mut t = Term::new(100, 24);
        v.draw(&mut t);
        assert!(t.row_text(4).contains("loading"));
        v.panel = Some(sample());
        let mut t = Term::new(100, 24);
        v.draw(&mut t);
        let all: String = (0..24).map(|y| t.row_text(y) + "\n").collect();
        for want in [
            "/skills",
            "3 loaded",
            "skill",
            "review",
            "built in",
            "look at a diff",
            "Problems",
            "none",
            "hal skills show NAME",
            "esc back",
        ] {
            assert!(all.contains(want), "missing {want}:\n{all}");
        }
    }

    #[test]
    fn scrolls_within_bounds_and_closes() {
        let mut p = sample();
        for i in 0..60 {
            p.sections[0]
                .rows
                .push(vec![cell(format!("s{i}"), Tone::Normal)]);
        }
        let mut v = View::new("skills");
        v.panel = Some(p);
        let key = |c| KeyEvent::new(c, KeyModifiers::NONE);
        assert!(!v.on_key(key(KeyCode::PageDown)));
        let mut t = Term::new(100, 24);
        v.draw(&mut t);
        assert!(!t.row_text(3).contains("Loaded"));
        v.on_key(key(KeyCode::End));
        let mut t = Term::new(100, 24);
        v.draw(&mut t);
        let all: String = (0..24).map(|y| t.row_text(y)).collect();
        assert!(all.contains("hal skills show NAME"), "{all}");
        assert!(v.on_key(key(KeyCode::Esc)));
    }
}
