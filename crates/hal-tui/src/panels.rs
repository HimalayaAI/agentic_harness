//! Live screens for slash commands (`/skills`, `/settings`, `/commons`,
//! `/mcp`, `/chiya`, `/admin`): the CLI fills a [`Panel`] with real data
//! ([`PanelSource`]); this draws it, scrolls it, and lets you change what a
//! row's [`Control`] allows in place (the CLI writes it, then the panel
//! reloads). Nothing here is sample data: what a panel can't know, it says.

use async_trait::async_trait;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hal_ui::kit::{BAD, OK, WARN};
use hal_ui::screens::core;
use hal_ui::term::mix;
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

/// One field of a [`Control::Form`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub hint: String,
    /// Non-empty: ←→ picks one of these instead of typing.
    pub options: Vec<String>,
    /// Drawn as dots (keys, tokens).
    pub secret: bool,
}

pub fn field(name: &str, hint: &str) -> Field {
    Field {
        name: name.into(),
        hint: hint.into(),
        ..Default::default()
    }
}

impl Field {
    pub fn options(mut self, o: &[&str]) -> Self {
        self.options = o.iter().map(|s| s.to_string()).collect();
        self
    }
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
}

/// One entry of a [`Control::Menu`]; `confirm` asks first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub confirm: Option<String>,
}

pub fn item(label: &str, confirm: Option<String>) -> Item {
    Item {
        label: label.into(),
        confirm,
    }
}

/// What a row lets you change. `key` names the change for
/// [`PanelSource::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    /// ←→ (or enter) steps through the options and saves at once.
    Choice {
        key: String,
        options: Vec<String>,
        current: usize,
    },
    /// enter opens the value for editing.
    Text {
        key: String,
        value: String,
        hint: String,
    },
    /// enter runs it (after the confirmation, if any).
    Action {
        key: String,
        confirm: Option<String>,
    },
    /// enter opens a short list of actions.
    Menu { key: String, items: Vec<Item> },
    /// enter opens a form.
    Form {
        key: String,
        title: String,
        fields: Vec<Field>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub cells: Vec<Cell>,
    pub control: Option<Control>,
}

/// A heading, an optional note, and a table (or just lines: one column).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Section {
    pub heading: String,
    pub note: String,
    pub cols: Vec<String>,
    pub rows: Vec<Row>,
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
        self.rows.push(Row {
            cells: r,
            control: None,
        });
        self
    }
    /// A row you can act on.
    pub fn row_with(mut self, r: Vec<Cell>, c: Control) -> Self {
        self.rows.push(Row {
            cells: r,
            control: Some(c),
        });
        self
    }
    /// A two-column "key  value" row.
    pub fn kv(self, k: &str, v: impl Into<String>, tone: Tone) -> Self {
        self.row(vec![cell(k, Tone::Dim), cell(v, tone)])
    }
    /// "label  ‹ value ›  note": ←→ picks among `options` (saved at once).
    pub fn choice(
        self,
        label: &str,
        key: &str,
        options: &[&str],
        current: &str,
        note: &str,
    ) -> Self {
        let options: Vec<String> = options.iter().map(|s| s.to_string()).collect();
        let current = options.iter().position(|o| o == current).unwrap_or(0);
        let shown = options.get(current).cloned().unwrap_or_default();
        self.row_with(
            vec![
                cell(label, Tone::Dim),
                cell(shown, Tone::Normal),
                cell(note, Tone::Dim),
            ],
            Control::Choice {
                key: key.into(),
                options,
                current,
            },
        )
    }
    /// "label  value": enter edits `value` (shown as `shown`).
    pub fn text(self, label: &str, key: &str, value: &str, shown: &str, hint: &str) -> Self {
        self.row_with(
            vec![cell(label, Tone::Dim), cell(shown, Tone::Normal)],
            Control::Text {
                key: key.into(),
                value: value.into(),
                hint: hint.into(),
            },
        )
    }
    /// A one-line action, e.g. "+ add a server".
    pub fn action(self, label: &str, key: &str, confirm: Option<String>) -> Self {
        self.row_with(
            vec![cell(label, Tone::Accent)],
            Control::Action {
                key: key.into(),
                confirm,
            },
        )
    }
    pub fn form(self, label: &str, key: &str, title: &str, fields: Vec<Field>) -> Self {
        self.row_with(
            vec![cell(label, Tone::Accent)],
            Control::Form {
                key: key.into(),
                title: title.into(),
                fields,
            },
        )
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
    /// Make the change a row's control asked for. Ok(what happened) or
    /// Err(why not); the panel reloads either way.
    async fn apply(&self, name: &str, key: &str, values: Vec<String>) -> Result<Applied, String> {
        let _ = (name, key, values);
        Err("this panel can't change anything".into())
    }
    /// `/study LINE`: start one in the background, Ok(its id).
    async fn study(&self, line: &str) -> Result<String, String> {
        let _ = line;
        Err("studies aren't available here".into())
    }
    /// Wait for it to end: the answer, as lines.
    async fn study_result(&self, id: &str) -> Vec<String> {
        let _ = id;
        vec![]
    }
}

/// A change that worked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    pub message: String,
    /// Some: set the running session's effort (None = the default).
    pub effort: Option<Option<String>>,
}

impl Applied {
    pub fn msg(m: impl Into<String>) -> Self {
        Self {
            message: m.into(),
            ..Default::default()
        }
    }
}

/// What a key press in a panel asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelKey {
    None,
    Close,
    Apply { key: String, values: Vec<String> },
}

/// An open editor over the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    Text {
        key: String,
        label: String,
        hint: String,
        buf: String,
    },
    Form {
        key: String,
        title: String,
        fields: Vec<Field>,
        values: Vec<String>,
        focus: usize,
    },
    Confirm {
        key: String,
        values: Vec<String>,
        text: String,
    },
    Menu {
        key: String,
        title: String,
        items: Vec<Item>,
        pos: usize,
    },
}

/// An open panel: None while loading.
#[derive(Debug, Clone)]
pub struct View {
    pub name: String,
    /// What it was opened with (`/commons WORDS`), for reloads.
    pub arg: Option<String>,
    pub panel: Option<Panel>,
    scroll: std::cell::Cell<i32>,
    /// Bring the selected row into view on the next draw.
    follow: std::cell::Cell<bool>,
    /// The selected row, counting only rows with a control.
    pub sel: usize,
    pub edit: Option<Edit>,
    /// A change is being saved.
    pub busy: bool,
    /// The last change's result.
    pub status: Option<(String, Tone)>,
}

/// One drawn line: segments at columns.
type Line = Vec<(i32, String, Rgb, bool)>;

impl View {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            arg: None,
            panel: None,
            scroll: Default::default(),
            follow: Default::default(),
            sel: 0,
            edit: None,
            busy: false,
            status: None,
        }
    }

    pub fn with_arg(mut self, arg: Option<String>) -> Self {
        self.arg = arg;
        self
    }

    /// A fresh copy of the panel arrived (after loading or a change).
    pub fn loaded(&mut self, p: Panel) {
        self.panel = Some(p);
        let n = self.controls().len();
        self.sel = self.sel.min(n.saturating_sub(1));
    }

    /// Shows runs in progress, and nothing is being edited: reload it now
    /// and then.
    pub fn follows(&self) -> bool {
        matches!(self.name.as_str(), "research" | "improve")
            && self.panel.is_some()
            && self.edit.is_none()
            && !self.busy
    }

    /// The result of a change: closes the editor when it worked.
    pub fn applied(&mut self, r: &Result<Applied, String>) {
        self.busy = false;
        match r {
            Ok(a) => {
                self.edit = None;
                self.status = Some((a.message.clone(), Tone::Good));
            }
            Err(e) => {
                // A form stays open so nothing typed is lost.
                if !matches!(self.edit, Some(Edit::Form { .. } | Edit::Text { .. })) {
                    self.edit = None;
                }
                self.status = Some((e.clone(), Tone::Bad));
            }
        }
    }

    /// (section, row) of every row with a control, in order.
    fn controls(&self) -> Vec<(usize, usize)> {
        let Some(p) = &self.panel else { return vec![] };
        p.sections
            .iter()
            .enumerate()
            .flat_map(|(si, s)| {
                s.rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.control.is_some())
                    .map(move |(ri, _)| (si, ri))
            })
            .collect()
    }

    fn selected_mut(&mut self) -> Option<&mut Row> {
        let (si, ri) = *self.controls().get(self.sel)?;
        self.panel.as_mut()?.sections.get_mut(si)?.rows.get_mut(ri)
    }

    fn scroll_by(&self, d: i32) {
        self.scroll.set((self.scroll.get() + d).max(0));
        self.follow.set(false);
    }

    fn apply(&mut self, key: String, values: Vec<String>) -> PanelKey {
        self.busy = true;
        let msg = match values.first() {
            Some(v) if v.starts_with("sign in") => "finish signing in in your browser…",
            _ => "working…",
        };
        self.status = Some((msg.into(), Tone::Dim));
        PanelKey::Apply { key, values }
    }

    pub fn on_key(&mut self, k: KeyEvent) -> PanelKey {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            return PanelKey::Close;
        }
        if self.edit.is_some() {
            return self.edit_key(k, ctrl);
        }
        let n = self.controls().len();
        match k.code {
            KeyCode::Esc | KeyCode::Char('q') => return PanelKey::Close,
            KeyCode::Up | KeyCode::Char('k') if n > 0 => {
                if self.sel == 0 {
                    self.scroll_by(-1);
                } else {
                    self.sel -= 1;
                    self.follow.set(true);
                }
            }
            KeyCode::Down | KeyCode::Char('j') if n > 0 => {
                if self.sel + 1 >= n {
                    self.scroll_by(1);
                } else {
                    self.sel += 1;
                    self.follow.set(true);
                }
            }
            KeyCode::Up | KeyCode::Char('k') => self.scroll_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_by(1),
            KeyCode::PageUp => self.scroll_by(-10),
            KeyCode::PageDown => self.scroll_by(10),
            KeyCode::Home | KeyCode::Char('g') => {
                self.scroll.set(0);
                self.sel = 0;
            }
            KeyCode::End | KeyCode::Char('G') => self.scroll_by(i32::MAX / 4),
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Char('l')
            | KeyCode::Enter
            | KeyCode::Char(' ')
                if n > 0 && !self.busy =>
            {
                let back = matches!(k.code, KeyCode::Left | KeyCode::Char('h'));
                let enter = matches!(k.code, KeyCode::Enter | KeyCode::Char(' '));
                let Some(row) = self.selected_mut() else {
                    return PanelKey::None;
                };
                let label = row
                    .cells
                    .first()
                    .map(|c| c.text.trim_start_matches("+ ").to_string())
                    .unwrap_or_default();
                match row.control.clone() {
                    Some(Control::Choice {
                        key,
                        options,
                        current,
                    }) if !options.is_empty() => {
                        let next = if back {
                            (current + options.len() - 1) % options.len()
                        } else {
                            (current + 1) % options.len()
                        };
                        if let Some(Control::Choice { current, .. }) = row.control.as_mut() {
                            *current = next;
                        }
                        if let Some(c) = row.cells.get_mut(1) {
                            c.text = options[next].clone();
                        }
                        return self.apply(key, vec![options[next].clone()]);
                    }
                    Some(Control::Text { key, value, hint }) if enter => {
                        self.edit = Some(Edit::Text {
                            key,
                            label,
                            hint,
                            buf: value,
                        });
                    }
                    Some(Control::Action { key, confirm }) if enter => match confirm {
                        Some(text) => {
                            self.edit = Some(Edit::Confirm {
                                key,
                                values: vec![],
                                text,
                            })
                        }
                        None => return self.apply(key, vec![]),
                    },
                    Some(Control::Menu { key, items }) if enter && !items.is_empty() => {
                        self.edit = Some(Edit::Menu {
                            key,
                            title: label,
                            items,
                            pos: 0,
                        });
                    }
                    Some(Control::Form { key, title, fields }) if enter => {
                        let values = fields
                            .iter()
                            .map(|f| f.options.first().cloned().unwrap_or_default())
                            .collect();
                        self.edit = Some(Edit::Form {
                            key,
                            title,
                            fields,
                            values,
                            focus: 0,
                        });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        PanelKey::None
    }

    fn edit_key(&mut self, k: KeyEvent, ctrl: bool) -> PanelKey {
        if self.busy {
            return PanelKey::None;
        }
        let Some(edit) = self.edit.as_mut() else {
            return PanelKey::None;
        };
        if k.code == KeyCode::Esc {
            self.edit = None;
            self.status = None;
            return PanelKey::None;
        }
        let typed = |buf: &mut String| match k.code {
            KeyCode::Backspace => {
                buf.pop();
            }
            KeyCode::Char('u') if ctrl => buf.clear(),
            KeyCode::Char(c) if !ctrl => buf.push(c),
            _ => {}
        };
        match edit {
            Edit::Text { key, buf, .. } => match k.code {
                KeyCode::Enter => {
                    let (key, v) = (key.clone(), buf.trim().to_string());
                    return self.apply(key, vec![v]);
                }
                _ => typed(buf),
            },
            Edit::Confirm { key, values, .. } => match k.code {
                KeyCode::Enter | KeyCode::Char('y') => {
                    let (key, values) = (key.clone(), values.clone());
                    self.edit = None;
                    return self.apply(key, values);
                }
                KeyCode::Char('n') => self.edit = None,
                _ => {}
            },
            Edit::Menu {
                key, items, pos, ..
            } => match k.code {
                KeyCode::Up | KeyCode::Char('k') => *pos = pos.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => *pos = (*pos + 1).min(items.len() - 1),
                KeyCode::Enter => {
                    let it = items[*pos].clone();
                    let key = key.clone();
                    match it.confirm {
                        Some(text) => {
                            self.edit = Some(Edit::Confirm {
                                key,
                                values: vec![it.label],
                                text,
                            })
                        }
                        None => {
                            self.edit = None;
                            return self.apply(key, vec![it.label]);
                        }
                    }
                }
                _ => {}
            },
            Edit::Form {
                key,
                fields,
                values,
                focus,
                ..
            } => {
                let last = fields.len().saturating_sub(1);
                let f = &fields[*focus];
                match k.code {
                    KeyCode::Tab | KeyCode::Down => *focus = (*focus + 1).min(last),
                    KeyCode::BackTab | KeyCode::Up => *focus = focus.saturating_sub(1),
                    KeyCode::Enter if *focus < last => *focus += 1,
                    KeyCode::Enter => {
                        let (key, v) = (key.clone(), values.clone());
                        return self.apply(key, v);
                    }
                    KeyCode::Left | KeyCode::Right if !f.options.is_empty() => {
                        let n = f.options.len();
                        let i = f
                            .options
                            .iter()
                            .position(|o| *o == values[*focus])
                            .unwrap_or(0);
                        let i = if k.code == KeyCode::Left {
                            (i + n - 1) % n
                        } else {
                            (i + 1) % n
                        };
                        values[*focus] = f.options[i].clone();
                    }
                    _ if f.options.is_empty() => typed(&mut values[*focus]),
                    _ => {}
                }
            }
        }
        PanelKey::None
    }

    /// The drawn lines, and for each the ordinal of its control (if any).
    fn lines(p: &Panel, w: i32, sel: Option<usize>) -> (Vec<Line>, Vec<Option<usize>>) {
        let mut out: Vec<Line> = vec![];
        let mut ords: Vec<Option<usize>> = vec![];
        let mut ord = 0usize;
        let mut push = |out: &mut Vec<Line>, l: Line, o: Option<usize>| {
            out.push(l);
            ords.push(o);
        };
        for s in &p.sections {
            if !out.is_empty() {
                push(&mut out, vec![], None);
            }
            push(&mut out, vec![(0, s.heading.clone(), TURQ, true)], None);
            if !s.note.is_empty() {
                for l in wrap(&s.note, w) {
                    push(&mut out, vec![(0, l, DIM, false)], None);
                }
            }
            if s.rows.is_empty() {
                if !s.empty.is_empty() {
                    for l in wrap(&s.empty, w - 2) {
                        push(&mut out, vec![(2, l, DIM, false)], None);
                    }
                }
                continue;
            }
            let n = s
                .rows
                .iter()
                .map(|r| r.cells.len())
                .max()
                .unwrap_or(0)
                .max(s.cols.len());
            // Column widths: content width, the last column takes the rest.
            let mut widths = vec![0i32; n];
            for (i, c) in s.cols.iter().enumerate() {
                widths[i] = widths[i].max(c.chars().count() as i32);
            }
            for r in &s.rows {
                // A lone action label doesn't size the table's columns.
                if r.cells.len() == 1 && n > 1 {
                    continue;
                }
                for (i, c) in r.cells.iter().enumerate() {
                    let extra = if i == 1 && matches!(r.control, Some(Control::Choice { .. })) {
                        4
                    } else {
                        0
                    };
                    widths[i] = widths[i].max(c.text.chars().count() as i32 + extra);
                }
            }
            let cap = (w / n.max(1) as i32).max(12);
            let mut xs = vec![2i32; n];
            for i in 1..n {
                xs[i] = xs[i - 1] + widths[i - 1].min(cap.max(24)) + 3;
            }
            let width_of = |i: usize| -> i32 {
                if i + 1 == n {
                    w - xs[i]
                } else {
                    xs[i + 1] - xs[i] - 2
                }
            };
            if !s.cols.is_empty() {
                push(
                    &mut out,
                    s.cols
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (xs[i], core::fit(c, width_of(i)), DIM, false))
                        .collect(),
                    None,
                );
            }
            for r in &s.rows {
                let o = r.control.as_ref().map(|_| {
                    ord += 1;
                    ord - 1
                });
                let on = o.is_some() && o == sel;
                let lone = r.cells.len() == 1;
                let mut l: Line = r
                    .cells
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| !c.text.is_empty())
                    .map(|(i, c)| {
                        // A short row's last cell runs to the edge.
                        let cw = if lone {
                            w - 2
                        } else if i + 1 == r.cells.len() {
                            w - xs[i]
                        } else {
                            width_of(i).max(1)
                        };
                        let choice = i == 1 && matches!(r.control, Some(Control::Choice { .. }));
                        let text = if choice && on {
                            format!("‹ {} ›", c.text)
                        } else if choice {
                            format!("  {}  ", c.text)
                        } else {
                            c.text.clone()
                        };
                        let x = if choice { xs[i] - 2 } else { xs[i] };
                        let fg = if on && (i == 1 || lone) {
                            WHITE
                        } else {
                            c.tone.color()
                        };
                        (
                            x,
                            core::fit(&text, cw + if choice { 4 } else { 0 }),
                            fg,
                            c.tone == Tone::Strong || on && (i == 1 || lone),
                        )
                    })
                    .collect();
                if on {
                    l.insert(0, (0, "›".into(), TURQ, true));
                    let tail = match &r.control {
                        Some(Control::Text { .. }) => "enter to edit",
                        Some(Control::Menu { .. }) => "enter for actions",
                        Some(Control::Form { .. }) | Some(Control::Action { .. }) => "",
                        _ => "",
                    };
                    if !tail.is_empty() && !lone {
                        let used = l
                            .iter()
                            .map(|(x, t, _, _)| x + t.chars().count() as i32)
                            .max()
                            .unwrap_or(0);
                        if used + 3 + tail.len() as i32 <= w {
                            l.push((used + 3, tail.into(), DIM, false));
                        }
                    }
                }
                push(&mut out, l, o);
            }
        }
        if !p.hints.is_empty() {
            push(&mut out, vec![], None);
            push(&mut out, vec![(0, "do more".into(), TURQ, true)], None);
            let kw = p
                .hints
                .iter()
                .map(|(k, _)| k.chars().count() as i32)
                .max()
                .unwrap_or(0)
                .min(w / 2);
            for (k, v) in &p.hints {
                push(
                    &mut out,
                    vec![
                        (2, core::fit(k, kw), FG, false),
                        (kw + 5, core::fit(v, w - kw - 5), DIM, false),
                    ],
                    None,
                );
            }
        }
        (out, ords)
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
        let n_controls = self.controls().len();
        match &self.panel {
            None => {
                t.put(x, body_top + 1, "loading…", DIM, None, false);
            }
            Some(p) => {
                let sel = (n_controls > 0).then_some(self.sel);
                let (lines, ords) = Self::lines(p, w, sel);
                let max = (lines.len() as i32 - body_h).max(0);
                let mut top = self.scroll.get().min(max);
                if self.follow.get()
                    && let Some(at) = ords.iter().position(|o| *o == sel && sel.is_some())
                {
                    let at = at as i32;
                    if at < top + 1 {
                        top = (at - 2).max(0);
                    } else if at >= top + body_h - 1 {
                        top = (at - body_h + 3).min(max);
                    }
                    self.follow.set(false);
                }
                self.scroll.set(top);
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
        let keys = match &self.edit {
            Some(Edit::Text { .. }) => "enter save · esc cancel · ctrl+u clear",
            Some(Edit::Form { .. }) => "tab/↑↓ field · ←→ pick · enter next/save · esc cancel",
            Some(Edit::Confirm { .. }) => "enter yes · esc no",
            Some(Edit::Menu { .. }) => "↑↓ pick · enter do it · esc cancel",
            None if n_controls > 0 => "↑↓ select · ←→ change · enter edit/do · esc back",
            None => "esc back · ↑↓ pgup pgdn scroll",
        };
        let kx = t.put(x, rows - 1, keys, DIM, None, false);
        if let Some((m, tone)) = &self.status {
            let room = x + w - kx - 3;
            if room > 8 {
                t.rput(
                    x + w,
                    rows - 1,
                    &core::fit(m, room),
                    tone.color(),
                    None,
                    false,
                );
            }
        }
        if let Some(e) = &self.edit {
            self.draw_edit(t, e, x, w);
        }
    }

    fn draw_edit(&self, t: &mut Term, e: &Edit, x: i32, w: i32) {
        let bw = w.min(76);
        let bx = x + (w - bw) / 2;
        let field =
            |t: &mut Term, y: i32, label: &str, val: &str, hint: &str, on: bool, picker: bool| {
                t.put(bx + 3, y, label, if on { TURQ } else { FG }, None, on);
                let fx = bx + 16;
                let fw = bw - 19;
                t.fill(fx, y, fw, 1, if on { mix(NAVY, TURQ, 0.14) } else { PANEL });
                let shown = if picker {
                    format!("‹ {val} ›")
                } else {
                    val.to_string()
                };
                let shown = core::fit(&shown, fw - 2);
                t.put(fx + 1, y, &shown, WHITE, None, false);
                if on && !picker {
                    t.put(
                        fx + 1 + shown.chars().count() as i32,
                        y,
                        "▏",
                        TURQ,
                        None,
                        false,
                    );
                }
                if !hint.is_empty() {
                    t.put(fx, y + 1, &core::fit(hint, fw), DIM, None, false);
                }
            };
        let err = self
            .status
            .as_ref()
            .filter(|(_, tone)| *tone == Tone::Bad)
            .map(|(m, _)| m.clone());
        match e {
            Edit::Text {
                label, hint, buf, ..
            } => {
                let h = 6 + err.is_some() as i32;
                let by = (t.rows - h) / 2;
                t.boxed(bx, by, bw, h, TURQ, Some(label), TURQ, None, DIM, Some(BG));
                field(t, by + 2, "value", buf, hint, true, false);
                if let Some(m) = err {
                    t.put(bx + 3, by + h - 2, &core::fit(&m, bw - 6), BAD, None, false);
                }
            }
            Edit::Form {
                title,
                fields,
                values,
                focus,
                ..
            } => {
                let h = 3 + fields.len() as i32 * 3 + err.is_some() as i32;
                let by = ((t.rows - h) / 2).max(1);
                t.boxed(bx, by, bw, h, TURQ, Some(title), TURQ, None, DIM, Some(BG));
                for (i, f) in fields.iter().enumerate() {
                    let v = if f.secret {
                        "•".repeat(values[i].chars().count().min(40))
                    } else {
                        values[i].clone()
                    };
                    field(
                        t,
                        by + 2 + i as i32 * 3,
                        &f.name,
                        &v,
                        &f.hint,
                        i == *focus,
                        !f.options.is_empty(),
                    );
                }
                if let Some(m) = err {
                    t.put(bx + 3, by + h - 2, &core::fit(&m, bw - 6), BAD, None, false);
                }
            }
            Edit::Confirm { text, .. } => {
                let lines = wrap(text, bw - 6);
                let h = lines.len() as i32 + 4;
                let by = (t.rows - h) / 2;
                t.boxed(
                    bx,
                    by,
                    bw,
                    h,
                    WARN,
                    Some("are you sure?"),
                    WARN,
                    None,
                    DIM,
                    Some(BG),
                );
                for (i, l) in lines.iter().enumerate() {
                    t.put(bx + 3, by + 2 + i as i32, l, FG, None, false);
                }
            }
            Edit::Menu {
                title, items, pos, ..
            } => {
                let h = items.len() as i32 + 4;
                let by = (t.rows - h) / 2;
                t.boxed(bx, by, bw, h, TURQ, Some(title), TURQ, None, DIM, Some(BG));
                for (i, it) in items.iter().enumerate() {
                    let on = i == *pos;
                    let y = by + 2 + i as i32;
                    if on {
                        t.fill(bx + 2, y, bw - 4, 1, mix(NAVY, TURQ, 0.14));
                        t.put(bx + 2, y, "›", TURQ, None, true);
                    }
                    t.put(bx + 4, y, &it.label, if on { WHITE } else { FG }, None, on);
                }
            }
        }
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
            p.sections[0] =
                std::mem::take(&mut p.sections[0]).row(vec![cell(format!("s{i}"), Tone::Normal)]);
        }
        let mut v = View::new("skills");
        v.panel = Some(p);
        let key = |c| KeyEvent::new(c, KeyModifiers::NONE);
        assert_eq!(v.on_key(key(KeyCode::PageDown)), PanelKey::None);
        let mut t = Term::new(100, 24);
        v.draw(&mut t);
        assert!(!t.row_text(3).contains("Loaded"));
        v.on_key(key(KeyCode::End));
        let mut t = Term::new(100, 24);
        v.draw(&mut t);
        let all: String = (0..24).map(|y| t.row_text(y)).collect();
        assert!(all.contains("hal skills show NAME"), "{all}");
        assert_eq!(v.on_key(key(KeyCode::Esc)), PanelKey::Close);
    }

    fn screen(v: &View) -> String {
        let mut t = Term::new(110, 32);
        v.draw(&mut t);
        (0..32).map(|y| t.row_text(y) + "\n").collect()
    }

    fn editable() -> View {
        let mut v = View::new("settings");
        v.loaded(Panel {
            title: "settings".into(),
            sections: vec![
                Section::new("Look")
                    .kv("plan", "individual", Tone::Strong)
                    .choice("theme", "theme", &["dark", "light"], "dark", "")
                    .text("local server", "url", "", "Ollama default", "a /v1 URL"),
                Section::new("Servers")
                    .row_with(
                        vec![cell("docs", Tone::Strong)],
                        Control::Menu {
                            key: "server\tdocs".into(),
                            items: vec![
                                item("trust", None),
                                item("remove", Some("Remove docs?".into())),
                            ],
                        },
                    )
                    .form(
                        "+ add a server",
                        "add",
                        "add an MCP server",
                        vec![
                            field("name", ""),
                            field("layer", "").options(&["static", "tests"]),
                        ],
                    ),
            ],
            ..Default::default()
        });
        v
    }

    #[test]
    fn rows_change_in_place_from_the_keyboard() {
        let key = |c| KeyEvent::new(c, KeyModifiers::NONE);
        let mut v = editable();
        // The first editable row is selected; the plain kv row is skipped.
        let s = screen(&v);
        assert!(s.contains("› theme") && s.contains("‹ dark ›"), "{s}");
        assert!(s.contains("←→ change"), "{s}");
        // → steps the choice and saves at once; the row shows the new value.
        assert_eq!(
            v.on_key(key(KeyCode::Right)),
            PanelKey::Apply {
                key: "theme".into(),
                values: vec!["light".into()]
            }
        );
        assert!(screen(&v).contains("‹ light ›"));
        v.applied(&Ok(Applied::msg("theme: light")));
        assert!(screen(&v).contains("theme: light"));

        // Text: enter opens an editor with the value; typing then enter saves.
        v.on_key(key(KeyCode::Down));
        v.on_key(key(KeyCode::Enter));
        for c in "http://box/v1".chars() {
            v.on_key(key(KeyCode::Char(c)));
        }
        let s = screen(&v);
        assert!(
            s.contains("local server") && s.contains("http://box/v1"),
            "{s}"
        );
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            PanelKey::Apply {
                key: "url".into(),
                values: vec!["http://box/v1".into()]
            }
        );
        // A refused value keeps the editor open with the reason.
        v.applied(&Err("a URL starting with http://".into()));
        assert!(v.edit.is_some());
        assert!(screen(&v).contains("a URL starting with http://"));
        v.on_key(key(KeyCode::Esc));
        assert!(v.edit.is_none());

        // Menu → an item that asks first → enter confirms.
        v.on_key(key(KeyCode::Down));
        v.on_key(key(KeyCode::Enter));
        v.on_key(key(KeyCode::Down));
        v.on_key(key(KeyCode::Enter));
        assert!(screen(&v).contains("Remove docs?"));
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            PanelKey::Apply {
                key: "server\tdocs".into(),
                values: vec!["remove".into()]
            }
        );
        v.applied(&Ok(Applied::msg("removed docs")));

        // Form: type, pick with ←→, enter moves on and finally submits.
        v.on_key(key(KeyCode::Down));
        v.on_key(key(KeyCode::Enter));
        for c in "lint".chars() {
            v.on_key(key(KeyCode::Char(c)));
        }
        v.on_key(key(KeyCode::Enter));
        v.on_key(key(KeyCode::Right));
        let s = screen(&v);
        assert!(
            s.contains("add an MCP server") && s.contains("‹ tests ›"),
            "{s}"
        );
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            PanelKey::Apply {
                key: "add".into(),
                values: vec!["lint".into(), "tests".into()]
            }
        );
        // While it saves, keys don't start another change.
        assert_eq!(v.on_key(key(KeyCode::Enter)), PanelKey::None);
        v.applied(&Ok(Applied::msg("added")));
        assert!(v.edit.is_none());
        // A reload keeps the selection in range.
        let mut p = v.panel.clone().unwrap();
        p.sections.truncate(1);
        v.loaded(p);
        assert_eq!(v.sel, 1);
        assert_eq!(v.on_key(key(KeyCode::Char('q'))), PanelKey::Close);
    }
}
