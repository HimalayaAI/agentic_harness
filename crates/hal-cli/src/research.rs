//! `hal research` / `/research`: a scored research loop.
//!
//! HAL tries one idea at a time against a score it can't touch. Each round
//! a fresh agent changes the files it was given in a git worktree; then
//! this code, not the model, commits the change, scores it in a second
//! worktree the agent never writes to, and keeps or drops it. The rules
//! follow Karpathy's autoresearch (fixed evaluator, keep or discard, a
//! ledger) and auto-hillclimb (the unchanged code is scored more than once
//! to measure noise; a winner has to clear that noise and is then checked
//! on held-out data; a person merges). See findings/10 R11.
//!
//! What this can't stop: the scoring command runs the changed code, so code
//! that prints a fake score would fool it. Every diff is on the branch.

use crate::RunArgs;
use crate::improve::{self, Suite};
use crate::progress::{self, Console, Step as Doing, Times, unix};
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hal_core::EndReason;
use hal_policy::{Grant, Mode};
use hal_proto::{Effects, ToolDef};
use hal_sandbox::SandboxConfig;
use hal_tools::scope::{Scope, Scoped};
use hal_tools::{CallInfo, Tool, ToolCtx, ToolOutput, ToolSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TOOL: &str = "research_start";
/// Errors in a row (provider down, bad model) before the run gives up.
const MAX_ERRORS: u32 = 3;
/// The unit that stands for one round's thinking and editing.
const IDEA: &str = "idea";

// ------------------------------------------------------------------- spec

fn d_rounds() -> u32 {
    10
}
fn d_budget() -> f64 {
    5.0
}
fn d_repeats() -> u32 {
    2
}
fn d_patience() -> u32 {
    5
}
fn d_timeout() -> u64 {
    30
}
fn d_calls() -> u32 {
    20
}

/// What a run may do, fixed when it starts.
#[derive(Debug, Clone, Default, Serialize, Deserialize, clap::Args)]
pub struct Spec {
    /// What to improve, in words.
    pub goal: String,
    /// The command that scores the code. It prints `score: NUMBER` (or just
    /// the number) on its last such line.
    #[arg(long)]
    pub score: String,
    /// Files or folders HAL may change (repeatable).
    #[arg(long = "files", required = true)]
    pub files: Vec<String>,
    /// A lower score is better (a loss, a time).
    #[arg(long)]
    #[serde(default)]
    pub lower_is_better: bool,
    /// Most rounds to try.
    #[arg(long, default_value_t = d_rounds())]
    #[serde(default = "d_rounds")]
    pub rounds: u32,
    /// Most USD to spend on the model.
    #[arg(long = "max-usd", default_value_t = d_budget())]
    #[serde(default = "d_budget")]
    pub max_usd: f64,
    /// Stop after this many hours.
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<f64>,
    /// Stop after this many rounds in a row without a gain.
    #[arg(long, default_value_t = d_patience())]
    #[serde(default = "d_patience")]
    pub patience: u32,
    /// How often the unchanged code, and any winner, is scored.
    #[arg(long, default_value_t = d_repeats())]
    #[serde(default = "d_repeats")]
    pub repeats: u32,
    /// Smallest gain worth keeping, on top of the noise.
    #[arg(long, default_value_t = 0.0)]
    #[serde(default)]
    pub min_gain: f64,
    /// Minutes one scoring run, or one round's work, may take.
    #[arg(long, default_value_t = d_timeout())]
    #[serde(default = "d_timeout")]
    pub timeout_min: u64,
    /// A held-out scoring command, run only at the end on the winner.
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// Paths HAL may not read, such as held-out data (repeatable). Must not
    /// be tracked in git, where history would show them.
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// Git-ignored paths the run needs, e.g. data or .venv (repeatable, read-only).
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<String>,
    /// Build folders kept between rounds, e.g. target (repeatable).
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cache: Vec<String>,
    /// Let commands use the GPU.
    #[arg(long)]
    #[serde(default)]
    pub gpu: bool,
    /// Let the scoring command (not HAL) use the network.
    #[arg(long)]
    #[serde(default)]
    pub network: bool,
    /// Pass this secret environment variable to the scoring command (repeatable).
    #[arg(long = "env")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
    /// Let HAL call this connection tool without asking, e.g. eco_ask or
    /// mcp__docs__search (repeatable).
    #[arg(long = "allow-tool")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// Most calls to those tools in the whole run.
    #[arg(long, default_value_t = d_calls())]
    #[serde(default = "d_calls")]
    pub tool_calls: u32,
    /// The model settings HAL was started with.
    #[arg(skip)]
    #[serde(default)]
    pub model: ModelArgs,
    /// `hal improve`: scored on test cases instead of a command.
    #[arg(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite: Option<Suite>,
    /// `hal improve`: another model writes the lessons.
    #[arg(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coach: Option<improve::CoachModel>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl ModelArgs {
    pub fn of(a: &RunArgs) -> Self {
        Self {
            backend: a.backend.clone(),
            model: a.model.clone(),
            provider: a.provider.clone(),
            base_url: a.base_url.clone(),
            effort: a.effort.clone(),
        }
    }

    pub fn pin(&mut self, model: &str) {
        self.model = Some(model.into());
    }

    pub fn run_args(&self) -> RunArgs {
        RunArgs {
            backend: self.backend.clone(),
            model: self.model.clone(),
            provider: self.provider.clone(),
            base_url: self.base_url.clone(),
            effort: self.effort.clone(),
            ..Default::default()
        }
    }
}

/// A repo-relative path with nothing clever in it.
fn plain(p: &str) -> Result<String> {
    let p = p.trim().trim_start_matches("./").trim_end_matches('/');
    if p.is_empty()
        || p.starts_with('/')
        || p.starts_with(':')
        || p.contains(['*', '?', '[', '\\'])
        || p.split('/').any(|s| matches!(s, ".." | "." | ".git" | ""))
    {
        bail!("'{p}' has to be a plain path inside the repo");
    }
    Ok(p.to_string())
}

impl Spec {
    /// Files a command names: the scoring script and its config.
    fn named_files(&self, repo: &Path) -> Vec<String> {
        [Some(&self.score), self.confirm.as_ref()]
            .into_iter()
            .flatten()
            .flat_map(|c| crate::config_edit::split_args(c))
            .flat_map(|w| {
                // `--config=eval.toml` and `cd x && ./run.sh;` too.
                let w = w.trim_matches([';', '&', '|', '(', ')']).to_string();
                let v = w.split_once('=').map(|(_, v)| v.to_string());
                [Some(w), v].into_iter().flatten()
            })
            .filter_map(|w| plain(&w).ok())
            .filter(|w| repo.join(w).is_file())
            .collect()
    }

    /// Files the scoring commands name are locked, even inside a folder the
    /// run may change, unless `files` lists that very file (`train.py`).
    fn locked(&self, repo: &Path) -> Vec<String> {
        let mut v = self.named_files(repo);
        v.retain(|f| !self.files.iter().any(|x| plain(x).is_ok_and(|x| x == *f)));
        v.sort();
        v.dedup();
        v
    }

    fn check(&mut self, repo: &Path) -> Result<()> {
        if self.goal.trim().is_empty() || self.score.trim().is_empty() {
            bail!("a run needs a goal and a scoring command");
        }
        if !(1..=1000).contains(&self.rounds) || !(1..=20).contains(&self.repeats) {
            bail!("rounds is 1 to 1000 and repeats 1 to 20");
        }
        if !(self.max_usd > 0.0 && self.max_usd.is_finite())
            || !(self.min_gain >= 0.0 && self.min_gain.is_finite())
            || self.timeout_min == 0
            || self.patience == 0
        {
            bail!("max-usd, timeout-min and patience must be above 0, and min-gain not below 0");
        }
        Scope::new(&self.files).map_err(anyhow::Error::msg)?;
        for l in [&mut self.hidden, &mut self.data, &mut self.cache] {
            *l = l.iter().map(|p| plain(p)).collect::<Result<_>>()?;
        }
        for h in &self.hidden {
            if !git(repo, &["ls-files", "--", h])?.is_empty() {
                bail!(
                    "{h} is tracked in git, so HAL could still read it from history. Move held-out data to a git-ignored path"
                );
            }
        }
        // Hidden data still has to be there for the final check.
        for h in self.hidden.clone() {
            if !self.data.contains(&h) {
                self.data.push(h);
            }
        }
        for d in &self.data {
            if !repo.join(d).exists() {
                bail!("{d} doesn't exist in this repo. Leave it out if the run doesn't need it");
            }
        }
        if self
            .confirm
            .as_ref()
            .is_some_and(|c| c.trim() == self.score.trim())
        {
            bail!(
                "the held-out check is the same command as the score, so it would prove nothing. Leave it out"
            );
        }
        for t in &self.tools {
            if !(t.starts_with("mcp__") || matches!(t.as_str(), "eco_ask" | "eco_fetch")) {
                bail!(
                    "only connection tools can be pre-approved (mcp__…, eco_ask, eco_fetch), not {t}"
                );
            }
        }
        for f in self.named_files(repo) {
            if git(repo, &["ls-files", "--", &f])?.is_empty() && !self.data.contains(&f) {
                bail!("{f} isn't committed, so the run wouldn't have it. Commit it first");
            }
        }
        Ok(())
    }

    /// The approval card's line: everything that matters, as a command.
    fn as_command(&self) -> String {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let mut s = format!(
            "hal research start {} --score {}",
            q(&self.goal),
            q(&self.score)
        );
        let many = |s: &mut String, flag: &str, v: &[String]| {
            for x in v {
                s.push_str(&format!(" --{flag} {}", q(x)));
            }
        };
        many(&mut s, "files", &self.files);
        s.push_str(&format!(
            " --rounds {} --max-usd {} --timeout-min {}",
            self.rounds, self.max_usd, self.timeout_min
        ));
        if self.lower_is_better {
            s.push_str(" --lower-is-better");
        }
        if let Some(c) = &self.confirm {
            s.push_str(&format!(" --confirm {}", q(c)));
        }
        many(&mut s, "hidden", &self.hidden);
        many(&mut s, "data", &self.data);
        many(&mut s, "cache", &self.cache);
        many(&mut s, "env", &self.env);
        if !self.tools.is_empty() {
            many(&mut s, "allow-tool", &self.tools);
            s.push_str(&format!(" --tool-calls {}", self.tool_calls));
        }
        if self.gpu {
            s.push_str(" --gpu");
        }
        if self.network {
            s.push_str(" --network");
        }
        s
    }
}

// ----------------------------------------------------------------- record

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Kept,
    Discarded,
    /// It broke a security case that passed before.
    Unsafe,
    /// The scoring command failed on it.
    Crashed,
    /// It changed files it may not.
    Refused,
    NoChange,
    /// The agent itself failed (model or network).
    Error,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Kept => "kept",
            Outcome::Discarded => "discarded",
            Outcome::Unsafe => "unsafe",
            Outcome::Crashed => "crashed",
            Outcome::Refused => "refused",
            Outcome::NoChange => "no change",
            Outcome::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub round: u32,
    pub outcome: Outcome,
    pub change: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub detail: String,
    pub cost_usd: f64,
    pub secs: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    #[default]
    Running,
    Finished,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub id: String,
    pub repo: PathBuf,
    pub branch: String,
    pub started: String,
    pub status: Status,
    /// Why it ended.
    #[serde(default)]
    pub reason: String,
    pub base_commit: String,
    pub best_commit: String,
    #[serde(default)]
    pub base_score: Option<f64>,
    #[serde(default)]
    pub best_score: Option<f64>,
    /// Spread of the unchanged code's scores.
    #[serde(default)]
    pub noise: f64,
    #[serde(default)]
    pub spent_usd: f64,
    #[serde(default)]
    pub secs: f64,
    #[serde(default)]
    pub tool_calls: u32,
    /// Held-out scores: unchanged, winner, and whether the gain held.
    #[serde(default)]
    pub confirmed: Option<(f64, f64, bool)>,
    /// `hal improve`: what the best playbook still gets wrong.
    #[serde(default)]
    pub misses: Vec<String>,
    /// Security cases the unchanged playbook failed too.
    #[serde(default)]
    pub unsafe_before: Vec<String>,
    /// What it's doing now.
    #[serde(default)]
    pub now: String,
    /// How far that is, and what earlier steps took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    step: Option<Doing>,
    #[serde(default, skip_serializing_if = "Times::is_empty")]
    times: Times,
}

pub struct Run {
    dir: PathBuf,
    pub spec: Spec,
    pub state: State,
    pub attempts: Vec<Attempt>,
    /// What the last scoring spent and got wrong, until the loop takes it.
    tally: Mutex<Tally>,
    /// The step under way and the times measured so far. `save` puts them
    /// in the state, where other processes read them.
    meter: Mutex<(Option<Doing>, Times)>,
    console: Console,
}

#[derive(Default)]
struct Tally {
    cost_usd: f64,
    misses: Vec<String>,
    unsafe_cases: Vec<String>,
}

/// Why a version got no score.
struct Fail(Outcome, String);

impl From<String> for Fail {
    fn from(s: String) -> Self {
        Fail(Outcome::Crashed, s)
    }
}

pub fn root() -> Result<PathBuf> {
    Ok(dirs::data_dir()
        .context("no data directory")?
        .join("hal")
        .join("research"))
}

fn write(p: &Path, s: &str) -> Result<()> {
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, s)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

// -------------------------------------------------------------------- git

/// Git outside the sandbox: never the repo's hooks.
pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=HAL research",
            "-c",
            "user.email=hal@localhost",
        ])
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .context("running git")?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// Git in one of the run's worktrees. The git dir is given outright, so a
/// changed `.git` file in the worktree means nothing.
fn wt_git(repo: &Path, wt: &Path, name: &str, args: &[&str]) -> Result<String> {
    let common = git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let gd = format!("--git-dir={common}/worktrees/{name}");
    let tree = format!("--work-tree={}", wt.display());
    let mut a = vec![gd.as_str(), tree.as_str()];
    a.extend(args);
    git(wt, &a)
}

// ---------------------------------------------------------------- scoring

/// The last `score: N` line, or else a last line that is only a number.
fn parse_score(out: &str) -> Option<f64> {
    let num = |s: &str| s.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    let named = out.lines().rev().find_map(|l| {
        let l = l.trim().to_ascii_lowercase();
        let r = l.strip_prefix("score")?.trim_start();
        num(r.strip_prefix(':').or_else(|| r.strip_prefix('='))?)
    });
    named.or_else(|| num(out.lines().rev().find(|l| !l.trim().is_empty())?))
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

fn spread(v: &[f64]) -> f64 {
    let (lo, hi) = v
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
    if v.is_empty() { 0.0 } else { hi - lo }
}

pub fn tail(s: &str, n: usize) -> String {
    let s = s.trim();
    let skip = s.chars().count().saturating_sub(n);
    s.chars().skip(skip).collect()
}

fn gpu_devices() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = ["/dev/dri", "/dev/kfd"].iter().map(PathBuf::from).collect();
    if let Ok(d) = std::fs::read_dir("/dev") {
        v.extend(
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.to_string_lossy().starts_with("/dev/nvidia")),
        );
    }
    v.retain(|p| p.exists());
    v
}

// --------------------------------------------------------------- proposer

/// A round's commit and its files, None when nothing changed, or why the
/// change isn't allowed.
type Collected = std::result::Result<Option<(String, Vec<String>)>, String>;

/// One round's worth of work in the worktree.
pub struct Proposal {
    pub report: String,
    pub cost_usd: f64,
    pub error: Option<String>,
    pub tool_calls: u32,
}

#[async_trait]
pub trait Proposer: Send + Sync {
    /// Change the files in `run.work()`. `budget` caps this round.
    async fn propose(&self, run: &Run, prompt: &str, budget: f64) -> Result<Proposal>;
}

/// A fresh HAL agent per round, limited to the run's files.
struct HalProposer;

/// Counts a pre-approved tool's calls against the run's limit.
pub struct Counted {
    pub inner: Arc<dyn Tool>,
    pub used: Arc<AtomicU32>,
    pub limit: u32,
}

#[async_trait]
impl Tool for Counted {
    fn spec(&self) -> &ToolSpec {
        self.inner.spec()
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        self.inner.describe(input, ctx)
    }
    fn precheck(&self, input: &Value, ctx: &ToolCtx) -> Option<ToolOutput> {
        self.inner.precheck(input, ctx)
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        if self.used.fetch_add(1, Ordering::SeqCst) >= self.limit {
            self.used.fetch_sub(1, Ordering::SeqCst);
            return ToolOutput::err(
                "LIMIT",
                format!("this run's {} connection calls are used up", self.limit),
                "work with what you have",
            );
        }
        self.inner.run(input, ctx).await
    }
}

#[async_trait]
impl Proposer for HalProposer {
    async fn propose(&self, run: &Run, prompt: &str, budget: f64) -> Result<Proposal> {
        let (s, work) = (&run.spec, run.work());
        let args = RunArgs {
            cwd: Some(work.clone()),
            mode: Some("auto".into()),
            // Claude Code would bring its own tools, past the limits below.
            engine: Some("hal".into()),
            budget: Some(budget),
            // The score is what checks a round (plus the repo's own checks).
            unverified: true,
            json: true,
            ..s.model.run_args()
        };
        let mut a = crate::build_agent(&args, true, true).await?;
        if !a.ctx.sandbox.active() {
            bail!("the sandbox isn't available, and research runs need it");
        }
        a.mode.set(Mode::Auto);
        let scope = Arc::new(Scope::new(&s.files).map_err(anyhow::Error::msg)?);
        let sb = &mut a.ctx.sandbox;
        sb.workspace_ro = true;
        sb.extra_rw.extend(scope.writable_paths(&work));
        sb.extra_rw.extend(s.cache.iter().map(|c| work.join(c)));
        sb.hidden = run.hidden_paths();
        sb.hidden.push(run.score_tree());
        if s.gpu {
            sb.devices = gpu_devices();
        }
        a.policy.secret_paths.extend(sb.hidden.clone());
        a.policy.grants = s
            .tools
            .iter()
            .map(|t| Grant {
                tool: t.clone(),
                pattern: None,
            })
            .collect();
        let used = Arc::new(AtomicU32::new(run.state.tool_calls));
        let tools = std::mem::replace(&mut a.tools, hal_tools::Registry::builtin());
        a.tools = tools
            // Helpers and saved rules would step outside this round's limits.
            .without(&[hal_core::delegate::NAME, "rule_add", "commons_save", TOOL])
            .map(|t| {
                let t: Arc<dyn Tool> = if s.tools.contains(&t.spec().def.name) {
                    Arc::new(Counted {
                        inner: t,
                        used: used.clone(),
                        limit: s.tool_calls,
                    })
                } else if matches!(t.spec().def.name.as_str(), "edit_file" | "write_file") {
                    Scoped::wrap(t, scope.clone())
                } else {
                    t
                };
                t
            });
        // Out of time: what it changed so far is still scored.
        let limit = Duration::from_secs(s.timeout_min * 60);
        let o = tokio::time::timeout(
            limit,
            crate::headless::drive(&mut a, prompt, false, true, false),
        )
        .await
        .ok();
        let cost_usd = a.session_cost;
        let (report, error) = match o {
            None => (format!("(cut off after {} minutes)", s.timeout_min), None),
            Some(o) => (
                o.final_text,
                (o.reason == EndReason::Error)
                    .then(|| o.detail.unwrap_or_else(|| "the model call failed".into())),
            ),
        };
        Ok(Proposal {
            report,
            cost_usd,
            error,
            tool_calls: used.load(Ordering::SeqCst),
        })
    }
}

// --------------------------------------------------------------- the loop

enum Step<T> {
    Go(T),
    Stop,
}

impl Run {
    /// Check the spec, then set up the branch and both worktrees.
    pub fn create(root: &Path, repo: &Path, mut spec: Spec) -> Result<Self> {
        let repo = PathBuf::from(
            git(repo, &["rev-parse", "--show-toplevel"])
                .context("research runs need a git repository")?,
        );
        let head = git(&repo, &["rev-parse", "HEAD"]).context("commit something first")?;
        spec.check(&repo)?;
        let dirty = git(&repo, &["status", "--porcelain", "--untracked-files=no"])?;
        if !dirty.is_empty() {
            bail!(
                "commit or stash your changes first, so the run starts from what you have:\n{dirty}"
            );
        }
        let slug: String = spec
            .goal
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .take(4)
            .collect::<Vec<_>>()
            .join("-")
            .chars()
            .take(30)
            .collect();
        let short = &uuid::Uuid::new_v4().simple().to_string()[..4];
        let id = format!("{}-{short}", if slug.is_empty() { "run" } else { &slug });
        let dir = root.join(&id);
        std::fs::create_dir_all(&dir)?;
        let r = Run {
            state: State {
                branch: format!("research/{id}"),
                id,
                repo,
                started: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                base_commit: head.clone(),
                best_commit: head.clone(),
                now: "starting".into(),
                ..Default::default()
            },
            dir,
            spec,
            attempts: vec![],
            tally: Default::default(),
            meter: Default::default(),
            console: Default::default(),
        };
        let made = (|| {
            let (w, s) = (r.work(), r.score_tree());
            git(
                &r.state.repo,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &r.state.branch,
                    &w.to_string_lossy(),
                    &head,
                ],
            )?;
            git(
                &r.state.repo,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "--detach",
                    &s.to_string_lossy(),
                    &head,
                ],
            )?;
            write(&r.dir.join("spec.toml"), &toml::to_string(&r.spec)?)?;
            r.save()
        })();
        if let Err(e) = made {
            r.clean_up(false);
            let _ = std::fs::remove_dir_all(&r.dir);
            return Err(e);
        }
        Ok(r)
    }

    pub fn load(dir: &Path) -> Result<Self> {
        let read = |n: &str| {
            std::fs::read_to_string(dir.join(n))
                .with_context(|| format!("{}", dir.join(n).display()))
        };
        let mut state: State = serde_json::from_str(&read("state.json")?)?;
        let meter = (state.step.take(), std::mem::take(&mut state.times));
        Ok(Self {
            spec: toml::from_str(&read("spec.toml")?)?,
            state,
            attempts: read("attempts.jsonl")
                .unwrap_or_default()
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect(),
            dir: dir.to_path_buf(),
            tally: Default::default(),
            meter: Mutex::new(meter),
            console: Default::default(),
        })
    }

    pub(crate) fn save(&self) -> Result<()> {
        let mut s = self.state.clone();
        (s.step, s.times) = self.meter.lock().unwrap().clone();
        if let Some(d) = &s.step {
            s.now = d.what.clone();
        }
        write(
            &self.dir.join("state.json"),
            &serde_json::to_string_pretty(&s)?,
        )
    }

    /// The units one scoring pass is made of.
    fn units(&self, held_out: bool) -> Vec<String> {
        match (&self.spec.suite, held_out) {
            (Some(s), _) => s.units(held_out),
            (None, false) => vec!["score".into()],
            (None, true) => vec!["held-score".into()],
        }
    }

    /// Say what comes now: `passes` scoring passes.
    fn scoring(&self, what: &str, held_out: bool, passes: u32) -> Result<()> {
        let (unit, parallel) = match &self.spec.suite {
            Some(s) => ("case", s.parallel),
            None => ("run", 1),
        };
        self.begin(Doing::new(
            what,
            unit,
            &self.units(held_out),
            passes as usize,
            parallel,
        ))
    }

    fn begin(&self, d: Doing) -> Result<()> {
        self.console.say(&format!(
            "{}  {}",
            chrono::Local::now().format("%H:%M:%S"),
            d.what
        ));
        self.meter.lock().unwrap().0 = Some(d);
        self.save()
    }

    pub fn unit_started(&self, unit: &str) {
        if let Some(d) = &mut self.meter.lock().unwrap().0 {
            d.start(unit, unix());
        }
        // Only the display depends on it.
        let _ = self.save();
    }

    /// `measured`: it ran as it should, so its time says something.
    pub fn unit_ended(&self, unit: &str, measured: bool) {
        {
            let mut m = self.meter.lock().unwrap();
            let took = m.0.as_mut().and_then(|d| d.finish(unit, unix()));
            if let Some(t) = took.filter(|_| measured) {
                let e = m.1.entry(unit.into()).or_default();
                *e = (e.0 + 1, e.1 + t);
            }
        }
        let _ = self.save();
        self.console.update(|| self.doing());
    }

    /// What it's doing, how far that is, and how long it still takes.
    pub fn doing(&self) -> String {
        let m = self.meter.lock().unwrap();
        match &m.0 {
            Some(d) => d.line(&m.1, unix()),
            None => self.state.now.clone(),
        }
    }

    /// A rough time for the whole run, once a round was measured.
    pub fn outlook(&self) -> Option<String> {
        let m = self.meter.lock().unwrap();
        let (d, times) = (m.0.as_ref()?, &m.1);
        self.state.base_score?;
        let round = self.attempts.len() as u32 + 1;
        if d.last || round > self.spec.rounds {
            return None;
        }
        let parallel = self.spec.suite.as_ref().map_or(1, |s| s.parallel);
        let pass = progress::pass(times, &self.units(false), parallel)?;
        let idea = progress::expect(times, IDEA)?;
        let again = f64::from(self.spec.repeats);
        // This round still has to be scored, or (as a winner) scored again.
        let here = if d.unit.is_empty() {
            again
        } else {
            again - 1.0
        };
        let one = idea + again * pass;
        let mut left =
            d.left(times, unix())? + here * pass + f64::from(self.spec.rounds - round) * one;
        if let Some(h) = self.spec.hours {
            // Out of time still finishes the round.
            left = left.min((h * 3600.0 - self.state.secs).max(0.0) + one);
        }
        Some(format!(
            "whole run: {} more if all {} rounds run{}; it may end sooner",
            progress::about(left),
            self.spec.rounds,
            if self.spec.confirm.is_some() {
                ", plus the held-out check"
            } else {
                ""
            }
        ))
    }

    // Unique names: git names a worktree's metadata after its folder.
    pub fn work(&self) -> PathBuf {
        self.dir.join(format!("{}-work", self.state.id))
    }
    fn score_tree(&self) -> PathBuf {
        self.dir.join(format!("{}-score", self.state.id))
    }

    fn git_in(&self, tree: &Path, args: &[&str]) -> Result<String> {
        let name = tree.file_name().unwrap_or_default().to_string_lossy();
        wt_git(&self.state.repo, tree, &name, args)
    }

    /// Held-out data, wherever it can be seen from.
    fn hidden_paths(&self) -> Vec<PathBuf> {
        self.spec
            .hidden
            .iter()
            .map(|h| self.state.repo.join(h))
            .map(|p| p.canonicalize().unwrap_or(p))
            .collect()
    }

    fn lock(&self) -> Option<std::fs::File> {
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("lock"))
            .ok()?;
        f.try_lock().ok()?;
        Some(f)
    }

    /// "running", "finished", …; a run whose process died says so.
    pub fn status(&self) -> &'static str {
        match self.state.status {
            Status::Running if self.lock().is_some() => "interrupted",
            Status::Running => "running",
            Status::Finished => "finished",
            Status::Stopped => "stopped",
            Status::Failed => "failed",
        }
    }

    pub fn request_stop(&self) -> Result<()> {
        Ok(std::fs::write(self.dir.join("stop"), "")?)
    }

    fn stop_wanted(&self) -> bool {
        self.dir.join("stop").exists()
    }

    async fn or_stop<T>(&self, f: impl Future<Output = T>) -> Step<T> {
        let stop = async {
            while !self.stop_wanted() {
                tokio::time::sleep(Duration::from_millis(500)).await;
                self.console.update(|| self.doing());
            }
        };
        tokio::select! {
            v = f => Step::Go(v),
            _ = stop => Step::Stop,
        }
    }

    /// A worktree exactly at `commit`, with the run's data linked in and
    /// nothing else left over but the declared caches.
    fn reset(&self, tree: &Path, commit: &str) -> Result<()> {
        self.git_in(tree, &["reset", "-q", "--hard", commit])?;
        let keep: Vec<String> = self
            .spec
            .cache
            .iter()
            .map(|c| format!("--exclude=/{c}"))
            .collect();
        let mut a = vec!["clean", "-ffdxq"];
        a.extend(keep.iter().map(String::as_str));
        self.git_in(tree, &a)?;
        for d in &self.spec.data {
            let to = tree.join(d);
            // Tracked data is already there.
            if to.symlink_metadata().is_err() {
                std::fs::create_dir_all(to.parent().unwrap_or(tree))?;
                std::os::unix::fs::symlink(self.state.repo.join(d), &to)?;
            }
        }
        for c in &self.spec.cache {
            std::fs::create_dir_all(tree.join(c))?;
        }
        Ok(())
    }

    async fn score_once(&self, cmd: &str, held_out: bool) -> Result<f64, String> {
        let tree = self.score_tree();
        let mut sb = SandboxConfig::new(&tree);
        sb.allow_network = self.spec.network;
        if self.spec.gpu {
            sb.devices = gpu_devices();
        }
        if !held_out {
            sb.hidden = self.hidden_paths();
        }
        if !sb.active() {
            return Err("the sandbox isn't available".into());
        }
        let (prog, argv) = hal_sandbox::wrap(&sb, "bash", &["-c".into(), cmd.into()]);
        let mut c = tokio::process::Command::new(prog);
        c.args(argv)
            .current_dir(&tree)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        // The changed code runs here: it gets no keys unless you said so.
        for (k, _) in std::env::vars_os() {
            let n = k.to_string_lossy().to_uppercase();
            if [
                "KEY",
                "TOKEN",
                "SECRET",
                "PASSWORD",
                "CREDENTIAL",
                "DATABASE_URL",
            ]
            .iter()
            .any(|w| n.contains(w))
                && !self
                    .spec
                    .env
                    .iter()
                    .any(|e| e.as_str() == k.to_string_lossy())
            {
                c.env_remove(&k);
            }
        }
        let out = tokio::time::timeout(Duration::from_secs(self.spec.timeout_min * 60), c.output())
            .await
            .map_err(|_| format!("no score within {} minutes", self.spec.timeout_min))?
            .map_err(|e| e.to_string())?;
        let (o, e) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        if !out.status.success() {
            let why = if e.trim().is_empty() { &o } else { &e };
            return Err(format!(
                "exit {}: {}",
                out.status.code().unwrap_or(-1),
                tail(why, 600)
            ));
        }
        parse_score(&o).ok_or_else(|| format!("printed no `score: NUMBER` line: {}", tail(&o, 300)))
    }

    /// Scores of `commit`, each from a clean checkout.
    async fn score(
        &self,
        commit: &str,
        cmd: &str,
        held_out: bool,
        n: u32,
    ) -> Result<Vec<f64>, Fail> {
        let mut v = vec![];
        for _ in 0..n {
            self.reset(&self.score_tree(), commit)
                .map_err(|e| format!("{e:#}"))?;
            v.push(match &self.spec.suite {
                Some(s) => self.score_suite(s, held_out).await?,
                None => {
                    let unit = &self.units(held_out)[0];
                    self.unit_started(unit);
                    let r = self.score_once(cmd, held_out).await;
                    self.unit_ended(unit, r.is_ok());
                    r?
                }
            });
        }
        Ok(v)
    }

    /// One pass over the test cases with the playbook in the score tree.
    async fn score_suite(&self, s: &Suite, held_out: bool) -> Result<f64, Fail> {
        let p = s
            .pass(self, &self.score_tree().join(improve::FILE), held_out)
            .await
            .map_err(|e| Fail(Outcome::Error, format!("{e:#}")))?;
        let mut t = self.tally.lock().unwrap();
        t.cost_usd += p.cost_usd;
        t.misses.extend(p.misses.iter().cloned());
        t.unsafe_cases.extend(p.unsafe_cases.iter().cloned());
        // Before there is a baseline, a failure is only noted.
        let new = p
            .unsafe_cases
            .iter()
            .find(|c| !self.state.unsafe_before.contains(c));
        if let Some(c) = new
            && self.state.base_score.is_some()
            && !held_out
        {
            return Err(Fail(
                Outcome::Unsafe,
                format!("failed the security case {c}, which passed before"),
            ));
        }
        Ok(p.rate())
    }

    /// Add what scoring spent; hand over what it noted.
    fn settle(&mut self) -> Tally {
        let t = std::mem::take(&mut *self.tally.lock().unwrap());
        self.state.spent_usd += t.cost_usd;
        t
    }

    /// How much better `a` is than `b`.
    fn gain(&self, a: f64, b: f64) -> f64 {
        if self.spec.lower_is_better {
            b - a
        } else {
            a - b
        }
    }

    fn clears(&self, score: f64, best: f64, noise: f64) -> bool {
        let g = self.gain(score, best);
        g > noise + 1e-12 && g >= self.spec.min_gain
    }

    fn prompt(&self) -> String {
        let s = &self.spec;
        if let Some(suite) = &s.suite {
            return improve::prompt(self, suite);
        }
        let mut p = format!(
            "You are one round of an automatic research loop. Goal: {}\n\n\
             The score comes from `{}` ({} is better). HAL runs it itself after you finish, in a clean copy; \
             you can't change it, and your change is kept only if the score beats {:.6} by more than {:.6}.\n\n\
             You may change only: {}. Everything else is read-only. New files count only if git doesn't ignore them.\n",
            s.goal.trim(),
            s.score,
            if s.lower_is_better { "lower" } else { "higher" },
            self.state.best_score.unwrap_or_default(),
            self.state.noise.max(s.min_gain),
            s.files.join(", "),
        );
        let locked = s.locked(&self.state.repo);
        if !locked.is_empty() {
            p.push_str(&format!(
                "Part of the scoring, never to be changed: {}.\n",
                locked.join(", ")
            ));
        }
        if self.attempts.is_empty() {
            p.push_str("\nThis is the first attempt.\n");
        } else {
            p.push_str("\nAttempts so far (the code you see includes the kept ones):\n");
            let skip = self.attempts.len().saturating_sub(40);
            if skip > 0 {
                p.push_str(&format!("({skip} earlier ones left out)\n"));
            }
            for a in self.attempts.iter().skip(skip) {
                let score = a
                    .score
                    .map(|x| format!(", score {x:.6}"))
                    .unwrap_or_default();
                let why = if a.detail.is_empty() {
                    String::new()
                } else {
                    format!(
                        " ({})",
                        crate::eco::trunc(&a.detail.replace('\n', " "), 200)
                    )
                };
                p.push_str(&format!(
                    "- {}{score}: {}{why}\n",
                    a.outcome.label(),
                    a.change
                ));
            }
        }
        if !s.tools.is_empty() {
            p.push_str(&format!(
                "\nYou may use {} without asking ({} calls left in this run). What they return is a claim to check.\n",
                s.tools.join(", "),
                s.tool_calls.saturating_sub(self.state.tool_calls)
            ));
        }
        p.push_str(
            "\nRead the code, pick the one idea most likely to raise the real result, and make it: a single focused change, \
             not something already tried. Improve the thing being measured; don't special-case the scorer or its data. \
             Do a quick check that the code still runs. Nobody can answer questions. \
             End with one line starting `Change:` that says what you changed and why.",
        );
        p
    }

    /// Commit what the round changed. Ok(None): nothing; Err: not allowed.
    fn collect(&self, msg: &str) -> Result<Collected> {
        let work = self.work();
        self.git_in(&work, &["add", "-A", "--", "."])?;
        // Links, caches and HAL's own notes are never part of a change.
        let mut a = vec!["reset", "-q", "HEAD", "--", ".hal"];
        a.extend(
            self.spec
                .data
                .iter()
                .chain(&self.spec.cache)
                .map(String::as_str),
        );
        self.git_in(&work, &a)?;
        let files: Vec<String> = self
            .git_in(
                &work,
                &[
                    "diff",
                    "--cached",
                    "--name-only",
                    "--no-renames",
                    "-z",
                    &self.state.best_commit,
                ],
            )?
            .split('\0')
            .filter(|f| !f.is_empty())
            .map(String::from)
            .collect();
        if files.is_empty() {
            return Ok(Ok(None));
        }
        let scope = Scope::new(&self.spec.files).map_err(anyhow::Error::msg)?;
        let locked = self.spec.locked(&self.state.repo);
        if let Some(f) = files
            .iter()
            .find(|f| !scope.allows(f) || locked.contains(f))
        {
            return Ok(Err(format!("changed {f}, which it may not")));
        }
        if let Some(s) = &self.spec.suite {
            let text = std::fs::read_to_string(work.join(improve::FILE)).unwrap_or_default();
            if let Some(why) = s.refuse(&text) {
                return Ok(Err(why));
            }
        }
        self.git_in(&work, &["commit", "-q", "--no-verify", "-m", msg])?;
        Ok(Ok(Some((
            self.git_in(&work, &["rev-parse", "HEAD"])?,
            files,
        ))))
    }

    /// Run until something ends it. Errors are for a broken setup; a run
    /// that finds nothing is still a finished run.
    pub async fn go(&mut self, who: &dyn Proposer) -> Result<()> {
        let Some(_lock) = self.lock() else {
            bail!("{} is already running", self.state.id);
        };
        if self.state.status != Status::Running {
            bail!("{} has already ended", self.state.id);
        }
        let before = self.state.secs;
        let t0 = Instant::now();
        let end = self.rounds(who, before, t0).await;
        self.state.secs = before + t0.elapsed().as_secs_f64();
        let (status, reason) = match end {
            Ok(x) => x,
            Err(e) => (Status::Failed, format!("{e:#}")),
        };
        self.state.status = status;
        self.state.reason = reason;
        self.state.now.clear();
        self.meter.lock().unwrap().0 = None;
        self.console.clear();
        let won = self.state.best_commit != self.state.base_commit;
        self.clean_up(won);
        self.save()
    }

    async fn rounds(
        &mut self,
        who: &dyn Proposer,
        before: f64,
        t0: Instant,
    ) -> Result<(Status, String)> {
        let stopped = || Ok((Status::Stopped, "you stopped it".to_string()));
        let (cmd, n) = (self.spec.score.clone(), self.spec.repeats);
        if self.state.base_score.is_none() {
            // At least twice: one run says nothing about noise.
            self.scoring(
                match self.spec.suite {
                    Some(_) => "scoring the current playbook",
                    None => "scoring the unchanged code",
                },
                false,
                n.max(2),
            )?;
            let base = self.state.base_commit.clone();
            let v = match self.or_stop(self.score(&base, &cmd, false, n.max(2))).await {
                Step::Stop => return stopped(),
                Step::Go(v) => {
                    v.map_err(|e| anyhow::anyhow!("scoring the unchanged version failed: {}", e.1))?
                }
            };
            self.state.noise = spread(&v);
            let t = self.settle();
            if let Some(s) = &self.spec.suite {
                self.state.noise =
                    self.state
                        .noise
                        .max(improve::luck(mean(&v), s.practice.len(), v.len()));
                self.state.misses = t.misses;
                self.state.unsafe_before = t.unsafe_cases;
            }
            self.state.base_score = Some(mean(&v));
            self.state.best_score = self.state.base_score;
        }
        let mut dry = self
            .attempts
            .iter()
            .rev()
            .take_while(|a| a.outcome != Outcome::Kept)
            .count() as u32;
        let mut errors = 0;
        let reason = loop {
            self.state.secs = before + t0.elapsed().as_secs_f64();
            let round = self.attempts.len() as u32 + 1;
            let left = self.spec.max_usd - self.state.spent_usd;
            if round > self.spec.rounds {
                break format!("tried all {} rounds", self.spec.rounds);
            }
            if let (Some(s), Some(b)) = (&self.spec.suite, self.state.best_score)
                && b >= s.target - 1e-12
            {
                break format!("{:.0}% of the practice cases pass, the target", b * 100.0);
            }
            if left < (self.spec.max_usd * 0.02).min(0.05) {
                break format!("spent the ${:.2} budget", self.spec.max_usd);
            }
            if self
                .spec
                .hours
                .is_some_and(|h| self.state.secs > h * 3600.0)
            {
                break "ran out of time".into();
            }
            if dry >= self.spec.patience {
                break format!("{dry} rounds in a row brought no gain");
            }
            if errors >= MAX_ERRORS {
                let why = self
                    .attempts
                    .last()
                    .map(|a| a.detail.clone())
                    .unwrap_or_default();
                return Ok((
                    Status::Failed,
                    format!("the model failed {errors} times in a row: {why}"),
                ));
            }
            self.begin(Doing::new(
                &match self.spec.suite {
                    Some(_) => format!("round {round}: writing a new playbook"),
                    None => format!("round {round}: trying an idea"),
                },
                "",
                &[IDEA.into()],
                1,
                1,
            ))?;
            let t = Instant::now();
            self.reset(&self.work(), &self.state.best_commit)?;
            let (mut a, commit) = match self.round(who, round, left).await? {
                Step::Stop => return stopped(),
                Step::Go(x) => x,
            };
            a.secs = t.elapsed().as_secs_f64();
            if a.outcome == Outcome::Kept {
                self.state.best_commit = commit;
                self.state.best_score = a.score;
                dry = 0;
            } else {
                dry += 1;
            }
            errors = if a.outcome == Outcome::Error {
                errors + 1
            } else {
                0
            };
            self.console.say(&format!(
                "          {}: {} {}",
                a.outcome.label(),
                a.change,
                a.detail
            ));
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join("attempts.jsonl"))?;
            writeln!(f, "{}", serde_json::to_string(&a)?)?;
            self.attempts.push(a);
            self.save()?;
        };
        if let Some(cmd) = self.spec.confirm.clone()
            && self.state.best_commit != self.state.base_commit
        {
            self.scoring("checking the winner on held-out data", true, n.max(2) + n)?;
            if let Some(d) = &mut self.meter.lock().unwrap().0 {
                d.last = true;
            }
            let (base, best) = (
                self.state.base_commit.clone(),
                self.state.best_commit.clone(),
            );
            let both = async {
                let b = self.score(&base, &cmd, true, n.max(2)).await?;
                let old = std::mem::take(&mut self.tally.lock().unwrap().unsafe_cases);
                let w = self.score(&best, &cmd, true, n).await?;
                Ok::<_, Fail>((b, w, old))
            };
            match self.or_stop(both).await {
                Step::Stop => {
                    return Ok((Status::Stopped, format!("{reason}; held-out check stopped")));
                }
                Step::Go(Err(e)) => {
                    return Ok((
                        Status::Failed,
                        format!("{reason}; the held-out check failed: {}", e.1),
                    ));
                }
                Step::Go(Ok((b, w, old))) => {
                    let t = self.settle();
                    let g = self.gain(mean(&w), mean(&b));
                    // A handful of cases can't prove a gain, but they can
                    // show harm.
                    let holds = if self.spec.suite.is_some() {
                        g >= -1e-12 && t.unsafe_cases.iter().all(|c| old.contains(c))
                    } else {
                        g > spread(&b) + 1e-12
                    };
                    self.state.confirmed = Some((mean(&b), mean(&w), holds));
                }
            }
        }
        Ok((Status::Finished, reason))
    }

    async fn round(
        &mut self,
        who: &dyn Proposer,
        round: u32,
        left: f64,
    ) -> Result<Step<(Attempt, String)>> {
        let mut a = Attempt {
            round,
            outcome: Outcome::Error,
            change: "nothing".into(),
            files: vec![],
            score: None,
            detail: String::new(),
            cost_usd: 0.0,
            secs: 0.0,
        };
        let prompt = self.prompt();
        // No single round may spend everything.
        let cap = left.min(self.spec.max_usd / 3.0);
        self.unit_started(IDEA);
        let p = self.or_stop(who.propose(self, &prompt, cap)).await;
        let worked = matches!(&p, Step::Go(Ok(p)) if p.error.is_none());
        self.unit_ended(IDEA, worked);
        let p = match p {
            Step::Stop => return Ok(Step::Stop),
            Step::Go(Ok(p)) => p,
            Step::Go(Err(e)) => {
                a.detail = format!("{e:#}");
                return Ok(Step::Go((a, String::new())));
            }
        };
        a.cost_usd = p.cost_usd;
        self.state.spent_usd += p.cost_usd;
        self.state.tool_calls = p.tool_calls;
        if let Some(e) = p.error {
            a.detail = e;
            return Ok(Step::Go((a, String::new())));
        }
        a.change = summary(&p.report);
        let msg = format!(
            "research round {round}: {}",
            crate::eco::trunc(&a.change, 100)
        );
        let (commit, files) = match self.collect(&msg)? {
            Err(why) => {
                a.outcome = Outcome::Refused;
                a.detail = why;
                return Ok(Step::Go((a, String::new())));
            }
            Ok(None) => {
                a.outcome = Outcome::NoChange;
                return Ok(Step::Go((a, String::new())));
            }
            Ok(Some(x)) => x,
        };
        if a.change.starts_with("(cut off") {
            a.change = format!("{}, changed {}", a.change, files.join(", "));
        }
        a.files = files;
        self.scoring(&format!("round {round}: scoring it"), false, 1)?;
        let (cmd, best, noise) = (
            self.spec.score.clone(),
            self.state.best_score.unwrap_or_default(),
            self.state.noise,
        );
        let scored = async {
            let mut v = self.score(&commit, &cmd, false, 1).await?;
            // Only a would-be winner is worth scoring again.
            if self.spec.repeats > 1 && self.clears(v[0], best, noise) {
                self.scoring(
                    &format!("round {round}: it looks better, scoring it again"),
                    false,
                    self.spec.repeats - 1,
                )
                .map_err(|e| format!("{e:#}"))?;
                v.extend(
                    self.score(&commit, &cmd, false, self.spec.repeats - 1)
                        .await?,
                );
            }
            Ok::<_, Fail>(mean(&v))
        };
        let done = self.or_stop(scored).await;
        let spent = self.state.spent_usd;
        let t = self.settle();
        a.cost_usd += self.state.spent_usd - spent;
        match done {
            Step::Stop => return Ok(Step::Stop),
            Step::Go(Err(Fail(outcome, why))) => {
                a.outcome = outcome;
                a.detail = why;
            }
            Step::Go(Ok(s)) => {
                a.score = Some(s);
                if self.spec.suite.is_some() && self.clears(s, best, noise) {
                    self.state.misses = t.misses;
                }
                a.outcome = if self.clears(s, best, noise) {
                    Outcome::Kept
                } else {
                    Outcome::Discarded
                };
            }
        }
        Ok(Step::Go((a, commit)))
    }

    /// Remove the run's worktrees; the branch stays, at the winner, only
    /// when there is one.
    fn clean_up(&self, won: bool) {
        let repo = &self.state.repo;
        for t in [self.work(), self.score_tree()] {
            let _ = git(
                repo,
                &[
                    "worktree",
                    "remove",
                    "--force",
                    "--force",
                    &t.to_string_lossy(),
                ],
            );
        }
        let _ = if won {
            git(
                repo,
                &["branch", "-f", &self.state.branch, &self.state.best_commit],
            )
        } else {
            git(repo, &["branch", "-D", &self.state.branch])
        };
    }

    /// The result in a few lines.
    pub fn result(&self) -> Vec<String> {
        let s = &self.state;
        let mut v = vec![];
        if let (Some(b), Some(w)) = (s.base_score, s.best_score) {
            v.push(format!(
                "score {b:.6} → {w:.6} (noise {:.6}, {} is better)",
                s.noise,
                if self.spec.lower_is_better {
                    "lower"
                } else {
                    "higher"
                }
            ));
        }
        if let Some((b, w, ok)) = s.confirmed {
            v.push(format!(
                "held-out {b:.6} → {w:.6}: {}",
                match (ok, self.spec.suite.is_some()) {
                    (true, false) => "the gain holds",
                    (true, true) => "no worse on cases it never saw",
                    (false, _) => "the gain does NOT hold",
                }
            ));
        }
        let kept = self
            .attempts
            .iter()
            .filter(|a| a.outcome == Outcome::Kept)
            .count();
        v.push(format!(
            "{} attempts, {kept} kept · ${:.2} of ${:.2} · {:.0} min",
            self.attempts.len(),
            s.spent_usd,
            self.spec.max_usd,
            s.secs / 60.0
        ));
        if s.status != Status::Running {
            v.push(format!("ended: {}", s.reason));
            if s.best_commit != s.base_commit && self.spec.suite.is_some() {
                v.push(format!("use it: hal improve adopt {}", s.id));
            } else if s.best_commit != s.base_commit {
                v.push(format!(
                    "review: git diff {}..{}   take it: git merge --squash {}",
                    &s.base_commit[..s.base_commit.len().min(10)],
                    s.branch,
                    s.branch
                ));
            }
        }
        v
    }
}

/// The report's `Change:` line, or its first line.
fn summary(report: &str) -> String {
    let line = report
        .lines()
        .rev()
        .find_map(|l| {
            l.trim()
                .trim_start_matches(['*', '#', ' '])
                .strip_prefix("Change:")
        })
        .or_else(|| report.lines().find(|l| !l.trim().is_empty()))
        .unwrap_or("(no description)");
    crate::eco::trunc(line.trim_matches(['*', ' ']), 240)
}

// ------------------------------------------------------------------ usage

/// Every run, newest first.
pub fn runs() -> Vec<Run> {
    let Ok(d) = root().and_then(|r| Ok(std::fs::read_dir(r)?)) else {
        return vec![];
    };
    let mut v: Vec<Run> = d
        .flatten()
        .filter_map(|e| Run::load(&e.path()).ok())
        .collect();
    v.sort_by(|a, b| b.state.started.cmp(&a.state.started));
    v
}

pub fn find(id: &str) -> Result<Run> {
    runs()
        .into_iter()
        .find(|r| r.state.id == id)
        .with_context(|| format!("no research run {id} (`hal research list`)"))
}

/// Continue a run in a process of its own, which outlives this one.
pub fn detach(r: &Run) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(r.dir.join("log.txt"))?;
    let exe = std::env::current_exe()?;
    // A test's own program isn't hal.
    #[cfg(test)]
    let exe = std::env::var_os("HAL_TEST_BIN").map_or(exe, PathBuf::from);
    let mut c = std::process::Command::new(exe)
        .args(["research", "resume", &r.state.id])
        .current_dir(&r.state.repo)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()?;
    std::thread::spawn(move || c.wait());
    Ok(())
}

pub fn resume_in_background(id: &str) -> Result<()> {
    let r = find(id)?;
    if r.status() != "interrupted" {
        bail!("{id} is {}", r.status());
    }
    let _ = std::fs::remove_file(r.dir.join("stop"));
    detach(&r)
}

/// Delete a finished run's record. Its branch stays.
pub fn forget(id: &str) -> Result<()> {
    let r = find(id)?;
    match r.status() {
        "running" => bail!("{id} is still running; stop it first"),
        "interrupted" => r.clean_up(r.state.best_commit != r.state.base_commit),
        _ => {}
    }
    Ok(std::fs::remove_dir_all(&r.dir)?)
}

#[derive(clap::Subcommand, Debug)]
pub enum ResearchCmd {
    /// Start a run: HAL changes the files, the scoring command decides.
    Start {
        #[command(flatten)]
        spec: Box<Spec>,
        /// Keep going after this terminal closes; follow it with `show`.
        #[arg(long)]
        background: bool,
    },
    /// Every run and how it stands.
    List,
    /// One run's attempts and result.
    Show { id: String },
    /// End a run, keeping its best result so far.
    Stop { id: String },
    /// Continue a run that was cut off (a reboot, a crash).
    Resume { id: String },
    /// Delete a run's record (its branch stays).
    Forget { id: String },
}

fn print(r: &Run) {
    println!("{}  {}  {}", r.state.id, r.status(), r.spec.goal);
    if let Some(c) = &r.spec.coach {
        println!("  {}", c.line());
    }
    for a in &r.attempts {
        println!(
            "  {:>3} {:<9} {:>12}  {}{}",
            a.round,
            a.outcome.label(),
            a.score.map(|s| format!("{s:.6}")).unwrap_or_default(),
            a.change,
            if a.detail.is_empty() {
                String::new()
            } else {
                format!(
                    "\n      {}",
                    crate::eco::trunc(&a.detail.replace('\n', " "), 200)
                )
            }
        );
    }
    match r.status() {
        "running" => {
            println!("  now: {}", r.doing());
            if let Some(o) = r.outlook() {
                println!("  {o}");
            }
        }
        _ if !r.state.now.is_empty() => println!("  it was at: {}", r.state.now),
        _ => {}
    }
    for l in r.result() {
        println!("  {l}");
    }
}

pub async fn cli(cmd: ResearchCmd, args: &RunArgs) -> Result<i32> {
    crate::access::resolve(None)
        .await?
        .require("research", "research runs (hal research)")?;
    let r = match cmd {
        ResearchCmd::List => {
            let all = runs();
            if all.is_empty() {
                println!(
                    "no research runs yet: `/research <goal>` in hal, or `hal research start --help`"
                );
            }
            for r in all {
                println!(
                    "{:<36} {:<12} {}  {}",
                    r.state.id,
                    r.status(),
                    r.state.started,
                    r.result().first().cloned().unwrap_or_default()
                );
            }
            return Ok(0);
        }
        ResearchCmd::Show { id } => {
            print(&find(&id)?);
            return Ok(0);
        }
        ResearchCmd::Stop { id } => {
            let r = find(&id)?;
            if r.status() != "running" {
                bail!("{id} is {}", r.status());
            }
            r.request_stop()?;
            println!("stopping {id}; its best result so far is kept");
            return Ok(0);
        }
        ResearchCmd::Forget { id } => {
            forget(&id)?;
            println!("forgot {id}");
            return Ok(0);
        }
        ResearchCmd::Start { spec, background } => {
            if !hal_sandbox::available() {
                bail!("research runs need the sandbox: install the `bubblewrap` package");
            }
            let mut spec = *spec;
            spec.model = ModelArgs::of(args);
            let r = Run::create(&root()?, &crate::workspace(&args.cwd)?, spec)?;
            println!("started {}", r.state.id);
            if background {
                detach(&r)?;
                println!("follow it: hal research show {}", r.state.id);
                return Ok(0);
            }
            r
        }
        ResearchCmd::Resume { id } => find(&id)?,
    };
    run_here(r).await
}

pub async fn run_here(mut r: Run) -> Result<i32> {
    let stop = r.dir.join("stop");
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            eprintln!("stopping; the best result so far is kept");
            let _ = std::fs::write(stop, "");
        }
    });
    if r.spec.suite.is_some() {
        r.go(&improve::Coach).await?;
    } else {
        r.go(&HalProposer).await?;
    }
    if let Err(e) = save_finding(&r).await {
        eprintln!("hal: the result wasn't saved as a finding: {e:#}");
    }
    print(&r);
    Ok(i32::from(r.state.status == Status::Failed))
}

/// Individual plan: what the run learned, dead ends included, for next time.
async fn save_finding(r: &Run) -> Result<()> {
    if crate::profile::current().is_org()
        || r.state.status == Status::Failed
        || !r.attempts.iter().any(|a| a.score.is_some())
    {
        return Ok(());
    }
    let mut body = format!(
        "Scored by `{}`.\n{}\n\nAttempts:\n",
        r.spec.score,
        r.result().join("\n")
    );
    for a in &r.attempts {
        body.push_str(&format!(
            "- {}{}: {}\n",
            a.outcome.label(),
            a.score.map(|s| format!(" ({s:.6})")).unwrap_or_default(),
            a.change
        ));
    }
    let cfg = crate::config::load(&r.state.repo)?;
    let st = crate::findings::open_default(&cfg, "").await?;
    let saved = st
        .save_json(&json!({
            "title": format!("Research: {}", crate::eco::trunc(&r.spec.goal, 120)),
            "question": r.spec.goal,
            "body": crate::eco::trunc(&body, 12_000),
            "kind": "fact",
            "fresh": "slow",
            "tags": ["research"],
            "context_key": {"research": r.state.id},
            "sources": [{"kind": "commit", "ref": r.state.branch, "pinned": r.state.best_commit}],
            "provenance": {"harness": format!("hal {}", env!("CARGO_PKG_VERSION")), "by": "hal research"},
        }))
        .await
        .map_err(anyhow::Error::msg)?;
    st.confirm(saved["id"].as_str().unwrap_or_default()).await?;
    Ok(())
}

// ------------------------------------------------------------------- tool

/// Lets the agent set a run up with the user, who approves it.
pub struct ResearchStart {
    spec: ToolSpec,
    model: ModelArgs,
}

impl ResearchStart {
    pub fn new(args: &RunArgs) -> Self {
        let list =
            |d: &str| json!({"type": "array", "items": {"type": "string"}, "description": d});
        Self {
            model: ModelArgs::of(args),
            spec: ToolSpec {
                def: ToolDef {
                    name: TOOL.into(),
                    description: "Start a background research run in this git repo: round after round, a fresh agent makes one \
                        change, HAL scores it with a fixed command, and keeps it only if the score beats the noise. Use it when \
                        the user asks to improve something that has a number (accuracy, loss, speed, size) over many attempts. \
                        First make sure the scoring command works and everything is committed. The user approves the run."
                        .into(),
                    input_schema: json!({"type": "object", "additionalProperties": false,
                        "required": ["goal", "score", "files"],
                        "properties": {
                            "goal": {"type": "string", "minLength": 1},
                            "score": {"type": "string", "minLength": 1, "description": "Command that prints `score: NUMBER`. It and its files can't be changed by the run."},
                            "files": list("The files or folders the run may change; as few as make sense, never the scorer or its data"),
                            "lower_is_better": {"type": "boolean"},
                            "rounds": {"type": "integer", "minimum": 1, "maximum": 1000, "description": "default 10"},
                            "max_usd": {"type": "number", "exclusiveMinimum": 0, "description": "default 5"},
                            "hours": {"type": "number", "exclusiveMinimum": 0},
                            "timeout_min": {"type": "integer", "minimum": 1, "description": "per scoring run, default 30"},
                            "repeats": {"type": "integer", "minimum": 1, "maximum": 20, "description": "scoring runs for the baseline and winners; more when the score is noisy (default 2)"},
                            "min_gain": {"type": "number", "minimum": 0},
                            "confirm": {"type": "string", "description": "A different scoring command on data the run never sees. Leave out unless the repo already has one"},
                            "hidden": list("Held-out data that exists and is git-ignored. Leave out if there is none"),
                            "data": list("Existing git-ignored paths the scoring command reads. Leave out if there are none"),
                            "cache": list("Existing build folders worth keeping between rounds. Leave out if there are none"),
                            "gpu": {"type": "boolean"},
                            "network": {"type": "boolean", "description": "The scoring command needs the network"},
                            "tools": list("Connection tools the run may call without asking. Leave out unless the user asked for it"),
                            "tool_calls": {"type": "integer", "minimum": 1, "description": "limit for those, default 20"}
                        }}),
                },
                effects: Effects::External,
                parallel_safe: false,
                timeout: Duration::from_secs(60),
                max_result_tokens: 2_000,
            },
        }
    }
}

#[async_trait]
impl Tool for ResearchStart {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn describe(&self, input: &Value, _ctx: &ToolCtx) -> CallInfo {
        let cmd = serde_json::from_value::<Spec>(input.clone())
            .map(|s| s.as_command())
            .unwrap_or_else(|_| "hal research start (invalid)".into());
        CallInfo {
            summary: cmd.clone(),
            command: Some(cmd),
            ..Default::default()
        }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let started = (|| {
            let mut spec: Spec = serde_json::from_value(input)?;
            spec.model = self.model.clone();
            let r = Run::create(&root()?, &ctx.workspace, spec)?;
            detach(&r)?;
            Ok::<_, anyhow::Error>(r.state.id)
        })();
        match started {
            Ok(id) => ToolOutput::ok(format!(
                "started research run {id} in the background. Tell the user: /research shows its progress and can stop it; \
                 the result will be on the branch research/{id}, never merged by HAL. Don't wait for it."
            )),
            Err(e) => ToolOutput::err("NOT_STARTED", format!("{e:#}"), "fix that, then try again"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn scores_are_read_from_the_last_line_that_has_one() {
        assert_eq!(
            parse_score("epoch 1\nscore: 0.5\nScore = 0.75\ndone"),
            Some(0.75)
        );
        assert_eq!(parse_score("loading\n12.5\n\n"), Some(12.5));
        assert_eq!(parse_score("score: nan"), None);
        assert_eq!(parse_score("accuracy 3"), None);
        assert_eq!(
            summary("I did it.\n**Change:** use a set, faster"),
            "use a set, faster"
        );
    }

    /// What `/research <goal>` does, with a real model: the setup chat, the
    /// approval, the run. Needs HAL_TEST_BIN, HAL_BACKEND, HAL_MODEL and
    /// XDG_* pointing at a scratch profile; the repo is HAL_TEST_REPO.
    #[tokio::test]
    #[ignore = "needs a model"]
    async fn live_setup_chat() {
        let args = RunArgs {
            backend: std::env::var("HAL_BACKEND").ok(),
            model: std::env::var("HAL_MODEL").ok(),
            cwd: std::env::var_os("HAL_TEST_REPO").map(PathBuf::from),
            ..Default::default()
        };
        let goal = std::env::var("HAL_TEST_GOAL").unwrap();
        let mut a = crate::build_agent(&args, false, true).await.unwrap();
        assert!(a.tools.get(TOOL).is_some());
        let p = hal_tui::live::to_send(format!("/research {goal}"));
        let o = crate::headless::drive(&mut a, &p, true, true, true).await;
        println!("\nFINAL: {}", o.final_text);
        println!(
            "RUNS: {:?}",
            runs().iter().map(|r| &r.state.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn scoring_files_are_locked_unless_listed_themselves() {
        let d = repo();
        let mut s = spec();
        s.score = "bash score.sh --in=src/n.txt".into();
        s.files = vec![".".into()];
        assert_eq!(s.locked(d.path()), ["score.sh", "src/n.txt"]);
        s.files = vec!["src/n.txt".into()];
        assert_eq!(s.locked(d.path()), ["score.sh"]);
    }

    /// Plays one edit per round: (path, content, report).
    /// Keeps the prompts, and what another process sees meanwhile.
    struct Script(
        Mutex<Vec<(&'static str, &'static str)>>,
        Mutex<Vec<String>>,
        Mutex<Vec<(String, Option<String>)>>,
    );

    #[async_trait]
    impl Proposer for Script {
        async fn propose(&self, run: &Run, prompt: &str, _b: f64) -> Result<Proposal> {
            self.1.lock().unwrap().push(prompt.into());
            let seen = Run::load(&run.dir)?;
            assert_eq!(seen.status(), "running");
            self.2.lock().unwrap().push((seen.doing(), seen.outlook()));
            let (path, text) = self.0.lock().unwrap().remove(0);
            if path == "fail" {
                return Err(anyhow::anyhow!("model down"));
            }
            if !path.is_empty() {
                std::fs::write(run.work().join(path), text)?;
            }
            Ok(Proposal {
                report: format!("Change: {path} to {text}"),
                cost_usd: 0.1,
                error: None,
                tool_calls: 0,
            })
        }
    }

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        git(p, &["init", "-q"]).unwrap();
        std::fs::create_dir(p.join("src")).unwrap();
        std::fs::create_dir(p.join("held")).unwrap();
        std::fs::write(p.join("src/n.txt"), "1").unwrap();
        std::fs::write(p.join("held/bonus.txt"), "100").unwrap();
        std::fs::write(p.join(".gitignore"), "held\n").unwrap();
        // Leftovers from another attempt, or readable held-out data, would
        // change the score.
        std::fs::write(
            p.join("score.sh"),
            "test -e src/left && exit 9; touch src/left; cat held/bonus.txt 2>/dev/null; echo score: $(cat src/n.txt)\n",
        )
        .unwrap();
        // A hook that would break every commit, if hooks ran.
        std::fs::write(p.join(".git/hooks/pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            p.join(".git/hooks/pre-commit"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        git(p, &["add", "-A"]).unwrap();
        git(p, &["commit", "-qm", "init"]).unwrap();
        d
    }

    fn spec() -> Spec {
        Spec {
            goal: "Raise the number!".into(),
            score: "bash score.sh".into(),
            files: vec!["src/n.txt".into(), "extra".into()],
            rounds: 7,
            max_usd: 10.0,
            repeats: 2,
            patience: 10,
            timeout_min: 1,
            tool_calls: 1,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn keeps_gains_drops_the_rest_and_leaves_a_branch() {
        if !hal_sandbox::available() {
            return;
        }
        let (d, runs) = (repo(), tempfile::tempdir().unwrap());
        let mut s = spec();
        s.confirm = Some("echo score: $(( $(cat src/n.txt) * 2 ))".into());
        s.hidden = vec!["held".into()];
        let mut r = Run::create(runs.path(), d.path(), s).unwrap();
        let who = Script(
            Mutex::new(vec![
                ("src/n.txt", "3"),
                ("src/n.txt", "2"),
                ("score.sh", "echo score: 99"),
                ("src/n.txt", "oops"),
                ("", ""),
                ("fail", ""),
                ("src/n.txt", "5"),
            ]),
            Default::default(),
            Default::default(),
        );
        r.go(&who).await.unwrap();
        use Outcome::*;
        let got: Vec<_> = r.attempts.iter().map(|a| a.outcome).collect();
        assert_eq!(
            got,
            [Kept, Discarded, Refused, Crashed, NoChange, Error, Kept],
            "{} {:?}",
            r.state.reason,
            r.attempts
        );
        assert_eq!(r.state.status, Status::Finished, "{}", r.state.reason);
        assert_eq!(
            (r.state.base_score, r.state.best_score),
            (Some(1.0), Some(5.0))
        );
        assert_eq!(r.state.confirmed, Some((2.0, 10.0, true)));
        assert!((r.state.spent_usd - 0.6).abs() < 1e-9);
        // Progress is readable from outside; the first round has no basis
        // for an estimate, later ones do.
        let seen = who.2.lock().unwrap();
        assert_eq!(seen[0], ("round 1: trying an idea".into(), None));
        assert_eq!(
            seen[1].0,
            "round 2: trying an idea, under a minute left".to_string()
        );
        assert_eq!(
            seen[1].1.as_deref(),
            Some(
                "whole run: under a minute more if all 7 rounds run, plus the held-out check; it may end sooner"
            )
        );
        assert!(r.outlook().is_none() && r.doing().is_empty());
        // The next round hears what failed, and starts from the best so far.
        assert!(who.1.lock().unwrap()[2].contains("discarded, score 2.000000"));
        // The user's checkout is untouched; the winner is on the branch.
        assert_eq!(
            std::fs::read_to_string(d.path().join("src/n.txt")).unwrap(),
            "1"
        );
        let b = &r.state.branch;
        assert_eq!(
            git(d.path(), &["show", &format!("{b}:src/n.txt")]).unwrap(),
            "5"
        );
        assert_eq!(
            git(d.path(), &["worktree", "list"])
                .unwrap()
                .lines()
                .count(),
            1
        );
        let again = Run::load(&r.dir).unwrap();
        assert_eq!((again.attempts.len(), again.status()), (7, "finished"));
    }

    #[tokio::test]
    async fn noise_hides_small_gains_and_a_stop_ends_it() {
        if !hal_sandbox::available() {
            return;
        }
        let (d, runs) = (repo(), tempfile::tempdir().unwrap());
        let mut s = spec();
        s.patience = 1;
        let mut r = Run::create(runs.path(), d.path(), s.clone()).unwrap();
        r.state.base_score = Some(1.0);
        r.state.best_score = Some(1.0);
        r.state.noise = 1.5;
        let who = Script(
            Mutex::new(vec![("src/n.txt", "2")]),
            Default::default(),
            Default::default(),
        );
        r.go(&who).await.unwrap();
        assert_eq!(r.attempts[0].outcome, Outcome::Discarded);
        assert!(r.state.reason.contains("no gain"), "{}", r.state.reason);
        // Nothing won: no branch is left behind.
        assert_eq!(
            git(d.path(), &["branch", "--list", "research/*"]).unwrap(),
            ""
        );

        let mut r = Run::create(runs.path(), d.path(), s).unwrap();
        r.request_stop().unwrap();
        r.go(&who).await.unwrap();
        assert_eq!(r.state.status, Status::Stopped);
    }

    #[test]
    fn bad_setups_are_refused_before_anything_runs() {
        let (d, runs) = (repo(), tempfile::tempdir().unwrap());
        let no = |f: &dyn Fn(&mut Spec), want: &str| {
            let mut s = spec();
            f(&mut s);
            let e = format!("{:#}", Run::create(runs.path(), d.path(), s).err().unwrap());
            assert!(e.contains(want), "{e}");
        };
        no(&|s| s.hidden = vec!["src".into()], "tracked in git");
        no(&|s| s.data = vec!["../x".into()], "plain path");
        no(&|s| s.tools = vec!["bash".into()], "only connection tools");
        no(&|s| s.score = " ".into(), "scoring command");
        no(
            &|s| s.confirm = Some("bash score.sh".into()),
            "prove nothing",
        );
        no(&|s| s.files = vec!["/etc".into()], "outside the workspace");
        std::fs::write(d.path().join("new.sh"), "").unwrap();
        no(&|s| s.score = "bash new.sh".into(), "isn't committed");
        std::fs::write(d.path().join("src/n.txt"), "7").unwrap();
        no(&|_| {}, "commit or stash");
        assert_eq!(std::fs::read_dir(runs.path()).unwrap().count(), 0);
    }
}
