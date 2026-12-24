//! `hal eval`: run the harness against tasks with deterministic checks.
//!
//! Each task is a directory with `task.toml` and an optional `repo/` that is
//! copied into a fresh temp workspace per trial (clean state every time).
//! The agent runs unattended (auto mode, sandbox on, no prompts), then the
//! task's `check` command runs in the workspace: exit 0 = pass.
//! Grading is on the outcome, not the path. Reports pass@1 and pass^k
//! (findings/01 rule 25, 07 §I).

use crate::RunArgs;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Deserialize, serde::Serialize)]
pub struct TaskFile {
    pub prompt: String,
    pub check: String,
    #[serde(default = "default_timeout")]
    pub timeout_s: u64,
    #[serde(default)]
    pub budget_usd: Option<f64>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// `hal improve`: held back for the final check (true) or for practice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<bool>,
    /// The repo the case was taken from, hidden while it is practised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PathBuf>,
}

fn default_timeout() -> u64 {
    600
}

#[derive(Debug, serde::Serialize)]
pub struct TrialResult {
    pub task: String,
    trial: u32,
    pub pass: bool,
    pub end: String,
    secs: f64,
    pub cost_usd: f64,
    pub tool_calls: u32,
    pub tool_errors: u32,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    pub check_output: String,
    #[serde(skip)]
    pub final_text: String,
    /// HAL's record of the run, for comparing with the outcome.
    facts: hal_core::TurnFacts,
}

/// The task folders in `dir`, in order.
pub fn tasks(dir: &Path, filter: Option<&str>) -> Result<Vec<PathBuf>> {
    let mut tasks: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("task.toml").exists())
        .filter(|p| filter.is_none_or(|f| p.file_name().unwrap().to_string_lossy().contains(f)))
        .collect();
    tasks.sort();
    Ok(tasks)
}

pub fn spec(task: &Path) -> Result<TaskFile> {
    toml::from_str(&std::fs::read_to_string(task.join("task.toml"))?)
        .with_context(|| format!("{}/task.toml", task.display()))
}

pub async fn run(dir: &Path, filter: Option<&str>, trials: u32, args: &RunArgs) -> Result<i32> {
    let tasks = tasks(dir, filter)?;
    if tasks.is_empty() {
        anyhow::bail!("no tasks found in {}", dir.display());
    }
    eprintln!("running {} task(s) × {trials} trial(s)", tasks.len());
    let mut results = Vec::new();
    for task in &tasks {
        let name = task.file_name().unwrap().to_string_lossy().to_string();
        let spec = spec(task)?;
        for trial in 1..=trials {
            let r = run_trial(&name, task, &spec, trial, args).await?;
            eprintln!(
                "{} {name} #{trial}  {:>5.1}s  ${:.4}  {} calls  {}",
                if r.pass { "PASS" } else { "FAIL" },
                r.secs,
                r.cost_usd,
                r.tool_calls,
                if r.pass {
                    String::new()
                } else {
                    format!(
                        "({}) {}",
                        r.end,
                        r.check_output.lines().last().unwrap_or("")
                    )
                }
            );
            results.push(r);
        }
    }

    // Summary: pass@1 over all trials, pass^k = all k trials of a task passed.
    let n = results.len() as f64;
    let pass1 = results.iter().filter(|r| r.pass).count() as f64 / n;
    let task_names: Vec<String> = tasks
        .iter()
        .map(|t| t.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    let all_k = task_names
        .iter()
        .filter(|t| results.iter().filter(|r| &r.task == *t).all(|r| r.pass))
        .count();
    let cost: f64 = results.iter().map(|r| r.cost_usd).sum();
    // Ended without a passing check after its last change: the share of runs
    // where any "it works" in the final answer was unsupported.
    let unverified = results.iter().filter(|r| r.facts.unverified).count();
    let unchecked_fail = results
        .iter()
        .filter(|r| !r.pass && r.facts.last_check.as_ref().is_none_or(|c| !c.ok))
        .count();
    let read: u64 = results.iter().map(|r| r.cache_read_tokens).sum();
    let prompt: u64 = results
        .iter()
        .map(|r| r.input_tokens + r.cache_read_tokens)
        .sum();
    println!(
        "\npass@1 {:.0}%  pass^{trials} {}/{} tasks  cost ${cost:.4}  cache-read share {:.0}%",
        pass1 * 100.0,
        all_k,
        task_names.len(),
        if prompt > 0 {
            read as f64 / prompt as f64 * 100.0
        } else {
            0.0
        }
    );
    let out_dir = dir.parent().unwrap_or(Path::new(".")).join("results");
    std::fs::create_dir_all(&out_dir)?;
    let out = out_dir.join(format!(
        "{}.json",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    ));
    std::fs::write(&out, serde_json::to_string_pretty(&results)?)?;
    println!(
        "ended unverified {unverified}/{}  failed without a passing check {unchecked_fail}/{}",
        results.len(),
        results.len()
    );
    println!("results: {}", out.display());
    Ok(if all_k == task_names.len() { 0 } else { 1 })
}

/// A fresh workspace with these files, committed.
pub fn workspace(name: &str, repo: &Path) -> Result<tempfile::TempDir> {
    let tmp = tempfile::Builder::new()
        .prefix(&format!("hal-eval-{name}-"))
        .tempdir()?;
    if repo.exists() {
        copy_dir(repo, tmp.path())?;
    }
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &[
            "-c",
            "user.name=hal-eval",
            "-c",
            "user.email=eval@hal.local",
            "commit",
            "-qm",
            "init",
        ],
    ] {
        let _ = std::process::Command::new("git")
            .args(args)
            .current_dir(tmp.path())
            .stderr(std::process::Stdio::null())
            .status();
    }
    Ok(tmp)
}

/// Where the case was taken from: the finished work is there, so neither
/// the agent nor the check may see it.
fn origin(spec: &TaskFile, ws: &Path, task: &Path) -> Option<PathBuf> {
    spec.from
        .clone()
        .filter(|f| f.is_dir() && !ws.starts_with(f) && !task.starts_with(f))
}

/// Run a task's check in `ws`: whether it passed (None: out of time) and
/// what it printed. `nice` lets everything else on the machine go first.
pub async fn grade(
    ws: &Path,
    task: &Path,
    spec: &TaskFile,
    sandboxed: bool,
    nice: bool,
) -> Result<(Option<bool>, String)> {
    // The check runs code the agent wrote, so it stays in the sandbox too.
    let mut sb = hal_sandbox::SandboxConfig::new(ws);
    sb.enabled = sandboxed;
    sb.hidden.extend(origin(spec, ws, task));
    let mut argv = vec!["bash".to_string(), "-c".into(), spec.check.clone()];
    if nice {
        argv.splice(0..0, ["nice", "-n", "19"].map(String::from));
    }
    let prog = argv.remove(0);
    let (prog, argv) = if sb.active() {
        hal_sandbox::wrap(&sb, &prog, &argv)
    } else {
        (prog, argv)
    };
    let check = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        tokio::process::Command::new(prog)
            .args(argv)
            .current_dir(ws)
            .env("HAL_TASK_DIR", task)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await;
    Ok(match check {
        Ok(c) => {
            let c = c?;
            (
                Some(c.status.success()),
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&c.stdout),
                    String::from_utf8_lossy(&c.stderr)
                ),
            )
        }
        Err(_) => (None, "the check took over 2 minutes".into()),
    })
}

pub async fn run_trial(
    name: &str,
    task: &Path,
    spec: &TaskFile,
    trial: u32,
    args: &RunArgs,
) -> Result<TrialResult> {
    let tmp = workspace(name, &task.join("repo"))?;
    let ws = tmp.path().to_path_buf();

    let mut a = args.clone();
    a.cwd = Some(ws.clone());
    a.mode = Some(a.mode.unwrap_or_else(|| "auto".into()));
    a.budget = a.budget.or(spec.budget_usd);
    a.resume = None;
    // An eval task is checked by its own grader, not by repo checks.
    a.unverified = true;
    let mut agent = crate::build_agent(&a, true, true).await?;
    if a.playbook.is_some() {
        // A playbook is scored on its own model, never on Claude's help.
        agent.route = None;
    }
    // The grader is on this disk: the agent may not find it.
    let task = &task.canonicalize()?;
    let from = origin(spec, &ws, task);
    // HAL's own records of that work (sessions, snapshots) show it too.
    let records = dirs::data_dir()
        .map(|d| d.join("hal"))
        .filter(|_| from.is_some());
    for p in [Some(task.clone()), from, records].into_iter().flatten() {
        agent.ctx.sandbox.hidden.push(p.clone());
        agent.policy.secret_paths.push(p);
    }
    let started = Instant::now();
    let fut = crate::headless::drive(&mut agent, &spec.prompt, false, true, false);
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(spec.timeout_s), fut)
        .await
        .ok();
    let secs = started.elapsed().as_secs_f64();
    let (passed, check_output) = grade(&ws, task, spec, agent.ctx.sandbox.enabled, false).await?;
    // Out of time is a failure like any other.
    let passed = passed.unwrap_or(false);
    let u = agent.total_usage;
    Ok(TrialResult {
        task: name.into(),
        trial,
        pass: passed,
        end: outcome
            .as_ref()
            .map(|o| format!("{:?}", o.reason))
            .unwrap_or_else(|| "Timeout".into()),
        secs,
        cost_usd: agent.session_cost,
        tool_calls: outcome.as_ref().map_or(0, |o| o.tool_calls),
        tool_errors: outcome.as_ref().map_or(0, |o| o.tool_errors),
        input_tokens: u.input_tokens,
        output_tokens: u.output_tokens,
        cache_read_tokens: u.cache_read_input_tokens,
        final_text: outcome
            .as_ref()
            .map(|o| o.final_text.clone())
            .unwrap_or_default(),
        facts: outcome
            .as_ref()
            .map(|o| o.facts.clone())
            .unwrap_or_default(),
        check_output: check_output
            .chars()
            .rev()
            .take(2000)
            .collect::<String>()
            .chars()
            .rev()
            .collect(),
    })
}

pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    for e in walk(from)? {
        let rel = e.strip_prefix(from)?;
        let dst = to.join(rel);
        if e.is_dir() {
            std::fs::create_dir_all(&dst)?;
        } else {
            if let Some(p) = dst.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(&e, &dst)?;
        }
    }
    Ok(())
}

pub fn walk(p: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(p)? {
        let path = e?.path();
        out.push(path.clone());
        if path.is_dir() {
            out.extend(walk(&path)?);
        }
    }
    Ok(out)
}
