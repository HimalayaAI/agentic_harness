//! How far a research or improvement run is, and how long it still takes.
//!
//! The run saves which units (test cases, scoring runs, rounds of thinking)
//! it has going and how long earlier ones took. The line is worked out by
//! whoever shows it, so a panel in another process counts down too. Every
//! estimate comes from times measured in this run; without any, none is
//! given.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Unix time in seconds.
pub fn unix() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// The step a run is at. A unit is named `kind/what`; units of one kind can
/// stand in for each other when only some were measured.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// In words: "scoring the current playbook".
    pub what: String,
    /// What one unit is called: "case", "run", or empty for a single one.
    pub unit: String,
    /// Units in one pass, and passes over them.
    pub per_pass: usize,
    pub passes: usize,
    /// Units that run at the same time.
    pub parallel: usize,
    pub waiting: Vec<String>,
    /// Running now, with the time each started.
    pub running: Vec<(String, f64)>,
    /// Nothing comes after it.
    #[serde(default)]
    pub last: bool,
}

/// How often a unit was measured, and its seconds in total.
pub type Times = BTreeMap<String, (u32, f64)>;

fn kind(unit: &str) -> &str {
    unit.split('/').next().unwrap_or(unit)
}

/// Seconds a unit takes: its own average, or else the average of others of
/// its kind once two different ones were measured (one says little, because
/// cases differ).
pub fn expect(times: &Times, unit: &str) -> Option<f64> {
    let avg = |(n, s): &(u32, f64)| s / f64::from((*n).max(1));
    if let Some(t) = times.get(unit) {
        return Some(avg(t));
    }
    let like: Vec<f64> = times
        .iter()
        .filter(|(k, _)| kind(k) == kind(unit))
        .map(|(_, t)| avg(t))
        .collect();
    (like.len() >= 2).then(|| like.iter().sum::<f64>() / like.len() as f64)
}

/// Seconds for this much work, `parallel` at a time: never less than the
/// longest part.
fn spread_over(parts: &[f64], parallel: usize) -> f64 {
    let lanes = parallel.clamp(1, parts.len().max(1)) as f64;
    let longest = parts.iter().copied().fold(0.0, f64::max);
    (parts.iter().sum::<f64>() / lanes).max(longest)
}

/// Seconds one pass over these units takes.
pub fn pass(times: &Times, units: &[String], parallel: usize) -> Option<f64> {
    let parts: Option<Vec<f64>> = units.iter().map(|u| expect(times, u)).collect();
    Some(spread_over(&parts?, parallel))
}

impl Step {
    pub fn new(what: &str, unit: &str, one_pass: &[String], passes: usize, par: usize) -> Self {
        Self {
            what: what.into(),
            unit: unit.into(),
            per_pass: one_pass.len(),
            passes,
            parallel: par.max(1),
            waiting: (0..passes).flat_map(|_| one_pass.to_vec()).collect(),
            running: vec![],
            last: false,
        }
    }

    pub fn start(&mut self, unit: &str, now: f64) {
        if let Some(i) = self.waiting.iter().position(|w| w == unit) {
            self.waiting.remove(i);
        }
        self.running.push((unit.into(), now));
    }

    /// Seconds the unit took, if it was running.
    pub fn finish(&mut self, unit: &str, now: f64) -> Option<f64> {
        let i = self.running.iter().position(|(r, _)| r == unit)?;
        let (_, t) = self.running.remove(i);
        Some((now - t).max(0.0))
    }

    /// Seconds until this step is done, or None without a basis.
    pub fn left(&self, times: &Times, now: f64) -> Option<f64> {
        let mut parts = vec![];
        for (u, t) in &self.running {
            let gone = (now - t).max(0.0);
            // One that takes longer than expected isn't nearly done.
            parts.push(expect(times, u)?.max(gone * 1.25) - gone);
        }
        for u in &self.waiting {
            parts.push(expect(times, u)?);
        }
        Some(spread_over(&parts, self.parallel))
    }

    /// "scoring the current playbook: case 3 of 6, about 5 min left"
    pub fn line(&self, times: &Times, now: f64) -> String {
        let mut s = self.what.clone();
        let total = self.per_pass * self.passes;
        if !self.unit.is_empty() && total > 0 {
            let done = total.saturating_sub(self.waiting.len() + self.running.len());
            let (at, of) = (done.min(total - 1), self.per_pass);
            let (pass, i) = (at / of + 1, at % of);
            s.push_str(&match self.parallel {
                _ if done == total => ": done".to_string(),
                1 if of == 1 => format!(": {} {pass} of {}", self.unit, self.passes),
                1 => format!(": {} {} of {of}", self.unit, i + 1),
                _ => format!(": {i} of {of} {}s done", self.unit),
            });
            if of > 1 && self.passes > 1 && done < total {
                s.push_str(&format!(", pass {pass} of {}", self.passes));
            }
        }
        if let Some(l) = self.left(times, now).filter(|_| !self.idle()) {
            s.push_str(&format!(", {} left", about(l)));
        }
        s
    }

    fn idle(&self) -> bool {
        self.waiting.is_empty() && self.running.is_empty()
    }
}

/// A rough duration in words.
pub fn about(secs: f64) -> String {
    let m = secs / 60.0;
    if secs < 50.0 {
        "under a minute".into()
    } else if m < 90.0 {
        format!("about {:.0} min", m.max(1.0))
    } else {
        format!("about {:.1} h", m / 60.0)
    }
}

/// Where a foreground run writes its progress: one line kept up to date on
/// a terminal, a line now and then in a log file.
pub struct Console {
    tty: bool,
    last: std::sync::Mutex<Option<std::time::Instant>>,
}

/// In a log file, a long step is mentioned this often.
const LOG_EVERY: std::time::Duration = std::time::Duration::from_secs(300);

impl Default for Console {
    fn default() -> Self {
        use std::io::IsTerminal;
        Self {
            tty: std::io::stderr().is_terminal(),
            last: Default::default(),
        }
    }
}

impl Console {
    /// A line that stays.
    pub fn say(&self, text: &str) {
        *self.last.lock().unwrap() = Some(std::time::Instant::now());
        let clear = if self.tty { "\r\x1b[2K" } else { "" };
        eprintln!("{clear}{text}");
    }

    /// Take the unfinished line away.
    pub fn clear(&self) {
        if self.tty {
            eprint!("\r\x1b[2K");
        }
    }

    /// The current progress. `text` is only asked for when it's shown.
    pub fn update(&self, text: impl FnOnce() -> String) {
        use std::io::Write;
        if self.tty {
            // Longer than the terminal it would wrap, and pile up.
            let w = crossterm::terminal::size().map_or(80, |(w, _)| w as usize);
            let line: String = text().chars().take(w.saturating_sub(1)).collect();
            eprint!("\r\x1b[2K{line}");
            let _ = std::io::stderr().flush();
            return;
        }
        let due = {
            let mut last = self.last.lock().unwrap();
            let due = last.is_none_or(|t| t.elapsed() >= LOG_EVERY);
            if due {
                *last = Some(std::time::Instant::now());
            }
            due
        };
        if due {
            eprintln!("{}  {}", chrono::Local::now().format("%H:%M:%S"), text());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(n: &[&str]) -> Vec<String> {
        n.iter().map(|x| format!("case/{x}")).collect()
    }

    /// Run a unit for `secs` and note how long it took.
    fn run(s: &mut Step, t: &mut Times, u: &str, from: f64, secs: f64) {
        s.start(u, from);
        let took = s.finish(u, from + secs).unwrap();
        let e = t.entry(u.into()).or_default();
        *e = (e.0 + 1, e.1 + took);
    }

    #[test]
    fn no_estimate_before_there_is_a_basis_then_one_from_this_run() {
        let mut t = Times::new();
        let mut s = Step::new("scoring", "case", &units(&["a", "b", "c", "d"]), 2, 1);
        assert_eq!(s.line(&t, 0.0), "scoring: case 1 of 4, pass 1 of 2");
        run(&mut s, &mut t, "case/a", 0.0, 60.0);
        // One case says nothing about the others.
        assert_eq!(s.line(&t, 60.0), "scoring: case 2 of 4, pass 1 of 2");
        run(&mut s, &mut t, "case/b", 60.0, 180.0);
        // c, d, then a (1), b (3), c, d again; unknown ones take 2 min.
        assert_eq!(s.left(&t, 240.0), Some(12.0 * 60.0));
        assert_eq!(
            s.line(&t, 240.0),
            "scoring: case 3 of 4, pass 1 of 2, about 12 min left"
        );
        // It counts down while c runs, and a slow one pushes the end out.
        s.start("case/c", 240.0);
        assert_eq!(s.left(&t, 300.0), Some(11.0 * 60.0));
        assert!(s.left(&t, 240.0 + 600.0).unwrap() > 11.0 * 60.0);
        // A pass that was measured uses each case's own time.
        assert_eq!(pass(&t, &units(&["a", "b"]), 1), Some(240.0));
    }

    #[test]
    fn parallel_cases_share_the_time_but_not_below_the_longest() {
        let mut t = Times::new();
        for (u, s) in [("a", 60.0), ("b", 60.0), ("c", 60.0), ("d", 300.0)] {
            t.insert(format!("case/{u}"), (1, s));
        }
        let all = units(&["a", "b", "c", "d"]);
        assert_eq!(pass(&t, &all, 1), Some(480.0));
        assert_eq!(pass(&t, &all, 4), Some(300.0));
        assert_eq!(pass(&t, &all[..3], 2), Some(90.0));
        let mut s = Step::new("scoring", "case", &all, 1, 4);
        for u in &all {
            s.start(u, 0.0);
        }
        s.finish("case/a", 60.0);
        assert_eq!(
            s.line(&t, 60.0),
            "scoring: 1 of 4 cases done, about 4 min left"
        );
    }

    #[test]
    fn single_units_and_scoring_runs_read_well() {
        let mut t = Times::new();
        let one = vec!["score".to_string()];
        let mut s = Step::new("scoring the unchanged code", "run", &one, 2, 1);
        assert_eq!(s.line(&t, 0.0), "scoring the unchanged code: run 1 of 2");
        run(&mut s, &mut t, "score", 0.0, 7200.0);
        assert_eq!(
            s.line(&t, 7200.0),
            "scoring the unchanged code: run 2 of 2, about 2.0 h left"
        );
        run(&mut s, &mut t, "score", 7200.0, 7200.0);
        assert_eq!(s.line(&t, 1e5), "scoring the unchanged code: done");
        let idea = Step::new("round 1: trying an idea", "", &["idea".into()], 1, 1);
        assert_eq!(idea.line(&t, 0.0), "round 1: trying an idea");
        t.insert("idea".into(), (1, 20.0));
        assert_eq!(
            idea.line(&t, 0.0),
            "round 1: trying an idea, under a minute left"
        );
    }
}
