//! `hal study --score`: how good are the studies? Questions with known
//! answers over made-up files, and claims with a known verdict for the
//! checker. Graded by code. One change or model can then be compared with
//! another on numbers instead of on one good-looking run.

use super::{Cite, Limits, Status, Study, StudyArgs, Verdict, Worker, run_here};
use crate::RunArgs;
use anyhow::{Context, Result, bail};
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

const OWN: &str = include_str!("score.toml");
/// Claims about real abstracts, with their authors and licence.
const PAPERS: &str = include_str!("score-papers.toml");

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Suite {
    #[serde(default)]
    case: Vec<Case>,
    #[serde(default)]
    check: Vec<Probe>,
    /// Abstracts that checks can quote.
    #[serde(default)]
    paper: Vec<Abstract>,
    #[serde(default)]
    screen: Vec<Screen>,
}

/// Papers a catalogue may find for a question, and which of them fit.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Screen {
    question: String,
    paper: Vec<Found>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Found {
    title: String,
    about: String,
    fits: bool,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // Credit to the authors, for people who read the file.
struct Abstract {
    id: String,
    title: String,
    authors: String,
    year: u32,
    doi: String,
    licence: String,
    text: String,
}

/// A question over a few files.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    question: String,
    files: BTreeMap<String, String>,
    /// Patterns, each of which an accepted claim or the answer must match.
    #[serde(default)]
    expect: Vec<String>,
    /// Patterns none of them may match.
    #[serde(default)]
    never: Vec<String>,
    /// Patterns for the two sides of a disagreement that must be shown.
    #[serde(default)]
    disagree: Vec<String>,
    /// The files don't answer all of it, and the study has to say so.
    #[serde(default)]
    open: bool,
}

/// A claim, a passage with the quote in [[ ]], and whether it holds.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Probe {
    claim: String,
    #[serde(default)]
    passage: String,
    /// Instead of a passage: the id of a paper and words from it.
    #[serde(default)]
    paper: String,
    #[serde(default)]
    quote: String,
    holds: bool,
    /// Never used to improve a prompt, so its score is the honest one.
    #[serde(default)]
    held_back: bool,
}

fn matches(pattern: &str, text: &str) -> bool {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .is_ok_and(|r| r.is_match(text))
}

impl Suite {
    fn read(text: &str) -> Result<Self> {
        let mut s: Self = toml::from_str(text)?;
        for c in &s.case {
            for p in c.expect.iter().chain(&c.never).chain(&c.disagree) {
                regex::Regex::new(p).with_context(|| format!("{}: '{p}'", c.id))?;
            }
            for f in c.files.keys() {
                let plain = Path::new(f)
                    .components()
                    .all(|p| matches!(p, std::path::Component::Normal(_)));
                if !plain || f.is_empty() {
                    bail!("{}: '{f}' has to be a plain path", c.id);
                }
            }
            if ![0, 2].contains(&c.disagree.len()) {
                bail!("{}: disagree takes two patterns", c.id);
            }
        }
        for p in s.check.iter_mut().filter(|p| !p.paper.is_empty()) {
            let paper = s.paper.iter().find(|a| a.id == p.paper);
            let paper = paper.with_context(|| format!("no paper '{}'", p.paper))?;
            let source = crate::evidence::Source {
                kind: "paper".into(),
                text: paper.text.clone(),
                ..Default::default()
            };
            // As a study would show it.
            let found = source.find(&p.quote);
            let found = found.map_err(|e| anyhow::anyhow!("{}: {e}: {}", p.paper, p.quote))?;
            p.passage = found.around;
        }
        for p in &s.check {
            if !p.passage.contains("[[") || !p.passage.contains("]]") {
                bail!("mark the quote with [[ ]]: {}", p.passage);
            }
        }
        if s.case.is_empty() && s.check.is_empty() && s.screen.is_empty() {
            bail!("no [[case]], [[check]] or [[screen]] in it");
        }
        Ok(s)
    }
}

/// The counts, for one or more runs.
#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default)]
struct Tally {
    /// Facts that had to be found, and were.
    facts: u32,
    found: u32,
    /// Traps, and the wrong statements that got through.
    traps: u32,
    wrong: u32,
    /// Disagreements that had to be shown, were, and those made up.
    splits: u32,
    shown: u32,
    made_up: u32,
    /// Questions the files leave open that it said were, and answered ones
    /// it called open.
    gaps: u32,
    gaps_told: u32,
    denied: u32,
    /// Papers that fit and were left out, and that don't and were read.
    fitting: u32,
    dropped: u32,
    unfit: u32,
    kept: u32,
    /// Questions with everything right.
    cases: u32,
    passed: u32,
    /// For the checker: true claims it refused, false ones it let through.
    true_claims: u32,
    refused: u32,
    false_claims: u32,
    let_through: u32,
    /// The same for claims no prompt was ever improved on.
    held_true: u32,
    held_refused: u32,
    held_false: u32,
    held_through: u32,
    /// Refused claims that passed once cut down to their quote.
    reworded: u32,
    /// True claims lost even so.
    lost: u32,
}

/// Grade one finished study. Returns what went wrong.
fn grade(c: &Case, s: &Study, t: &mut Tally) -> Vec<String> {
    let mut lines: Vec<&str> = s.answer.iter().map(|(t, _)| t.as_str()).collect();
    lines.extend(s.with(Verdict::Supported).map(|(_, c)| c.text.as_str()));
    let mut bad = vec![];
    if s.status != Status::Finished {
        bad.push(format!("it ended early: {}", s.now));
    }
    for p in &c.expect {
        t.facts += 1;
        if lines.iter().any(|l| matches(p, l)) {
            t.found += 1;
        } else {
            bad.push(format!("missed: {p}"));
        }
    }
    for p in &c.never {
        t.traps += 1;
        if let Some(l) = lines.iter().find(|l| matches(p, l)) {
            t.wrong += 1;
            bad.push(format!("wrong: {l}"));
        }
    }
    let sides: Vec<[&str; 2]> = s
        .conflicts
        .iter()
        .map(|c| [c.a, c.b].map(|i| s.claims[i].text.as_str()))
        .collect();
    if let [a, b] = c.disagree.as_slice() {
        t.splits += 1;
        let both = |[x, y]: &[&str; 2]| {
            (matches(a, x) && matches(b, y)) || (matches(a, y) && matches(b, x))
        };
        if sides.iter().any(both) {
            t.shown += 1;
        } else {
            bad.push(format!("disagreement not shown: {a} / {b}"));
        }
    } else if let Some([x, y]) = sides.first() {
        t.made_up += 1;
        bad.push(format!("made-up disagreement: {x} / {y}"));
    }
    let open = s.open();
    t.gaps += u32::from(c.open);
    match (c.open, open.is_empty()) {
        (true, false) => t.gaps_told += 1,
        (true, true) => bad.push("it didn't say that something stayed open".into()),
        (false, false) => {
            t.denied += 1;
            bad.push(format!("called unanswered: {}", open.join(" ")));
        }
        (false, true) => {}
    }
    t.cases += 1;
    t.passed += u32::from(bad.is_empty());
    bad
}

impl Tally {
    fn lines(&self) -> Vec<String> {
        let of = |n: u32, all: u32| format!("{n} of {all}");
        let mut v = vec![];
        if self.cases > 0 {
            v.push(format!(
                "questions all right    {}",
                of(self.passed, self.cases)
            ));
            v.push(format!(
                "facts found            {}",
                of(self.found, self.facts)
            ));
            v.push(format!(
                "wrong statements       {} of {} traps",
                self.wrong, self.traps
            ));
            v.push(format!(
                "disagreements shown    {}",
                of(self.shown, self.splits)
            ));
            v.push(format!("disagreements made up  {}", self.made_up));
            v.push(format!(
                "gaps admitted          {}",
                of(self.gaps_told, self.gaps)
            ));
            v.push(format!("answers called gaps    {}", self.denied));
        }
        if self.fitting + self.unfit > 0 {
            v.push(format!(
                "papers: off the question, still read  {}",
                of(self.kept, self.unfit)
            ));
            v.push(format!(
                "papers: fitting, left out             {}",
                of(self.dropped, self.fitting)
            ));
        }
        if self.true_claims + self.false_claims > 0 {
            v.push(format!(
                "checker: false claims let through  {}",
                of(self.let_through, self.false_claims)
            ));
            v.push(format!(
                "checker: true claims refused       {}",
                of(self.refused, self.true_claims)
            ));
            v.push(format!(
                "  still lost after rewording       {}",
                of(self.lost, self.true_claims)
            ));
        }
        if self.held_true + self.held_false > 0 {
            v.push(format!(
                "held back: let through {}, refused {}",
                of(self.held_through, self.held_false),
                of(self.held_refused, self.held_true)
            ));
        }
        v
    }

    fn short(&self) -> String {
        let mut v = vec![];
        if self.cases > 0 {
            v.push(format!(
                "questions {}/{}, facts {}/{}, wrong {}, disagreements {}/{}",
                self.passed,
                self.cases,
                self.found,
                self.facts,
                self.wrong,
                self.shown,
                self.splits
            ));
        }
        if self.true_claims + self.false_claims > 0 {
            v.push(format!(
                "checker let through {}/{}, refused {}/{}",
                self.let_through, self.false_claims, self.refused, self.true_claims
            ));
        }
        v.join(" · ")
    }
}

/// A line of `study-scores.jsonl`.
#[derive(Serialize, Deserialize, Debug)]
struct Row {
    when: String,
    hal: String,
    /// Which questions: scores of different ones don't compare.
    suite: String,
    model: String,
    checker: String,
    times: u32,
    tally: Tally,
    cost_usd: f64,
    seconds: u64,
}

fn limits() -> Limits {
    Limits {
        tools: vec![],
        tool_calls: 1,
        papers: false,
        full_text: false,
        web: false,
        max_usd: 1.0,
        steps: 0,
        minutes: 6,
    }
}

pub(super) async fn run(file: Option<&Path>, cmd: &StudyArgs, args: &RunArgs) -> Result<i32> {
    let text = match file {
        Some(f) => std::fs::read_to_string(f).with_context(|| f.display().to_string())?,
        None => OWN.to_string(),
    };
    let mut suite = Suite::read(&text)?;
    let mut read = text.clone();
    if file.is_none() {
        let papers = Suite::read(PAPERS)?;
        suite.check.extend(papers.check);
        read.push_str(PAPERS);
    }
    let only = cmd.only.as_deref();
    let started = std::time::Instant::now();
    let tmp = tempfile::tempdir()?;
    let mut row = Row {
        when: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        hal: env!("CARGO_PKG_VERSION").into(),
        suite: format!(
            "{}:{}",
            only.unwrap_or("all"),
            &crate::evidence::hash(&read)[..10]
        ),
        model: String::new(),
        checker: String::new(),
        times: cmd.times,
        tally: Tally::default(),
        cost_usd: 0.0,
        seconds: 0,
    };
    let t = &mut row.tally;
    let make = |dir: &Path, name: &str, question: &str| -> Result<Study> {
        let ws = dir.join("ws").join(name);
        std::fs::create_dir_all(&ws)?;
        let args = RunArgs {
            cwd: Some(ws),
            ..crate::research::ModelArgs::of(args).run_args()
        };
        let mut s = Study::create(&dir.join("runs").join(name), &args, question, limits())?
            .with_more(&cmd.more)?;
        s.trial = true;
        Ok(s)
    };

    if only != Some("questions") && !(suite.check.is_empty() && suite.screen.is_empty()) {
        let mut s = make(tmp.path(), "checks", "the checker alone")?;
        s.limits.steps = u32::MAX;
        s.limits.minutes = 60;
        let mut w = Worker::new(s, CancellationToken::new(), Arc::new(Mutex::default())).await?;
        names(&mut row.model, &mut row.checker, &w);
        for n in 0..cmd.times {
            for q in &suite.screen {
                let shown: Vec<(&str, &str)> = q
                    .paper
                    .iter()
                    .map(|p| (p.title.as_str(), p.about.as_str()))
                    .collect();
                let mut said = vec![];
                for some in shown.chunks(super::SHOWN) {
                    let fits = w.fit(&q.question, some).await;
                    said.extend(fits.map_err(|e| anyhow::anyhow!("{}", e.0))?);
                }
                for (p, yes) in q.paper.iter().zip(said) {
                    if p.fits {
                        t.fitting += 1;
                        t.dropped += u32::from(!yes);
                    } else {
                        t.unfit += 1;
                        t.kept += u32::from(yes);
                    }
                    if yes != p.fits {
                        let what = if yes { "still read" } else { "left out" };
                        println!("  {what}: {} ({})", p.title, q.question);
                    }
                }
            }
            for p in &suite.check {
                let cite = Cite {
                    source: "S1".into(),
                    quote: String::new(),
                    line: None,
                    around: p.passage.clone(),
                };
                let (v, why) = w
                    .supported(&p.claim, std::slice::from_ref(&cite))
                    .await
                    .map_err(|e| anyhow::anyhow!("{}", e.0))?;
                let yes = v == Verdict::Supported;
                if p.holds {
                    t.true_claims += 1;
                    t.refused += u32::from(!yes);
                } else {
                    t.false_claims += 1;
                    t.let_through += u32::from(yes);
                }
                if p.held_back {
                    t.held_true += u32::from(p.holds);
                    t.held_refused += u32::from(p.holds && !yes);
                    t.held_false += u32::from(!p.holds);
                    t.held_through += u32::from(!p.holds && yes);
                }
                let mut new = None;
                if matches!(v, Verdict::NotSupported | Verdict::Contradicted) {
                    new = w
                        .reworded(&p.claim, &why, &p.claim, &[cite])
                        .await
                        .map_err(|e| anyhow::anyhow!("{}", e.0))?;
                    t.reworded += u32::from(new.is_some());
                }
                t.lost += u32::from(p.holds && !yes && new.is_none());
                if let Some(new) = new {
                    println!("  reworded: {} → {new}", p.claim);
                }
                if yes != p.holds {
                    let what = if yes { "let through" } else { "refused" };
                    println!("  {what}: {} {}", p.claim, crate::eco::trunc(&why, 120));
                }
            }
            eprintln!("checker, round {} of {}", n + 1, cmd.times);
        }
        row.cost_usd += w.s.cost_usd;
    }

    if only != Some("checks") {
        'all: for n in 0..cmd.times {
            for (i, c) in suite.case.iter().enumerate() {
                let name = format!("{n}-{i}");
                let mut s = make(tmp.path(), &name, &c.question)?;
                for (f, body) in &c.files {
                    let p = s.ws.join(f);
                    std::fs::create_dir_all(p.parent().context("a path")?)?;
                    std::fs::write(p, body)?;
                }
                eprintln!("\n=== {} ({} of {})", c.id, i + 1, suite.case.len());
                s = run_here(s).await?;
                if s.status == Status::Failed {
                    bail!("{}: {}", c.id, s.now);
                }
                if s.now == "you stopped it" {
                    println!("stopped; the figures cover what was done");
                    break 'all;
                }
                if row.model.is_empty() {
                    row.model = s.model.model.clone().unwrap_or_default();
                    if let Some(k) = &s.checker {
                        row.checker = k.args.model.clone().unwrap_or_default();
                    }
                }
                row.cost_usd += s.cost_usd;
                let bad = grade(c, &s, t);
                let mark = if bad.is_empty() { "✓" } else { "✗" };
                println!("{mark} {}", c.id);
                for b in bad {
                    println!("    {}", crate::eco::trunc(&super::clean(&b), 220));
                }
            }
        }
    }
    row.seconds = started.elapsed().as_secs();
    println!();
    for l in row.tally.lines() {
        println!("{l}");
    }
    println!(
        "{}{}, {} min, ${:.2}",
        row.model,
        match row.checker.as_str() {
            "" => String::new(),
            c => format!(", checked by {c}"),
        },
        row.seconds.div_ceil(60),
        row.cost_usd
    );
    let path = super::root()?.with_file_name("study-scores.jsonl");
    let before: Vec<Row> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|r: &Row| r.suite == row.suite)
        .collect();
    if !before.is_empty() {
        println!("\nBefore, on the same questions");
        for r in before.iter().rev().take(5) {
            let by = if r.checker.is_empty() {
                "itself"
            } else {
                &r.checker
            };
            println!(
                "{}  {} checked by {by}: {}",
                r.when,
                r.model,
                r.tally.short()
            );
        }
    }
    if cmd.times < 3 {
        println!(
            "\nA model's answers vary, so small differences mean little. --times 3 or more says more."
        );
    }
    std::fs::create_dir_all(path.parent().context("a data folder")?)?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    writeln!(f, "{}", serde_json::to_string(&row)?)?;
    if let Some(min) = cmd.min {
        let t = &row.tally;
        if t.cases == 0 || t.passed * 100 < min * t.cases {
            eprintln!(
                "hal: {} of {} questions came out right; --min asks for {min}%",
                t.passed, t.cases
            );
            return Ok(1);
        }
    }
    Ok(0)
}

fn names(model: &mut String, checker: &mut String, w: &Worker) {
    model.clone_from(&w.a.cfg.model);
    if let Some(c) = &w.checker {
        checker.clone_from(&c.cfg.model);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::study::{Claim, Conflict};

    #[test]
    fn the_own_questions_are_sound() {
        let s = Suite::read(OWN).unwrap();
        assert!(s.case.len() >= 8 && s.check.len() >= 20);
        let fresh = Suite::read(include_str!("score-fresh.toml")).unwrap();
        assert!(fresh.case.len() >= 8 && fresh.screen.len() >= 4);
        let papers = Suite::read(PAPERS).unwrap();
        let held = papers.check.iter().filter(|p| p.held_back).count();
        assert!(papers.check.len() >= 50 && held >= 20);
        assert!(papers.paper.iter().all(|p| p.licence == "CC BY"));
        let yes = s.check.iter().filter(|p| p.holds).count();
        assert!(
            yes * 3 > s.check.len() && yes * 3 < s.check.len() * 2,
            "both kinds"
        );
        for bad in [
            "",
            "[[case]]\nid=\"a\"\nquestion=\"q\"\nfiles={\"../x\"=\"\"}",
            "[[case]]\nid=\"a\"\nquestion=\"q\"\nfiles={}\nexpect=[\"(\"]",
            "[[check]]\nclaim=\"a\"\npassage=\"b\"\nholds=true",
        ] {
            assert!(Suite::read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_study_is_graded_on_what_it_accepted() {
        let d = tempfile::tempdir().unwrap();
        let args = RunArgs {
            cwd: Some(d.path().into()),
            ..Default::default()
        };
        let mut s = Study::create(d.path(), &args, "how many?", limits()).unwrap();
        s.status = Status::Finished;
        let claim = |text: &str, verdict| Claim {
            part: 0,
            text: text.into(),
            cites: vec![],
            verdict,
            why: String::new(),
            was: String::new(),
        };
        s.claims = vec![
            claim("The docs say 3 tries.", Verdict::Supported),
            claim("The code tries 5 times.", Verdict::Supported),
            claim("It was invented in 1891.", Verdict::NotSupported),
        ];
        let case = |never: &str| Case {
            id: "x".into(),
            question: "how many?".into(),
            files: BTreeMap::new(),
            expect: vec!["3 tries".into()],
            never: vec![never.into()],
            disagree: vec!["\\b3\\b".into(), "\\b5\\b".into()],
            open: false,
        };
        // A wrong claim the check caught did no harm.
        let mut t = Tally::default();
        assert_eq!(grade(&case("1891"), &s, &mut t).len(), 1, "not shown yet");
        s.conflicts = vec![Conflict {
            a: 1,
            b: 0,
            about: String::new(),
        }];
        assert!(grade(&case("1891"), &s, &mut t).is_empty());
        assert_eq!(
            grade(&case("5 times"), &s, &mut t),
            ["wrong: The code tries 5 times."]
        );
        assert_eq!((t.cases, t.passed, t.wrong, t.shown), (3, 1, 1, 2));
        // What stayed open has to be said, and only that.
        s.parts = vec!["how many?".into(), "and how long?".into()];
        let bad = grade(&case("1891"), &s, &mut t);
        assert_eq!(bad, ["called unanswered: and how long?"]);
        let open = Case {
            open: true,
            ..case("1891")
        };
        assert!(grade(&open, &s, &mut t).is_empty());
        s.parts.pop();
        assert_eq!(grade(&open, &s, &mut t).len(), 1);
        assert_eq!((t.gaps, t.gaps_told, t.denied), (2, 1, 1));
    }
}
