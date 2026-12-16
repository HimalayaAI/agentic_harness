//! The model picker (`/model`): search, Recent, Favorites, then every
//! model grouped by provider; ctrl+f stars a model, ctrl+a connects a new
//! provider (name, kind, base URL, API key) without leaving the session.
//!
//! The TUI doesn't know where models come from: the `hal` binary implements
//! [`ModelSource`] (built-in Claude and local, plus the plan's `hal eco`
//! model servers, each only if the org role allows it).

use async_trait::async_trait;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hal_providers::Provider;
use hal_ui::screens::core;
use hal_ui::term::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// One model choice: a provider name and a model id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prefs {
    #[serde(default)]
    pub recent: Vec<Pick>,
    #[serde(default)]
    pub favorites: Vec<Pick>,
}

impl Prefs {
    pub fn used(&mut self, p: &Pick) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.clone());
        self.recent.truncate(5);
    }
    pub fn toggle_favorite(&mut self, p: &Pick) {
        if let Some(i) = self.favorites.iter().position(|f| f == p) {
            self.favorites.remove(i);
        } else {
            self.favorites.push(p.clone());
        }
    }
}

/// A provider and its models (or why they couldn't be listed).
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub provider: String,
    /// e.g. "Ollama (local)" or "tarka · openai".
    pub label: String,
    pub models: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProvider {
    pub name: String,
    /// openai | anthropic | ollama
    pub kind: String,
    pub url: String,
    pub key: String,
}

pub const KINDS: [&str; 3] = ["openai", "anthropic", "ollama"];

#[async_trait]
pub trait ModelSource: Send + Sync {
    async fn groups(&self) -> Vec<Group>;
    async fn connect(&self, pick: &Pick) -> Result<(Arc<dyn Provider>, String), String>;
    /// Connect a new provider; returns its name.
    async fn add(&self, p: NewProvider) -> Result<String, String>;
    /// Whether this person may add providers (org role).
    fn can_add(&self) -> bool;
    fn prefs(&self) -> Prefs;
    fn save_prefs(&self, p: &Prefs);
}

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Header(String),
    Item {
        pick: Pick,
        provider_label: String,
        fav: bool,
        current: bool,
    },
    Note(String),
}

#[derive(Debug, Clone, Default)]
pub struct Form {
    pub field: usize,
    pub name: String,
    pub kind: usize,
    pub url: String,
    pub key: String,
    pub error: Option<String>,
    pub busy: bool,
}

#[derive(Debug, PartialEq)]
pub enum PickerAction {
    None,
    Close,
    Choose(Pick),
    Add(NewProvider),
    SavePrefs,
}

#[derive(Debug, Clone, Default)]
pub struct Picker {
    pub query: String,
    pub sel: usize,
    /// None while loading.
    pub groups: Option<Vec<Group>>,
    pub prefs: Prefs,
    pub form: Option<Form>,
    pub current: Option<Pick>,
    pub can_add: bool,
}

/// Subsequence match, case-insensitive.
fn fuzzy(hay: &str, q: &str) -> bool {
    let mut h = hay.chars().flat_map(char::to_lowercase);
    q.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
        .all(|c| h.any(|x| x == c))
}

impl Picker {
    fn label_of(&self, provider: &str) -> String {
        self.groups
            .iter()
            .flatten()
            .find(|g| g.provider == provider)
            .map(|g| g.label.clone())
            .unwrap_or_else(|| provider.to_string())
    }

    fn exists(&self, p: &Pick) -> bool {
        self.groups
            .iter()
            .flatten()
            .any(|g| g.provider == p.provider && g.models.contains(&p.model))
    }

    pub fn rows(&self) -> Vec<Row> {
        let Some(groups) = &self.groups else {
            return vec![Row::Note("loading models…".into())];
        };
        let q = self.query.trim();
        let item = |p: &Pick| Row::Item {
            pick: p.clone(),
            provider_label: self.label_of(&p.provider),
            fav: self.prefs.favorites.contains(p),
            current: self.current.as_ref() == Some(p),
        };
        let matches = |p: &Pick| {
            q.is_empty() || fuzzy(&format!("{} {}", p.model, self.label_of(&p.provider)), q)
        };
        let mut rows = vec![];
        let section = |title: &str, picks: Vec<Pick>, rows: &mut Vec<Row>| {
            let picks: Vec<Pick> = picks.into_iter().filter(|p| matches(p)).collect();
            if !picks.is_empty() {
                rows.push(Row::Header(title.into()));
                rows.extend(picks.iter().map(item));
            }
        };
        if q.is_empty() {
            section(
                "Recent",
                self.prefs
                    .recent
                    .iter()
                    .filter(|p| self.exists(p))
                    .cloned()
                    .collect(),
                &mut rows,
            );
            section(
                "Favorites",
                self.prefs
                    .favorites
                    .iter()
                    .filter(|p| self.exists(p))
                    .cloned()
                    .collect(),
                &mut rows,
            );
        }
        for g in groups {
            let picks: Vec<Pick> = g
                .models
                .iter()
                .map(|m| Pick {
                    provider: g.provider.clone(),
                    model: m.clone(),
                })
                .filter(|p| matches(p))
                .collect();
            if !picks.is_empty() {
                rows.push(Row::Header(g.label.clone()));
                rows.extend(picks.iter().map(item));
            } else if q.is_empty() {
                rows.push(Row::Header(g.label.clone()));
                rows.push(Row::Note(
                    g.error.clone().unwrap_or_else(|| "no models".into()),
                ));
            }
        }
        if rows.is_empty() {
            rows.push(Row::Note(if q.is_empty() {
                "no providers yet: ctrl+a connects one".into()
            } else {
                format!("nothing matches \"{q}\"")
            }));
        }
        rows
    }

    fn items(&self) -> Vec<Pick> {
        self.rows()
            .into_iter()
            .filter_map(|r| match r {
                Row::Item { pick, .. } => Some(pick),
                _ => None,
            })
            .collect()
    }

    pub fn on_key(&mut self, k: KeyEvent) -> PickerAction {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if self.form.is_some() {
            return self.form_key(k, ctrl);
        }
        let n = self.items().len();
        match k.code {
            KeyCode::Esc => return PickerAction::Close,
            KeyCode::Char('c') if ctrl => return PickerAction::Close,
            KeyCode::Up => self.sel = self.sel.saturating_sub(1),
            KeyCode::Down if n > 0 => self.sel = (self.sel + 1).min(n - 1),
            KeyCode::PageUp => self.sel = self.sel.saturating_sub(8),
            KeyCode::PageDown if n > 0 => self.sel = (self.sel + 8).min(n - 1),
            KeyCode::Enter => {
                if let Some(p) = self.items().get(self.sel) {
                    return PickerAction::Choose(p.clone());
                }
            }
            KeyCode::Char('f') if ctrl => {
                if let Some(p) = self.items().get(self.sel).cloned() {
                    self.prefs.toggle_favorite(&p);
                    // Keep the cursor on the same model as rows move.
                    self.sel = self.items().iter().position(|x| *x == p).unwrap_or(0);
                    return PickerAction::SavePrefs;
                }
            }
            KeyCode::Char('a') if ctrl && self.can_add => {
                self.form = Some(Form::default());
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.sel = 0;
            }
            KeyCode::Char(c) if !ctrl => {
                self.query.push(c);
                self.sel = 0;
            }
            _ => {}
        }
        PickerAction::None
    }

    fn form_key(&mut self, k: KeyEvent, ctrl: bool) -> PickerAction {
        fn text(f: &mut Form) -> Option<&mut String> {
            match f.field {
                0 => Some(&mut f.name),
                2 => Some(&mut f.url),
                3 => Some(&mut f.key),
                _ => None,
            }
        }
        let f = self.form.as_mut().expect("form open");
        if f.busy {
            return PickerAction::None;
        }
        match k.code {
            KeyCode::Esc => self.form = None,
            KeyCode::Tab | KeyCode::Down => f.field = (f.field + 1) % 4,
            KeyCode::BackTab | KeyCode::Up => f.field = (f.field + 3) % 4,
            KeyCode::Left if f.field == 1 => f.kind = (f.kind + KINDS.len() - 1) % KINDS.len(),
            KeyCode::Right if f.field == 1 => f.kind = (f.kind + 1) % KINDS.len(),
            KeyCode::Char(' ') if f.field == 1 => f.kind = (f.kind + 1) % KINDS.len(),
            KeyCode::Backspace => {
                if let Some(s) = text(f) {
                    s.pop();
                }
            }
            KeyCode::Enter => {
                let kind = KINDS[f.kind];
                let name = f.name.trim().to_lowercase();
                let url = f.url.trim().to_string();
                f.error = if name.is_empty() {
                    Some("give it a name, e.g. tarka".into())
                } else if url.is_empty() && kind == "openai" {
                    Some("an OpenAI-compatible provider needs its base URL (…/v1)".into())
                } else if !url.is_empty()
                    && !(url.starts_with("http://") || url.starts_with("https://"))
                {
                    Some("the base URL starts with http:// or https://".into())
                } else {
                    None
                };
                if f.error.is_none() {
                    f.busy = true;
                    return PickerAction::Add(NewProvider {
                        name,
                        kind: kind.into(),
                        url,
                        key: f.key.trim().to_string(),
                    });
                }
            }
            KeyCode::Char(c) if !ctrl => {
                if let Some(s) = text(f) {
                    s.push(c);
                }
            }
            _ => {}
        }
        PickerAction::None
    }

    /// Pasted text goes into the search or the focused form field.
    pub fn paste(&mut self, s: &str) {
        let s = s.trim();
        match self.form.as_mut() {
            Some(f) => match f.field {
                0 => f.name.push_str(s),
                2 => f.url.push_str(s),
                3 => f.key.push_str(s),
                _ => {}
            },
            None => self.query.push_str(s),
        }
    }

    pub fn draw(&self, t: &mut Term) {
        let w = 70.min(t.cols - 4);
        let h = (t.rows - 4).min(30);
        let x = (t.cols - w) / 2;
        let y = ((t.rows - h) / 2).max(1);
        let title = if self.form.is_some() {
            "Connect a provider"
        } else {
            "Select model"
        };
        // Blank the area first: characters, colours, art ink, and any
        // complex-script text under it.
        t.cover(x, y, w, h);
        let blank = " ".repeat(w as usize);
        for ry in y..y + h {
            t.put(x, ry, &blank, FG, Some(BG), false);
        }
        t.boxed(
            x,
            y,
            w,
            h,
            BORDER,
            Some(title),
            TURQ,
            Some("esc"),
            DIM,
            Some(BG),
        );
        if let Some(f) = &self.form {
            self.draw_form(t, f, x, y, w);
            return;
        }
        // Search line.
        let q = if self.query.is_empty() {
            ("Search models", DIM)
        } else {
            (self.query.as_str(), FG)
        };
        t.segs(
            x + 2,
            y + 1,
            &[("› ", TURQ, false, None), (q.0, q.1, false, None)],
        );
        let cx = x
            + 4
            + if self.query.is_empty() {
                0
            } else {
                core::fit(&self.query, w).chars().count() as i32
            };
        if !self.query.is_empty() {
            t.put(cx.min(x + w - 2), y + 1, "▏", TURQ, None, false);
        }
        t.hline(x + 1, y + 2, w - 2, FAINT, '─');
        // Rows, scrolled so the selection stays visible.
        let rows = self.rows();
        let body = (h - 6).max(1) as usize;
        let mut item_i = 0usize;
        let sel_row = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, Row::Item { .. }))
            .nth(self.sel)
            .map(|(i, _)| i)
            .unwrap_or(0);
        let first = sel_row.saturating_sub(body.saturating_sub(2));
        // Count items before the window so `item_i` matches selection order.
        item_i += rows[..first.min(rows.len())]
            .iter()
            .filter(|r| matches!(r, Row::Item { .. }))
            .count();
        for (i, r) in rows.iter().skip(first).take(body).enumerate() {
            let ry = y + 3 + i as i32;
            match r {
                Row::Header(s) => {
                    t.put(x + 2, ry, &core::fit(s, w - 4), TURQ, None, true);
                }
                Row::Note(s) => {
                    t.put(x + 4, ry, &core::fit(s, w - 6), DIM, None, false);
                }
                Row::Item {
                    pick,
                    provider_label,
                    fav,
                    current,
                } => {
                    let on = item_i == self.sel;
                    item_i += 1;
                    if on {
                        t.fill(x + 1, ry, w - 2, 1, mix(NAVY, TURQ, 0.18));
                    }
                    // ★ favorite, ● in use: both can show.
                    let star = if *fav { "★" } else { " " };
                    let dot = if *current { "●" } else { " " };
                    let name = core::fit(&pick.model, w - 30);
                    t.segs(
                        x + 2,
                        ry,
                        &[
                            (star, hal_ui::kit::WARN, false, None),
                            (dot, TURQ, false, None),
                            (" ", FG, false, None),
                            (&name, if on { WHITE } else { FG }, on, None),
                        ],
                    );
                    t.rput(
                        x + w - 3,
                        ry,
                        &core::fit(provider_label, 24),
                        DIM,
                        None,
                        false,
                    );
                }
            }
        }
        // Footer.
        let fy = y + h - 2;
        t.hline(x + 1, fy - 1, w - 2, FAINT, '─');
        let mut parts: Vec<Seg> = vec![];
        if self.can_add {
            parts.extend([
                ("connect provider ", FG, false, None),
                ("ctrl+a", DIM, false, None),
                ("   ", DIM, false, None),
            ]);
        }
        parts.extend([
            ("favorite ", FG, false, None),
            ("ctrl+f", DIM, false, None),
            ("   ⏎ use", DIM, false, None),
        ]);
        t.segs(x + 2, fy, &parts);
    }

    fn draw_form(&self, t: &mut Term, f: &Form, x: i32, y: i32, w: i32) {
        let masked = "•".repeat(f.key.chars().count().min(32));
        let fields: [(&str, String, &str); 4] = [
            ("Name", f.name.clone(), "what you'll call it, e.g. tarka"),
            (
                "Kind",
                format!("‹ {} ›", KINDS[f.kind]),
                "←/→: openai-compatible, anthropic or ollama",
            ),
            (
                "Base URL",
                f.url.clone(),
                match KINDS[f.kind] {
                    "anthropic" => "blank: https://api.anthropic.com",
                    "ollama" => "blank: http://127.0.0.1:11434",
                    _ => "e.g. https://host/v1",
                },
            ),
            (
                "API key",
                masked,
                "stored 0600 for this plan, hidden from the sandbox",
            ),
        ];
        for (i, (label, val, hint)) in fields.iter().enumerate() {
            let ry = y + 2 + i as i32 * 3;
            let on = f.field == i;
            t.put(x + 3, ry, label, if on { TURQ } else { FG }, None, on);
            let bx = x + 14;
            let bw = w - 17;
            t.fill(
                bx,
                ry,
                bw,
                1,
                if on { mix(NAVY, TURQ, 0.12) } else { PANEL },
            );
            let shown = core::fit(val, bw - 2);
            t.put(bx + 1, ry, &shown, WHITE, None, false);
            if on && i != 1 {
                t.put(
                    bx + 1 + shown.chars().count() as i32,
                    ry,
                    "▏",
                    TURQ,
                    None,
                    false,
                );
            }
            t.put(bx, ry + 1, &core::fit(hint, bw), DIM, None, false);
        }
        let ey = y + 14;
        if let Some(e) = &f.error {
            t.segs(
                x + 3,
                ey,
                &[
                    ("✗ ", hal_ui::kit::WARN, false, None),
                    (&core::fit(e, w - 8), hal_ui::kit::WARN, false, None),
                ],
            );
        } else if f.busy {
            t.put(
                x + 3,
                ey,
                "connecting… listing its models",
                DIM,
                None,
                false,
            );
        }
        t.put(
            x + 3,
            ey + 2,
            "tab next field · ⏎ connect · esc back",
            DIM,
            None,
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEventKind;

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent {
            code: c,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        }
    }
    fn ctrl(c: char) -> KeyEvent {
        KeyEvent {
            code: KeyCode::Char(c),
            modifiers: KeyModifiers::CONTROL,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        }
    }
    fn pick(p: &str, m: &str) -> Pick {
        Pick {
            provider: p.into(),
            model: m.into(),
        }
    }
    fn picker() -> Picker {
        Picker {
            groups: Some(vec![
                Group {
                    provider: "local".into(),
                    label: "Ollama (local)".into(),
                    models: vec!["llama3.2:1b".into(), "qwen3:8b".into()],
                    error: None,
                },
                Group {
                    provider: "tarka".into(),
                    label: "tarka · openai".into(),
                    models: vec![],
                    error: Some("unreachable".into()),
                },
            ]),
            prefs: Prefs {
                recent: vec![pick("local", "qwen3:8b"), pick("gone", "x")],
                favorites: vec![],
            },
            current: Some(pick("local", "qwen3:8b")),
            can_add: true,
            ..Default::default()
        }
    }

    #[test]
    fn sections_search_favorites_and_choose() {
        let mut p = picker();
        let rows = p.rows();
        assert_eq!(rows[0], Row::Header("Recent".into()));
        // A recent pick whose provider is gone isn't offered.
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r, Row::Item { .. }))
                .count(),
            3
        );
        assert!(rows.contains(&Row::Note("unreachable".into())));
        // Star the selected (first) item: a Favorites section appears.
        assert_eq!(p.on_key(ctrl('f')), PickerAction::SavePrefs);
        assert!(p.rows().contains(&Row::Header("Favorites".into())));
        // Search narrows to matches, without the Recent/Favorites sections.
        // ("llam" would also match every model under "Ollama".)
        for c in "1b".chars() {
            p.on_key(key(KeyCode::Char(c)));
        }
        let items: Vec<Row> = p.rows();
        assert_eq!(items[0], Row::Header("Ollama (local)".into()));
        assert_eq!(items.len(), 2);
        assert_eq!(
            p.on_key(key(KeyCode::Enter)),
            PickerAction::Choose(pick("local", "llama3.2:1b"))
        );
        assert_eq!(p.on_key(key(KeyCode::Esc)), PickerAction::Close);
    }

    #[test]
    fn connect_form_validates_and_masks_the_key() {
        let mut p = picker();
        p.on_key(ctrl('a'));
        assert!(p.form.is_some());
        p.on_key(key(KeyCode::Enter));
        assert!(
            p.form
                .as_ref()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("name")
        );
        p.paste("Tarka");
        p.on_key(key(KeyCode::Tab));
        p.on_key(key(KeyCode::Tab)); // kind stays openai
        p.paste("ftp://x");
        p.on_key(key(KeyCode::Enter));
        assert!(
            p.form
                .as_ref()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("http")
        );
        for _ in 0..7 {
            p.on_key(key(KeyCode::Backspace));
        }
        p.paste("https://tarka.example/v1");
        p.on_key(key(KeyCode::Tab));
        p.paste("sk-secret-123");
        let mut t = Term::new(100, 34);
        p.draw(&mut t);
        let screen: String = (0..34)
            .map(|y| t.row_text(y))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!screen.contains("sk-secret"), "the key is never drawn");
        assert!(screen.contains("•••"));
        assert_eq!(
            p.on_key(key(KeyCode::Enter)),
            PickerAction::Add(NewProvider {
                name: "tarka".into(),
                kind: "openai".into(),
                url: "https://tarka.example/v1".into(),
                key: "sk-secret-123".into(),
            })
        );
        // Without permission to add, ctrl+a does nothing and the hint is gone.
        let mut q = picker();
        q.can_add = false;
        q.on_key(ctrl('a'));
        assert!(q.form.is_none());
        let mut t = Term::new(100, 34);
        q.draw(&mut t);
        let screen: String = (0..34)
            .map(|y| t.row_text(y))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!screen.contains("connect provider") && screen.contains("favorite"));
    }
}
