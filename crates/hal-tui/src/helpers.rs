//! The helpers of a running `delegate` call (`/batch`), as the summit view
//! shows them: what each does and has spent, and stopping a single one.

use crate::live::args_from_summary;
use hal_core::delegate::HelperStops;
use hal_core::{EndReason, HelperInfo, HelperResult};
use hal_ui::model::{Sherpa, SherpaDone, pose_for_tool};
use hal_ui::sprites::Pose;

pub struct Helpers {
    /// The tool call's id; approvals carry it (`call/helper/…`).
    id: String,
    pub rows: Vec<Sherpa>,
    names: Vec<String>,
    tokens: Vec<u64>,
    stops: HelperStops,
}

/// "$0.12 · 34k tok"; only tokens when nothing was charged (local models).
pub fn spend(cost: f64, tokens: u64) -> String {
    let tok = match tokens {
        0 => return String::new(),
        n if n < 1_000 => format!("{n} tok"),
        n if n < 1_000_000 => format!("{}k tok", (n + 500) / 1_000),
        n => format!("{:.1}M tok", n as f64 / 1e6),
    };
    if cost <= 0.0 {
        tok
    } else if cost < 0.1 {
        format!("${cost:.3} · {tok}")
    } else {
        format!("${cost:.2} · {tok}")
    }
}

impl Helpers {
    pub fn new(id: String, helpers: &[HelperInfo], stops: HelperStops) -> Self {
        let rows = helpers
            .iter()
            .enumerate()
            .map(|(i, h)| Sherpa {
                label: format!("s{}", i + 1),
                dataset: h.label.chars().take(20).collect(),
                progress: 0.02,
                activity: if h.waits {
                    "waiting for its turn".into()
                } else if h.files.is_empty() {
                    "reading only".into()
                } else {
                    format!("owns {}", h.files.join(", "))
                },
                pose: Pose::Think,
                spend: String::new(),
                model: h.model.clone().unwrap_or_default(),
                focused: false,
            })
            .collect();
        Self {
            id,
            rows,
            names: helpers.iter().map(|h| h.label.clone()).collect(),
            tokens: vec![0; helpers.len()],
            stops,
        }
    }

    pub fn progress(&mut self, index: usize, steps: u32, tool: &str, activity: &str) {
        // A step already under way when it was stopped isn't news.
        if !self.stops.running(index) {
            return;
        }
        if let Some(h) = self.rows.get_mut(index) {
            // Steps toward the cap, eased: early steps climb fastest.
            h.progress = (1.0 - 1.0 / (1.0 + steps as f64 / 8.0)).min(0.95);
            h.pose = pose_for_tool(tool);
            h.activity = args_from_summary(tool, activity);
        }
    }

    /// New totals for a helper; returns the tokens added since the last.
    pub fn usage(&mut self, index: usize, model: Option<String>, cost: f64, tokens: u64) -> u64 {
        let Some(h) = self.rows.get_mut(index) else {
            return 0;
        };
        h.spend = spend(cost, tokens);
        h.model = model.unwrap_or_default();
        let before = std::mem::replace(&mut self.tokens[index], tokens);
        tokens.saturating_sub(before)
    }

    /// Choose the next helper that can still be stopped.
    pub fn focus_next(&mut self) {
        let n = self.rows.len();
        let from = self.focus().map_or(0, |i| i + 1);
        let next = (0..n)
            .map(|k| (from + k) % n)
            .find(|&i| self.stops.running(i));
        for (i, h) in self.rows.iter_mut().enumerate() {
            h.focused = Some(i) == next;
        }
    }

    pub fn focus(&self) -> Option<usize> {
        self.rows.iter().position(|h| h.focused)
    }

    /// The helper an approval prompt belongs to.
    pub fn asking(&self, approval: &str) -> Option<usize> {
        let rest = approval.strip_prefix(&self.id)?.strip_prefix('/')?;
        rest.split('/').next()?.parse().ok()
    }

    pub fn running(&self, index: usize) -> bool {
        self.stops.running(index)
    }

    /// Stop one helper; returns what to tell the user.
    pub fn stop(&mut self, index: usize) -> String {
        let stopped = self.stops.stop(index);
        let Some(h) = self.rows.get_mut(index) else {
            return String::new();
        };
        h.focused = false;
        if stopped {
            h.activity = "you stopped it".into();
            h.pose = Pose::Think;
            format!("stopped {} · the others go on", self.names[index])
        } else {
            format!("{} is already done", self.names[index])
        }
    }
}

/// The finished block: a line of totals, and each helper with its share.
pub fn done(results: &[HelperResult], ms: u64) -> (String, Vec<SherpaDone>) {
    let rows = results
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut name = r.label.clone();
            if r.stopped {
                name.push_str(" (you stopped it)");
            } else if r.reason != EndReason::Done {
                name.push_str(" (stopped)");
            }
            for extra in [
                spend(r.cost_usd, r.tokens),
                r.model.clone().unwrap_or_default(),
            ] {
                if !extra.is_empty() {
                    name.push_str(&format!(" · {extra}"));
                }
            }
            SherpaDone {
                label: format!("s{}", i + 1),
                name,
                ok: r.reason == EndReason::Done && !r.stopped,
            }
        })
        .collect();
    let secs = ms / 1000;
    let took = if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    };
    let mut note = format!("{} helpers · {took}", results.len());
    let all = spend(
        results.iter().map(|r| r.cost_usd).sum(),
        results.iter().map(|r| r.tokens).sum(),
    );
    if !all.is_empty() {
        note.push_str(&format!(" · {all}"));
    }
    (note, rows)
}
