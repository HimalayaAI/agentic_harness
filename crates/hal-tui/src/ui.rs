//! Rendering. Layout rules (findings/10 §E):
//! - < 112 cols: single column, todos as a strip above the input.
//! - ≥ 112 cols: right rail (≤ 30 cols) with plan, meters and the yeti.
//! - Input fixed at the bottom; one status line; at most one animated region.

use crate::app::{App, Entry, ToolStatus, mode_help};
use crate::wrap::{ellipsize, wrap};
use hal_core::NoticeLevel;
use hal_policy::Mode;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use std::time::Duration;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const ACCENT: Color = Color::Rgb(64, 207, 222); // HAL turquoise

use crate::yeti::{self, Pose, Tier};

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    let rail = area.width >= 112;
    let input_rows = {
        let (rows, _) = app.input.layout(area.width.saturating_sub(4));
        (rows.len() as u16).clamp(1, 8)
    };
    let strip = if !rail && app.todos.iter().any(|t| t.status != "completed") {
        app.todos.len().min(5) as u16
    } else {
        0
    };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(3),
            Constraint::Length(strip),
            Constraint::Length(input_rows + 2),
            Constraint::Length(1),
        ])
        .split(area);

    let (main, side) = if rail {
        let h = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(60), Constraint::Length(30)])
            .split(chunks[0]);
        (h[0], Some(h[1]))
    } else {
        (chunks[0], None)
    };

    draw_transcript(f, app, main);
    if let Some(side) = side {
        draw_rail(f, app, side);
    }
    if strip > 0 {
        draw_todo_lines(f, app, chunks[1]);
    }
    draw_input(f, app, chunks[2]);
    draw_status(f, app, chunks[3]);
    if let Some(items) = app.palette() {
        draw_palette(f, app, &items, chunks[2]);
    }
    if app.approval.is_some() {
        draw_approval(f, app, area);
    }
}

fn transcript_lines(app: &App, width: u16) -> Vec<Line<'static>> {
    let dim = Style::default().fg(Color::DarkGray);
    let mut out: Vec<Line<'static>> = Vec::new();
    for e in &app.entries {
        match e {
            Entry::Banner(lines) => {
                let mut lines = lines.clone();
                if let Some((who, spent, cap, frac)) = app.budget.as_ref().and_then(|b| b.binding())
                {
                    lines.push(format!(
                        "budget: ${spent:.2} of ${cap:.2} this month ({who}, {:.0}%)",
                        frac * 100.0
                    ));
                }
                let text: Vec<Line<'static>> = lines
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        let style = if i == 0 {
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                        } else {
                            dim
                        };
                        Line::from(Span::styled(l.clone(), style))
                    })
                    .collect();
                // Welcome: a static yeti beside the banner when it fits
                // (brand at the edges, findings/10 §B9).
                let sprite = if width >= 40 {
                    yeti::lines(Pose::Idle, app.graphics)
                } else {
                    vec![]
                };
                if sprite.is_empty() {
                    out.extend(text.into_iter().map(|l| {
                        let mut spans = vec![Span::raw(" ")];
                        spans.extend(l.spans);
                        Line::from(spans)
                    }));
                } else {
                    out.push(Line::default());
                    // Center the text block on the sprite's rows.
                    let pad = sprite.len().saturating_sub(text.len()) / 2;
                    for (i, row) in sprite.into_iter().enumerate() {
                        let mut spans = vec![Span::raw(" ")];
                        spans.extend(row.spans);
                        spans.push(Span::raw("  "));
                        if let Some(t) = i.checked_sub(pad).and_then(|j| text.get(j)) {
                            spans.extend(t.spans.clone());
                        }
                        out.push(Line::from(spans));
                    }
                }
            }
            Entry::User(t) => {
                out.push(Line::default());
                out.extend(wrap(
                    t,
                    width,
                    Style::default().add_modifier(Modifier::BOLD),
                    "› ",
                    "  ",
                    Style::default().fg(ACCENT),
                ));
            }
            Entry::Assistant(t) => {
                out.push(Line::default());
                out.extend(render_markdownish(t, width));
            }
            Entry::Thinking(t) => {
                let style = dim.add_modifier(Modifier::ITALIC);
                let body = t.trim();
                if body.is_empty() {
                    continue;
                }
                if app.expanded {
                    out.extend(wrap(body, width, style, "✻ ", "  ", style));
                } else {
                    let last = body.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("");
                    out.push(Line::from(Span::styled(
                        format!("✻ {}", ellipsize(last, width as usize - 3)),
                        style,
                    )));
                }
            }
            Entry::Tool {
                summary,
                status,
                preview,
                ms,
                ..
            } => {
                let (glyph, color) = match status {
                    ToolStatus::Running => (SPINNER[(app.tick as usize) % SPINNER.len()], ACCENT),
                    ToolStatus::Ok => ("●", Color::Green),
                    ToolStatus::Err => ("●", Color::Red),
                };
                let glyph = if app.reduced_motion && *status == ToolStatus::Running {
                    "…"
                } else {
                    glyph
                };
                let mut spans = vec![
                    Span::styled(format!("{glyph} "), Style::default().fg(color)),
                    Span::raw(ellipsize(summary, width as usize - 12)),
                ];
                if *status != ToolStatus::Running {
                    spans.push(Span::styled(format!("  {ms}ms"), dim));
                }
                out.push(Line::from(spans));
                if !preview.is_empty() {
                    let n = if app.expanded {
                        30
                    } else if *status == ToolStatus::Err {
                        3
                    } else {
                        1
                    };
                    let pstyle = if *status == ToolStatus::Err {
                        Style::default().fg(Color::Red)
                    } else {
                        dim
                    };
                    for (i, l) in preview
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                        .take(n)
                        .enumerate()
                    {
                        let prefix = if i == 0 { "  ⎿ " } else { "    " };
                        out.push(Line::from(vec![
                            Span::styled(prefix, dim),
                            Span::styled(ellipsize(l, width as usize - 6), pstyle),
                        ]));
                    }
                }
            }
            Entry::Notice(level, t) => {
                let (tag, color) = match level {
                    NoticeLevel::Info => ("note: ", Color::Gray),
                    NoticeLevel::Warn => ("warning: ", Color::Yellow),
                    NoticeLevel::Error => ("error: ", Color::Red),
                };
                out.extend(wrap(
                    t,
                    width,
                    Style::default().fg(color),
                    tag,
                    "  ",
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ));
            }
            Entry::Info(t) => out.extend(wrap(t, width, dim, "  ", "  ", dim)),
            Entry::Summary(s) => {
                out.push(Line::default());
                out.push(Line::from(vec![
                    Span::styled(
                        "✓ ",
                        Style::default()
                            .fg(Color::Green)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        s.title.clone(),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                ]));
                let name_w = s
                    .files
                    .iter()
                    .map(|f| f.path.chars().count())
                    .chain(s.other_files.iter().map(|p| p.chars().count()))
                    .max()
                    .unwrap_or(0)
                    .min(width.saturating_sub(24) as usize);
                for f in &s.files {
                    let mut spans = vec![Span::raw(format!(
                        "  {:<name_w$}  ",
                        ellipsize(&f.path, name_w)
                    ))];
                    if f.added > 0 {
                        spans.push(Span::styled(
                            format!("+{} ", f.added),
                            Style::default().fg(Color::Green),
                        ));
                    }
                    if f.removed > 0 {
                        spans.push(Span::styled(
                            format!("−{} ", f.removed),
                            Style::default().fg(Color::Red),
                        ));
                    }
                    if f.new {
                        spans.push(Span::styled("new", dim));
                    }
                    out.push(Line::from(spans));
                }
                for p in &s.other_files {
                    out.push(Line::from(vec![
                        Span::raw(format!("  {:<name_w$}  ", ellipsize(p, name_w))),
                        Span::styled("changed", dim),
                    ]));
                }
                match &s.check {
                    Some(c) if c.ok => out.push(Line::from(vec![
                        Span::styled("  checked ", dim),
                        Span::styled("✓ ", Style::default().fg(Color::Green)),
                        Span::styled(
                            ellipsize(&c.command, width.saturating_sub(14) as usize),
                            dim,
                        ),
                    ])),
                    Some(c) => out.push(Line::from(vec![
                        Span::styled("  check failed ", Style::default().fg(Color::Red)),
                        Span::styled(
                            ellipsize(
                                &format!("{} {}", c.command, c.status),
                                width.saturating_sub(18) as usize,
                            ),
                            dim,
                        ),
                    ])),
                    None if s.unverified => out.push(Line::from(Span::styled(
                        "  not verified: nothing ran after the last change",
                        Style::default().fg(Color::Yellow),
                    ))),
                    None => {}
                }
                if !s.files.is_empty() || !s.other_files.is_empty() {
                    out.push(Line::from(Span::styled("  /diff to review", dim)));
                }
            }
            Entry::Diff(lines) => {
                out.push(Line::default());
                for l in lines {
                    let style =
                        if l.starts_with("+++") || l.starts_with("---") || l.starts_with("diff ") {
                            Style::default().add_modifier(Modifier::BOLD)
                        } else if l.starts_with('+') {
                            Style::default().fg(Color::Green)
                        } else if l.starts_with('-') {
                            Style::default().fg(Color::Red)
                        } else if l.starts_with("@@") {
                            Style::default().fg(ACCENT)
                        } else {
                            dim
                        };
                    out.push(Line::from(Span::styled(
                        format!("  {}", ellipsize(l, width.saturating_sub(3) as usize)),
                        style,
                    )));
                }
            }
        }
    }
    out
}

/// Minimal markdown: headings bold, fenced code tinted, bullets kept.
fn render_markdownish(t: &str, width: u16) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut in_code = false;
    for line in t.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            out.extend(wrap(
                line,
                width,
                Style::default().fg(Color::Rgb(180, 200, 230)),
                "  │ ",
                "  │ ",
                Style::default().fg(Color::DarkGray),
            ));
        } else if let Some(h) = line.strip_prefix('#') {
            let h = h.trim_start_matches('#').trim();
            out.extend(wrap(
                h,
                width,
                Style::default().add_modifier(Modifier::BOLD),
                "  ",
                "  ",
                Style::default(),
            ));
        } else {
            let clean = line.replace("**", "");
            out.extend(wrap(
                &clean,
                width,
                Style::default(),
                "  ",
                "  ",
                Style::default(),
            ));
        }
    }
    out
}

fn draw_transcript(f: &mut Frame, app: &App, area: Rect) {
    let lines = transcript_lines(app, area.width.saturating_sub(1));
    let h = area.height as usize;
    let max_scroll = lines.len().saturating_sub(h);
    let scroll = (app.scroll as usize).min(max_scroll);
    let end = lines.len() - scroll;
    let start = end.saturating_sub(h);
    let visible: Vec<Line> = lines[start..end].to_vec();
    f.render_widget(Paragraph::new(visible), area);
    if scroll > 0 {
        let tag = format!(" ↓ {scroll} more (pgdn) ");
        let w = tag.len() as u16;
        let r = Rect {
            x: area.x + area.width.saturating_sub(w + 1),
            y: area.y + area.height - 1,
            width: w.min(area.width),
            height: 1,
        };
        f.render_widget(
            Paragraph::new(tag).style(Style::default().fg(Color::Black).bg(Color::Yellow)),
            r,
        );
    }
}

fn draw_rail(f: &mut Frame, app: &App, area: Rect) {
    let dim = Style::default().fg(Color::DarkGray);
    let mut lines: Vec<Line> = Vec::new();
    // Yeti: the rail's only animated region. Shown while working, waiting on
    // the human, or for a moment after a turn ends; the welcome banner has
    // the idle one (findings/10 §E).
    let pose = app.yeti_pose();
    let sprite = if pose == Pose::Idle {
        vec![]
    } else {
        yeti::lines(pose, app.graphics)
    };
    if !sprite.is_empty() {
        lines.push(Line::default());
        for row in sprite {
            let mut spans = vec![Span::raw("  ")];
            spans.extend(row.spans);
            lines.push(Line::from(spans));
        }
        lines.push(Line::default());
    }
    let pct = if app.context_window > 0 {
        app.context_tokens as f64 / app.context_window as f64
    } else {
        0.0
    };
    lines.push(Line::from(Span::styled(" context", dim)));
    lines.push(meter(pct, 26));
    lines.push(Line::from(Span::styled(
        format!(
            " {}K · cache {:.0}%",
            app.context_tokens / 1000,
            app.cache_hit * 100.0
        ),
        dim,
    )));
    lines.push(Line::default());
    lines.push(Line::from(vec![
        Span::styled(" spent ", dim),
        Span::raw(format!("${:.4}", app.session_cost)),
    ]));
    if let Some((who, spent, cap, frac)) = app.budget.as_ref().and_then(|b| b.binding()) {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(format!(" budget · {who}"), dim)));
        lines.push(meter(frac.min(1.0), 26));
        lines.push(Line::from(Span::styled(
            format!(" ${spent:.2} of ${cap:.2} · {:.0}%", frac * 100.0),
            if frac >= 0.8 {
                Style::default().fg(Color::Yellow)
            } else {
                dim
            },
        )));
    }
    lines.push(Line::default());
    if !app.todos.is_empty() {
        lines.push(Line::from(Span::styled(" plan", dim)));
        for t in &app.todos {
            lines.push(todo_line(t, 27));
        }
    }
    let block = Block::default().borders(Borders::LEFT).border_style(dim);
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn meter(frac: f64, w: usize) -> Line<'static> {
    let filled = ((frac.clamp(0.0, 1.0)) * w as f64).round() as usize;
    let color = if frac > 0.8 {
        Color::Red
    } else if frac > 0.5 {
        Color::Yellow
    } else {
        ACCENT
    };
    Line::from(vec![
        Span::raw(" "),
        Span::styled("█".repeat(filled), Style::default().fg(color)),
        Span::styled("░".repeat(w - filled), Style::default().fg(Color::DarkGray)),
    ])
}

fn todo_line(t: &hal_tools::TodoItem, w: usize) -> Line<'static> {
    let (mark, style) = match t.status.as_str() {
        "completed" => (
            "✓",
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::CROSSED_OUT),
        ),
        "in_progress" => (
            "▸",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        _ => ("○", Style::default()),
    };
    Line::from(vec![
        Span::styled(format!(" {mark} "), style),
        Span::styled(ellipsize(&t.content, w.saturating_sub(4)), style),
    ])
}

fn draw_todo_lines(f: &mut Frame, app: &App, area: Rect) {
    let lines: Vec<Line> = app
        .todos
        .iter()
        .take(area.height as usize)
        .map(|t| todo_line(t, area.width as usize))
        .collect();
    f.render_widget(Paragraph::new(lines), area);
}

fn draw_input(f: &mut Frame, app: &App, area: Rect) {
    let mode = app.mode.get();
    let color = mode_color(mode);
    let title = if app.busy && !app.queued.is_empty() {
        format!(" {} queued ", app.queued.len())
    } else {
        String::new()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if app.approval.is_some() {
            Color::DarkGray
        } else {
            color
        }))
        .title(title);
    let inner = block.inner(area);
    let (rows, (cx, cy)) = app.input.layout(inner.width.saturating_sub(2));
    let first_visible = (cy as usize + 1).saturating_sub(inner.height as usize);
    let lines: Vec<Line> = rows
        .iter()
        .enumerate()
        .skip(first_visible)
        .map(|(i, r)| {
            Line::from(vec![
                Span::styled(if i == 0 { "› " } else { "  " }, Style::default().fg(color)),
                Span::raw(r.clone()),
            ])
        })
        .collect();
    let placeholder = app.input.text.is_empty();
    f.render_widget(block, area);
    if placeholder {
        let hint = if app.busy {
            "working… type to queue a message, esc to interrupt"
        } else {
            "ask HAL to do something  (/help)"
        };
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("› ", Style::default().fg(color)),
                Span::styled(hint, Style::default().fg(Color::DarkGray)),
            ])),
            inner,
        );
    } else {
        f.render_widget(Paragraph::new(lines), inner);
    }
    if app.approval.is_none() {
        f.set_cursor_position((inner.x + 2 + cx, inner.y + cy - first_visible as u16));
    }
}

fn mode_color(m: Mode) -> Color {
    match m {
        Mode::Ask => Color::Gray,
        Mode::AcceptEdits => Color::Rgb(120, 170, 255),
        Mode::Plan => Color::Rgb(90, 200, 140),
        Mode::Auto => Color::Rgb(255, 170, 60),
    }
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let dim = Style::default().fg(Color::DarkGray);
    let mode = app.mode.get();
    let mut spans = Vec::new();
    // Below the rail width the yeti shrinks to a one-cell mark (findings/10 §E).
    if area.width < 112 && app.graphics != Tier::Off {
        let c = match app.yeti_pose() {
            Pose::Working(_) | Pose::Summit => ACCENT,
            Pose::Waiting => Color::Yellow,
            Pose::Error => Color::Red,
            Pose::Idle => Color::Rgb(238, 243, 248),
        };
        spans.push(Span::styled("▲ ", Style::default().fg(c)));
    }
    spans.extend([
        Span::styled(
            format!(" {} ", mode.label()),
            Style::default().fg(Color::Black).bg(mode_color(mode)),
        ),
        Span::styled(format!(" {} ", app.model), dim),
        Span::styled(format!("· ctx {}K ", app.context_tokens / 1000), dim),
        Span::styled(format!("· ${:.4} ", app.session_cost), dim),
        Span::styled(
            app.budget
                .as_ref()
                .and_then(|b| b.binding())
                .map(|(_, _, _, f)| format!("· budget {:.0}% ", f * 100.0))
                .unwrap_or_default(),
            if app
                .budget
                .as_ref()
                .and_then(|b| b.binding())
                .is_some_and(|b| b.3 >= 0.8)
            {
                Style::default().fg(Color::Yellow)
            } else {
                dim
            },
        ),
        Span::styled(
            if app.sandbox {
                "· sandbox "
            } else {
                "· no sandbox "
            },
            if app.sandbox {
                dim
            } else {
                Style::default().fg(Color::Yellow)
            },
        ),
    ]);
    if let Some((msg, at)) = &app.status_msg {
        if at.elapsed() < Duration::from_secs(4) {
            spans.push(Span::styled(
                format!("· {msg}"),
                Style::default().fg(Color::Yellow),
            ));
        }
    } else if app.busy {
        let secs = app.turn_started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let spin = if app.reduced_motion {
            "…"
        } else {
            SPINNER[(app.tick as usize) % SPINNER.len()]
        };
        spans.push(Span::styled(
            format!("· {spin} working {secs}s · esc to interrupt"),
            Style::default().fg(ACCENT),
        ));
    } else {
        spans.push(Span::styled(format!("· {}", mode_help(mode)), dim));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// One approval-diff line; words between EMPH markers (the words that
/// changed) are bold and underlined.
fn diff_line(l: &str, style: Style, max: usize) -> Line<'static> {
    use hal_core::agent::{EMPH_END, EMPH_START};
    let mut spans = vec![Span::raw("  ")];
    let mut used = 0usize;
    let mut emph = false;
    let mut cur = String::new();
    let flush = |cur: &mut String, emph: bool, spans: &mut Vec<Span<'static>>| {
        if !cur.is_empty() {
            let st = if emph {
                style.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                style
            };
            spans.push(Span::styled(std::mem::take(cur), st));
        }
    };
    for c in l.chars() {
        match c {
            EMPH_START => {
                flush(&mut cur, emph, &mut spans);
                emph = true;
            }
            EMPH_END => {
                flush(&mut cur, emph, &mut spans);
                emph = false;
            }
            _ => {
                if used + 1 >= max {
                    cur.push('…');
                    break;
                }
                cur.push(c);
                used += 1;
            }
        }
    }
    flush(&mut cur, emph, &mut spans);
    Line::from(spans)
}

fn draw_approval(f: &mut Frame, app: &App, area: Rect) {
    let Some(ap) = &app.approval else { return };
    let w = area.width.saturating_sub(4).min(90);
    let inner_w = w.saturating_sub(4);
    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(Span::styled(
        ap.summary.clone(),
        Style::default().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(Span::styled(
        format!("why it asks: {}", ap.reason),
        Style::default().fg(Color::Yellow),
    )));
    lines.push(Line::default());
    for l in ap.detail.lines().take(14) {
        let style = if l.starts_with("+ ") {
            Style::default().fg(Color::Green)
        } else if l.starts_with("- ") {
            Style::default().fg(Color::Red)
        } else {
            Style::default().fg(Color::Rgb(180, 200, 230))
        };
        lines.push(diff_line(l, style, inner_w as usize - 2));
    }
    if ap.detail.lines().count() > 14 {
        lines.push(Line::from(Span::styled(
            format!("  … +{} lines", ap.detail.lines().count() - 14),
            Style::default().fg(Color::DarkGray),
        )));
    }
    lines.push(Line::default());
    let opts = [
        "Yes, once".to_string(),
        format!("Yes, allow {} for this session", ap.grant.describe()),
        if app.input.text.trim().is_empty() {
            "No, tell HAL what to do instead (type, then esc)".to_string()
        } else {
            format!("No: \"{}\"", app.input.text.trim())
        },
    ];
    for (i, o) in opts.iter().enumerate() {
        let sel = i == ap.selected;
        let style = if sel {
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} {} ", if sel { "›" } else { " " }, i + 1),
                Style::default().fg(ACCENT),
            ),
            Span::styled(ellipsize(o, inner_w as usize - 5), style),
        ]));
    }
    let h = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));
    let r = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + area.height.saturating_sub(h + 6),
        width: w,
        height: h,
    };
    f.render_widget(Clear, r);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Yellow))
        .title(Span::styled(
            " HAL needs approval ",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    f.render_widget(Paragraph::new(lines).block(block), r);
}

/// Command list floating just above the input box.
fn draw_palette(f: &mut Frame, app: &App, items: &[crate::palette::Item], input: Rect) {
    let max_rows = 8usize;
    let rows = items.len().clamp(1, max_rows);
    let h = rows as u16 + 2;
    if input.y < h {
        return;
    }
    let w = input.width.min(76);
    let r = Rect {
        x: input.x,
        y: input.y - h,
        width: w,
        height: h,
    };
    let sel = app.palette_sel.min(items.len().saturating_sub(1));
    // Keep the selection in view.
    let start = sel.saturating_sub(max_rows - 1);
    let mut lines: Vec<Line> = Vec::new();
    if items.is_empty() {
        lines.push(Line::from(Span::styled(
            " no matching command · esc to close",
            Style::default().fg(Color::DarkGray),
        )));
    }
    for (i, it) in items.iter().enumerate().skip(start).take(max_rows) {
        let selected = i == sel;
        let base = if selected {
            Style::default().bg(Color::Rgb(30, 60, 90))
        } else {
            Style::default()
        };
        let label = format!(" {:<14}", format!("{} {}", it.label, it.hint).trim_end());
        let used = label.chars().count() + 1;
        lines.push(Line::from(vec![
            Span::styled(label, base.fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(" ", base),
            Span::styled(
                ellipsize(&it.desc, (w as usize).saturating_sub(used + 3)),
                base.fg(Color::Gray),
            ),
            Span::styled(
                " ".repeat((w as usize).saturating_sub(used + 2 + it.desc.chars().count())),
                base,
            ),
        ]));
    }
    f.render_widget(Clear, r);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(Span::styled(
            " ↑↓ select · tab complete · enter run · esc close ",
            Style::default().fg(Color::DarkGray),
        ));
    f.render_widget(Paragraph::new(lines).block(block), r);
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal_policy::ModeCell;
    use ratatui::{Terminal, backend::TestBackend};

    fn render(app: &App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, app)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn renders_at_80_and_112_columns() {
        let mut app = App::new(
            ModeCell::default(),
            "claude-opus-5-5".into(),
            "anthropic".into(),
            true,
            "/w",
            None,
        );
        app.begin_turn("fix the bug");
        app.entries.push(Entry::Assistant(
            "Looking at **main.rs**\n```\nfn main() {}\n```".into(),
        ));
        app.entries.push(Entry::Tool {
            id: "1".into(),
            summary: "bash: cargo test".into(),
            status: ToolStatus::Ok,
            preview: "[exit=0]".into(),
            ms: 12,
        });
        app.todos = vec![hal_tools::TodoItem {
            content: "reproduce".into(),
            status: "in_progress".into(),
        }];
        let s80 = render(&app, 80, 24);
        assert!(s80.contains("› fix the bug"));
        assert!(s80.contains("bash: cargo test"));
        assert!(s80.contains("fn main()"));
        assert!(!s80.contains("context"), "no rail under 112 cols");
        let s112 = render(&app, 112, 30);
        assert!(s112.contains("context") && s112.contains("plan"));
        assert!(s112.contains("▸ reproduce"));
    }

    #[test]
    fn slash_palette_renders_above_input() {
        let mut app = App::new(
            ModeCell::default(),
            "m".into(),
            "b".into(),
            true,
            "/w",
            None,
        );
        app.input.insert_str("/");
        let s = render(&app, 100, 30);
        assert!(
            s.contains("/help") && s.contains("/mode <mode>") && s.contains("tab complete"),
            "{s}"
        );
    }

    #[test]
    fn approval_dialog_shows_command_and_grant() {
        let mut app = App::new(
            ModeCell::default(),
            "m".into(),
            "b".into(),
            false,
            "/w",
            None,
        );
        let (tx, _rx) = tokio::sync::oneshot::channel();
        app.approval = Some(crate::app::Approval {
            summary: "bash: npm install".into(),
            reason: "runs outside the sandbox".into(),
            detail: "npm install --save-dev vitest".into(),
            grant: hal_policy::Grant {
                tool: "bash".into(),
                pattern: Some("npm install*".into()),
            },
            reply: Some(tx),
            selected: 0,
        });
        let s = render(&app, 100, 30);
        assert!(s.contains("HAL needs approval"));
        assert!(s.contains("npm install --save-dev vitest"));
        assert!(s.contains("bash `npm install*`"));
    }
}
