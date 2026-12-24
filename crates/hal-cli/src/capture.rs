//! Test cases from real work, for `hal improve`.
//!
//! A turn teaches something when HAL's checks failed on its own changes and
//! then passed, or when you said it was wrong and the next turn put it
//! right. Such a turn is a case: your request, the files from before it, and
//! the check. It is only worth keeping if it measures something, so HAL runs
//! the check first, in the sandbox and in the background: it has to fail on
//! the files from before and pass on the finished ones. Then HAL offers it
//! once. Nothing is saved until you say so, and it stays on this machine.
//!
//! Only interactive sessions have this; headless runs, evals, helpers and
//! research rounds never come here.

use crate::eval::{self, TaskFile};
use crate::improve;
use crate::snapshot::{Files, Store, TempDir, Tree};
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hal_core::{Agent, TurnFacts};
use hal_tui::cases::{CaseSource, Offer};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A turn never waits longer for its snapshot; a repo that needs more is
/// left alone for the rest of the session.
const PATIENCE: Duration = Duration::from_secs(1);
/// Commands tried as the case's check.
const MAX_CHECKS: usize = 3;

/// One snapshot store per task, deleted with it.
struct Shots {
    store: Store,
    _dir: TempDir,
}

/// What you asked for, across the turns it took.
struct Task {
    id: u32,
    request: String,
    start: Tree,
    shots: Arc<Shots>,
    /// HAL changed files for it.
    changed: bool,
    /// How often you said the result was wrong.
    corrections: u32,
}

/// A finished turn to look into.
struct Job {
    id: u32,
    corrections: u32,
    request: String,
    start: Tree,
    end: Tree,
    shots: Arc<Shots>,
    checks: Vec<String>,
}

/// A case that measures something, ready to be copied.
struct Ready {
    id: u32,
    /// Holds `case/`, laid out as it will be saved.
    dir: TempDir,
    name: String,
    offer: Offer,
    saved: Option<String>,
}

#[derive(Default)]
struct State {
    tasks: u32,
    task: Option<Task>,
    job: Option<Job>,
    /// A job is being checked.
    busy: bool,
    ready: Option<Ready>,
    /// The last task an offer was made for: one each.
    offered: u32,
    slow: bool,
}

pub struct Capture {
    ws: PathBuf,
    /// The repo's top folder, hidden while its case is practised.
    top: PathBuf,
    secrets: Vec<PathBuf>,
    cases: PathBuf,
    state: Mutex<State>,
    /// One check at a time.
    work: tokio::sync::Mutex<()>,
    dir: TempDir,
    _lock: std::fs::File,
}

/// For this session, if cases can be made here at all.
pub fn source(agent: &Agent, cfg: &crate::config::FileConfig) -> Option<Arc<dyn CaseSource>> {
    let access = crate::access::last()?;
    if !access.can("research")
        || cfg.improve.offer_cases == Some(false)
        || !agent.ctx.sandbox.active()
        || agent.bridge.is_some()
    {
        return None;
    }
    let dir = dirs::data_dir()?.join("hal").join("turns");
    let c = Capture::new(
        &agent.ctx.workspace,
        &dir,
        improve::cases_dir().ok()?,
        agent.policy.secret_paths.clone(),
    );
    Some(Arc::new(c.ok()?))
}

/// Delete what sessions that are gone left behind.
fn clean(turns: &Path) {
    for d in std::fs::read_dir(turns).into_iter().flatten().flatten() {
        let old = d
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(60)));
        let free = match std::fs::File::open(d.path().join("lock")) {
            Ok(f) => f.try_lock().is_ok(),
            Err(_) => old, // one that is just being set up
        };
        if free {
            let _ = std::fs::remove_dir_all(d.path());
        }
    }
}

impl Capture {
    fn new(ws: &Path, turns: &Path, cases: PathBuf, secrets: Vec<PathBuf>) -> Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let top = crate::research::git(ws, &["rev-parse", "--show-toplevel"])?;
        std::fs::create_dir_all(turns)?;
        std::fs::set_permissions(turns, std::fs::Permissions::from_mode(0o700))?;
        clean(turns);
        let dir = TempDir::new(turns)?;
        let lock = std::fs::File::create(dir.path().join("lock"))?;
        lock.try_lock().context("locking the folder")?;
        Ok(Self {
            ws: ws.into(),
            top: PathBuf::from(top).canonicalize()?,
            secrets,
            cases,
            state: Default::default(),
            work: Default::default(),
            dir,
            _lock: lock,
        })
    }

    /// Run a snapshot, but never keep the turn waiting.
    async fn quick<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Option<T> {
        match tokio::time::timeout(PATIENCE, tokio::task::spawn_blocking(f)).await {
            Ok(r) => r.ok()?.ok(),
            Err(_) => {
                self.state.lock().unwrap().slow = true;
                None
            }
        }
    }

    fn secret(&self) -> impl Fn(&Path) -> bool + Send + 'static {
        let masked = self.secrets.clone();
        move |p: &Path| hal_policy::is_sensitive_file(p) || masked.iter().any(|m| p.starts_with(m))
    }

    /// Lay the case out and see whether it measures something.
    async fn check(&self, job: &Job) -> Result<Ready> {
        let dir = TempDir::new(self.dir.path())?;
        let case = dir.path().join("case");
        let done = dir.path().join("done");
        let (shots, start, end) = (job.shots.clone(), job.start.clone(), job.end.clone());
        let (c, d) = (case.clone(), done.clone());
        let (files, tests, dropped) = tokio::task::spawn_blocking(move || {
            let s = &shots.store;
            let (a, b) = (s.files(&start)?, s.files(&end)?);
            let (tests, dropped) = split(&a, &b)?;
            s.write(&a, &c.join("repo"))?;
            if !tests.is_empty() {
                s.write(&tests, &c.join("tests"))?;
            }
            s.write(&b, &d)?;
            Ok::<_, anyhow::Error>((a.len(), tests.len(), dropped))
        })
        .await??;
        for cmd in &job.checks {
            let spec = TaskFile {
                prompt: job.request.clone(),
                check: check_line(cmd, tests > 0, &dropped),
                timeout_s: 600,
                budget_usd: Some(1.0),
                tags: vec!["real".into()],
                held: None,
                from: Some(self.top.clone()),
            };
            let passes = async |files: &Path| {
                let ws = eval::workspace("case", files)?;
                Ok::<_, anyhow::Error>(eval::grade(ws.path(), &case, &spec, true, true).await?.0)
            };
            // Out of time (None) says nothing either way.
            if passes(&case.join("repo")).await? != Some(false)
                || passes(&done).await? != Some(true)
            {
                continue;
            }
            std::fs::write(case.join("task.toml"), toml::to_string(&spec)?)?;
            let _ = std::fs::remove_dir_all(&done);
            let hidden = match tests {
                0 => String::new(),
                1 => ", and a test file HAL won't see while practising".into(),
                n => format!(", and {n} test files HAL won't see while practising"),
            };
            return Ok(Ready {
                id: job.id,
                dir,
                name: name_for(&job.request),
                offer: Offer {
                    lines: vec![
                        format!("“{}”", crate::eco::trunc(&one_line(&job.request), 90)),
                        format!(
                            "Check: {} (fails on the files from before, passes now)",
                            crate::eco::trunc(&one_line(cmd), 90)
                        ),
                        format!(
                            "Saved: your request, that check and the {files} file{} from before the work{hidden}. \
                             It stays on this machine; /settings turns these offers off.",
                            if files == 1 { "" } else { "s" }
                        ),
                    ],
                },
                saved: None,
            });
        }
        bail!("no check tells the two apart");
    }

    fn store(&self, r: &Ready) -> Result<(String, PathBuf)> {
        std::fs::create_dir_all(&self.cases)?;
        let from = r.dir.path().join("case");
        let mut name = r.name.clone();
        let mut n = 1;
        // Creating the folder is what claims the name.
        while let Err(e) = std::fs::create_dir(self.cases.join(&name)) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
            n += 1;
            name = format!("{}-{n}", r.name);
        }
        let to = self.cases.join(&name);
        if let Err(e) = eval::copy_dir(&from, &to) {
            let _ = std::fs::remove_dir_all(&to);
            return Err(e);
        }
        Ok((name, to))
    }
}

#[async_trait]
impl CaseSource for Capture {
    async fn begin(&self, request: &str) -> bool {
        let request = hal_core::delegate::user_task(request).trim().to_string();
        let id = {
            let mut s = self.state.lock().unwrap();
            if let Some(t) = s.task.as_mut().filter(|t| t.changed)
                && is_correction(&request)
            {
                // Still the same task; what looked finished wasn't.
                t.corrections += 1;
                let id = t.id;
                return s.ready.take_if(|r| r.id == id).is_some();
            }
            s.task = None;
            if s.slow || !stands_alone(&request) {
                return false;
            }
            s.tasks += 1;
            s.tasks
        };
        let (ws, parent, secret) = (
            self.ws.clone(),
            self.dir.path().to_path_buf(),
            self.secret(),
        );
        let shot = self
            .quick(move || {
                let dir = TempDir::new(&parent)?;
                let store = Store::open(&ws, dir.path())?;
                let tree = store.take(&secret)?;
                Ok((tree, Shots { store, _dir: dir }))
            })
            .await;
        if let Some((start, shots)) = shot {
            self.state.lock().unwrap().task = Some(Task {
                id,
                request,
                start,
                shots: Arc::new(shots),
                changed: false,
                corrections: 0,
            });
        }
        false
    }

    async fn end(&self, done: bool, facts: &TurnFacts) {
        let shots = {
            let mut s = self.state.lock().unwrap();
            let slow = s.slow;
            let Some(t) = s.task.as_mut() else { return };
            t.changed |= !facts.changed.is_empty();
            if !done || slow || !taught(facts, t.corrections > 0) {
                return;
            }
            t.shots.clone()
        };
        let checks = checks(facts, &self.ws);
        if checks.is_empty() {
            return;
        }
        let secret = self.secret();
        let s2 = shots.clone();
        let Some(end) = self.quick(move || s2.store.take(&secret)).await else {
            return;
        };
        let mut s = self.state.lock().unwrap();
        s.job = s.task.as_ref().map(|t| Job {
            id: t.id,
            corrections: t.corrections,
            request: t.request.clone(),
            start: t.start.clone(),
            end,
            shots,
            checks,
        });
    }

    async fn offer(&self) -> Option<Offer> {
        let _one = self.work.lock().await;
        let job = {
            let mut s = self.state.lock().unwrap();
            let j = s.job.take()?;
            s.busy = true;
            j
        };
        let ready = self.check(&job).await;
        let mut s = self.state.lock().unwrap();
        s.busy = false;
        let ready = ready.ok()?;
        // You said it was wrong in the meantime.
        if s.task
            .as_ref()
            .is_some_and(|t| t.id == job.id && t.corrections != job.corrections)
        {
            return None;
        }
        let offer = ready.offer.clone();
        s.ready = Some(ready);
        (std::mem::replace(&mut s.offered, job.id) != job.id).then_some(offer)
    }

    async fn save(&self) -> Result<String, String> {
        let mut s = self.state.lock().unwrap();
        let checking = s.busy || s.job.is_some();
        let Some(r) = s.ready.as_mut() else {
            return Err(if checking {
                "still checking the last turn; try /case again in a moment".into()
            } else {
                "nothing to keep yet: it takes a turn whose check failed first and then passed, or that you corrected"
                    .into()
            });
        };
        if let Some(n) = &r.saved {
            return Err(format!("already saved as {n}"));
        }
        let (name, _) = self
            .store(r)
            .map_err(|e| format!("couldn't save it: {e:#}"))?;
        r.saved = Some(name.clone());
        Ok(format!(
            "saved {name} · hal improve list shows your cases, hal improve delete {name} removes it"
        ))
    }

    fn reset(&self) {
        self.state.lock().unwrap().task = None;
    }
}

/// Did the turn teach something? HAL's own changes failed a check and were
/// fixed, or you had said the work was wrong and now its checks pass.
fn taught(f: &TurnFacts, corrected: bool) -> bool {
    let passes = f.last_check.as_ref().is_some_and(|c| c.ok) && !f.unverified;
    passes && (!f.fixed.is_empty() || corrected && !f.changed.is_empty())
}

/// Commands that could check the case, best first: the ones that failed and
/// were fixed, then others that passed, the latest first.
fn checks(f: &TurnFacts, ws: &Path) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for c in f.fixed.iter().rev().chain(f.passed.iter().rev()) {
        // The case runs somewhere else.
        let Some(c) = relative(c, &ws.to_string_lossy()) else {
            continue;
        };
        if !out.contains(&c) && hal_findings::rules::scan(&c).secrets.is_empty() {
            out.push(c);
        }
    }
    out.truncate(MAX_CHECKS);
    out
}

/// `cmd` with the workspace's path written as `.`.
fn relative(cmd: &str, ws: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = cmd;
    while let Some(i) = rest.find(ws) {
        let after = &rest[i + ws.len()..];
        if after.starts_with(|c: char| c.is_alphanumeric() || "-_.".contains(c)) {
            return None; // another folder whose name starts the same
        }
        out.push_str(&rest[..i]);
        out.push('.');
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

/// The test files the turn added or changed, and those it deleted. Errors
/// when nothing but tests changed: then there is no work to repeat.
fn split(a: &Files, b: &Files) -> Result<(Files, Vec<String>)> {
    let mut tests = Files::new();
    let mut work = false;
    for (p, f) in b {
        if a.get(p) == Some(f) {
            continue;
        }
        if is_test(p) {
            tests.insert(p.clone(), f.clone());
        } else {
            work = true;
        }
    }
    let gone: Vec<&String> = a.keys().filter(|p| !b.contains_key(*p)).collect();
    work |= gone.iter().any(|p| !is_test(p));
    if !work {
        bail!("only tests changed");
    }
    let dropped = gone.into_iter().filter(|p| is_test(p)).cloned().collect();
    Ok((tests, dropped))
}

/// By the names most languages use.
fn is_test(path: &str) -> bool {
    let mut dirs: Vec<&str> = path.split('/').collect();
    let file = dirs.pop().unwrap_or_default();
    let stem = file.split('.').next().unwrap_or_default();
    dirs.iter().any(|d| {
        matches!(
            *d,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "testdata" | "__snapshots__"
        )
    }) || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with("_spec")
        || stem.ends_with("Test")
        || stem.ends_with("Tests")
        || stem == "conftest"
        || file.contains(".test.")
        || file.contains(".spec.")
}

/// The case's check: the hidden tests go over the result first.
fn check_line(cmd: &str, tests: bool, dropped: &[String]) -> String {
    let mut pre = String::new();
    for p in dropped {
        pre.push_str(&format!("rm -f -- '{}'\n", p.replace('\'', r"'\''")));
    }
    if tests {
        pre.push_str("cp -rf \"$HAL_TASK_DIR/tests/.\" . || exit 1\n");
    }
    // `pytest | tail` succeeds whatever pytest says.
    if cmd.contains('|') {
        pre.push_str("set -o pipefail\n");
    }
    pre + cmd
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Can this request be handed to someone who didn't see the conversation?
/// Not "ok, do that", and not one that carries a key.
fn stands_alone(request: &str) -> bool {
    let words: Vec<String> = request
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .collect();
    let first = words.first().map(String::as_str).unwrap_or_default();
    words.len() >= 3
        && request.len() <= 20_000
        && !matches!(
            first,
            "ok" | "okay"
                | "yes"
                | "yeah"
                | "yep"
                | "sure"
                | "and"
                | "also"
                | "now"
                | "then"
                | "same"
                | "again"
                | "continue"
                | "go"
                | "thanks"
        )
        // `/research <goal>` sets a run up; the run does the work.
        && !request.contains("with the research_start tool")
        && hal_findings::rules::scan(request).secrets.is_empty()
}

/// "no, that's wrong", "still fails": the message is about the work just
/// done, not a new task.
fn is_correction(text: &str) -> bool {
    let t = one_line(&text.to_lowercase().replace('’', "'"));
    let mut t = t.as_str();
    for filler in ["hmm", "hm", "sorry", "but", "well", "actually", "ok", "nah"] {
        if let Some(r) = t.strip_prefix(filler)
            && r.starts_with([' ', ',', '.'])
        {
            t = r.trim_start_matches([' ', ',', '.']);
        }
    }
    const NOT: [&str; 4] = ["no need", "no problem", "no worries", "not sure"];
    const START: [&str; 32] = [
        "no,",
        "no.",
        "no ",
        "no!",
        "nope",
        "wrong",
        "incorrect",
        "not quite",
        "not right",
        "not what i",
        "still ",
        "that's not",
        "that is not",
        "that isn't",
        "that's wrong",
        "that is wrong",
        "this is wrong",
        "it's wrong",
        "it is wrong",
        "it still",
        "this still",
        "that still",
        "it doesn't work",
        "it does not work",
        "it didn't work",
        "that doesn't work",
        "that didn't work",
        "this doesn't work",
        "doesn't work",
        "didn't work",
        "same error",
        "try again",
    ];
    const ANYWHERE: [&str; 7] = [
        "still fail",
        "still broken",
        "still doesn't",
        "still does not",
        "still wrong",
        "still get",
        "you broke",
    ];
    !NOT.iter().any(|n| t.starts_with(n))
        && (START.iter().any(|p| t.starts_with(p)) || ANYWHERE.iter().any(|p| t.contains(p)))
}

/// A file name from the request's first words.
fn name_for(request: &str) -> String {
    let mut name = String::new();
    for w in request
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(6)
    {
        if name.len() + w.len() > 40 {
            break;
        }
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(w);
    }
    if name.is_empty() {
        name = format!("case-{}", &uuid::Uuid::new_v4().simple().to_string()[..4]);
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal_core::Check;

    const REQUEST: &str = "Fix median for lists of even length.";
    const CHECK: &str = "python3 -m unittest -q test_stats";
    const GOOD: &str = "def median(v):\n    s, n = sorted(v), len(v)\n    return (s[(n - 1) // 2] + s[n // 2]) / 2\n";

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/captured")
    }

    struct Bench {
        dir: tempfile::TempDir,
        ws: PathBuf,
        cap: Capture,
    }

    /// A repo at the fixture's starting files. Not under /tmp, which is
    /// private in the sandbox.
    fn bench() -> Option<Bench> {
        if !hal_sandbox::available() {
            return None;
        }
        let exe = std::env::current_exe().unwrap();
        let dir = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::copy(fixture().join("repo/stats.py"), ws.join("stats.py")).unwrap();
        crate::research::git(&ws, &["init", "-q"]).unwrap();
        // Neither committed nor staged, and one that must never be copied.
        std::fs::write(ws.join(".env"), "KEY=1").unwrap();
        let cap = Capture::new(
            &ws,
            &dir.path().join("turns"),
            dir.path().join("cases"),
            vec![],
        )
        .unwrap();
        Some(Bench { dir, ws, cap })
    }

    impl Bench {
        fn put(&self, file: &str, text: &str) {
            std::fs::write(self.ws.join(file), text).unwrap();
        }
        /// The turn's work: the fix and its test.
        fn work(&self, code: &str) {
            self.put("stats.py", code);
            let t = std::fs::read_to_string(fixture().join("tests/test_stats.py")).unwrap();
            self.put("test_stats.py", &t);
        }
        fn saved(&self) -> Vec<PathBuf> {
            eval::tasks(&self.dir.path().join("cases"), None).unwrap_or_default()
        }
    }

    fn facts(cmd: &str, fixed: bool) -> TurnFacts {
        TurnFacts {
            changed: vec!["stats.py".into()],
            last_check: Some(Check {
                command: "HAL verification".into(),
                ok: true,
                status: String::new(),
            }),
            passed: vec![cmd.into()],
            fixed: if fixed { vec![cmd.into()] } else { vec![] },
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_turn_that_fixed_its_failed_check_becomes_a_case() {
        let Some(b) = bench() else { return };
        assert!(b.cap.save().await.unwrap_err().contains("nothing to keep"));
        assert!(!b.cap.begin(REQUEST).await);
        b.work(GOOD);
        // The command names the workspace, as models like to.
        let cmd = format!("cd {} && {CHECK}", b.ws.display());
        b.cap.end(true, &facts(&cmd, true)).await;
        assert!(b.cap.save().await.unwrap_err().contains("still checking"));
        let o = b.cap.offer().await.expect("an offer");
        assert!(o.lines[0].contains(REQUEST), "{o:?}");
        assert!(o.lines[1].contains("cd . && python3"), "{o:?}");
        assert!(o.lines[2].contains("the 1 file from") && o.lines[2].contains("a test file"));
        assert!(b.saved().is_empty(), "only when asked");

        let said = b.cap.save().await.unwrap();
        assert!(
            said.contains("saved fix-median-for-lists-of-even"),
            "{said}"
        );
        assert!(b.cap.save().await.unwrap_err().contains("already saved"));
        let case = &b.saved()[0];
        let mut files: Vec<String> = eval::walk(case)
            .unwrap()
            .iter()
            .filter(|p| p.is_file())
            .map(|p| p.strip_prefix(case).unwrap().display().to_string())
            .collect();
        files.sort();
        assert_eq!(files, ["repo/stats.py", "task.toml", "tests/test_stats.py"]);
        // Two saves of one request don't overwrite each other.
        b.cap.reset();
        b.put("stats.py", "def median(v):\n    return 0\n");
        b.cap.begin(REQUEST).await;
        b.put("stats.py", GOOD);
        b.cap.end(true, &facts(CHECK, true)).await;
        assert!(b.cap.offer().await.is_some());
        assert!(b.cap.save().await.unwrap().contains("even-2 "));
        assert_eq!(b.saved().len(), 2);
    }

    /// `tests/improve.rs` practises on the fixture, so it has to be what a
    /// captured case looks like.
    #[tokio::test]
    async fn the_fixture_is_a_captured_case() {
        let Some(b) = bench() else { return };
        b.cap.begin(REQUEST).await;
        b.work(GOOD);
        b.cap.end(true, &facts(CHECK, true)).await;
        b.cap.offer().await.expect("an offer");
        b.cap.save().await.unwrap();
        let case = &b.saved()[0];
        for f in ["repo/stats.py", "tests/test_stats.py"] {
            assert_eq!(
                std::fs::read(case.join(f)).unwrap(),
                std::fs::read(fixture().join(f)).unwrap()
            );
        }
        let (got, want) = (eval::spec(case).unwrap(), eval::spec(&fixture()).unwrap());
        assert_eq!(got.from, Some(b.ws.canonicalize().unwrap()));
        assert_eq!(
            (
                got.prompt,
                got.check,
                got.timeout_s,
                got.budget_usd,
                got.tags
            ),
            (
                want.prompt,
                want.check,
                want.timeout_s,
                want.budget_usd,
                want.tags
            )
        );
    }

    #[tokio::test]
    async fn a_correction_keeps_the_first_request_and_its_files() {
        let Some(b) = bench() else { return };
        b.cap.begin(REQUEST).await;
        b.put("stats.py", "def median(v):\n    return 0\n");
        // HAL thought it was fine: nothing failed, so nothing was learned.
        b.cap.end(true, &facts("python3 -m unittest", false)).await;
        assert!(b.cap.offer().await.is_none());
        b.cap.begin("No, that’s wrong: 1 2 3 4 gives 0").await;
        b.work(GOOD);
        b.cap.end(true, &facts(CHECK, false)).await;
        let o = b.cap.offer().await.expect("an offer");
        assert!(o.lines[0].contains(REQUEST));
        // Wrong again: the offer is taken back, and there's no second one,
        // but /case can still keep what finally worked.
        assert!(b.cap.begin("still fails on empty lists").await);
        assert!(b.cap.save().await.is_err());
        b.put("stats.py", &format!("{GOOD}\n# checked\n"));
        b.cap.end(true, &facts(CHECK, false)).await;
        assert!(b.cap.offer().await.is_none());
        b.cap.save().await.unwrap();
        let case = &b.saved()[0];
        assert_eq!(
            std::fs::read(case.join("repo/stats.py")).unwrap(),
            std::fs::read(fixture().join("repo/stats.py")).unwrap()
        );
    }

    #[tokio::test]
    async fn a_check_that_measures_nothing_is_not_offered() {
        let Some(b) = bench() else { return };
        // Passes before too; fails after too; needs a file git ignores.
        std::fs::write(b.ws.join(".gitignore"), "venv\n").unwrap();
        b.put("venv", "");
        for cmd in [
            "python3 -m py_compile stats.py",
            "python3 -m unittest -q test_none",
            &format!("test -e venv && {CHECK}"),
            &format!("test -e {}/venv && {CHECK}", b.ws.display()),
        ] {
            b.cap.begin(REQUEST).await;
            b.work(GOOD);
            b.cap.end(true, &facts(cmd, true)).await;
            assert!(b.cap.offer().await.is_none(), "{cmd}");
            assert!(b.cap.save().await.is_err());
            b.cap.reset();
            std::fs::copy(fixture().join("repo/stats.py"), b.ws.join("stats.py")).unwrap();
            std::fs::remove_file(b.ws.join("test_stats.py")).unwrap();
        }
        // An interrupted turn.
        b.cap.begin(REQUEST).await;
        b.work(GOOD);
        b.cap.end(false, &facts(CHECK, true)).await;
        assert!(b.cap.offer().await.is_none());
    }

    #[test]
    fn snapshots_go_away_with_the_session() {
        let Some(b) = bench() else { return };
        let turns = b.dir.path().join("turns");
        let count = || std::fs::read_dir(&turns).unwrap().count();
        // A crashed session's folder goes, a live one's stays.
        std::fs::create_dir(turns.join("dead")).unwrap();
        std::fs::write(turns.join("dead/lock"), "").unwrap();
        clean(&turns);
        assert_eq!(count(), 1);
        drop(b.cap);
        assert_eq!(count(), 0);
    }

    #[test]
    fn corrections_are_told_from_new_requests() {
        for t in [
            "no, that's wrong",
            "No. It should be 2.5",
            "hmm, still fails",
            "Still broken on windows",
            "that didn’t work",
            "The tests still fail with the same error",
        ] {
            assert!(is_correction(t), "{t}");
        }
        for t in [
            "Fix the login page",
            "now add a test",
            "No need to change that, thanks",
            "The export doesn't work, fix it",
            "note the wrong total in the report",
            "nothing else, thanks",
        ] {
            assert!(!is_correction(t), "{t}");
        }
    }

    #[test]
    fn requests_and_names() {
        assert!(stands_alone(REQUEST));
        for t in [
            "why?",
            "ok, do that then",
            "now fix the other one",
            "use the key sk-ant-REDACTED to call the API",
        ] {
            assert!(!stands_alone(t), "{t}");
        }
        assert_eq!(
            name_for("Fix ../../etc/passwd & $(rm)!"),
            "fix-etc-passwd-rm"
        );
        let n = name_for("ठीक गर");
        assert!(n.starts_with("case-") && improve::slug(&n) == n);
        assert!(name_for(&"word ".repeat(50)).len() <= 40);
    }

    #[test]
    fn checks_are_ordered_and_moved_out_of_the_workspace() {
        let f = TurnFacts {
            passed: vec!["make lint".into(), "cd /w/a && make test".into()],
            fixed: vec!["make lint".into()],
            ..Default::default()
        };
        assert_eq!(
            checks(&f, Path::new("/w/a")),
            ["make lint", "cd . && make test"]
        );
        assert_eq!(relative("ls /w/ab", "/w/a"), None);
        assert_eq!(relative("ls /w/a/t", "/w/a").unwrap(), "ls ./t");
        assert_eq!(check_line("make test", false, &[]), "make test");
        let l = check_line("pytest | tail", true, &["tests/it's.py".into()]);
        assert_eq!(
            l,
            "rm -f -- 'tests/it'\\''s.py'\ncp -rf \"$HAL_TASK_DIR/tests/.\" . || exit 1\nset -o pipefail\npytest | tail"
        );
        for t in [
            "tests/a.rs",
            "x/test_a.py",
            "a_test.go",
            "ui/b.spec.ts",
            "FooTest.java",
        ] {
            assert!(is_test(t), "{t}");
        }
        for t in ["src/latest.py", "contest.py", "attest/a.rs", "testing.md"] {
            assert!(!is_test(t), "{t}");
        }
    }

    #[test]
    fn a_turn_that_changed_only_tests_has_no_work_to_repeat() {
        let f = |v: &[(&str, &str)]| -> Files {
            v.iter()
                .map(|(p, id)| (p.to_string(), ("100644".to_string(), id.to_string())))
                .collect()
        };
        let a = f(&[("a.py", "1"), ("test_a.py", "1"), ("test_old.py", "1")]);
        assert!(split(&a, &f(&[("a.py", "1"), ("test_a.py", "2")])).is_err());
        let (tests, dropped) = split(&a, &f(&[("a.py", "2"), ("test_a.py", "2")])).unwrap();
        assert_eq!(tests.keys().collect::<Vec<_>>(), ["test_a.py"]);
        assert_eq!(dropped, ["test_old.py"]);
    }
}
