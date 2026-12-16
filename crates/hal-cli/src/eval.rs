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

#[derive(Debug, Deserialize)]
struct TaskFile {
    prompt: String,
    check: String,
    #[serde(default = "default_timeout")]
    timeout_s: u64,
    #[serde(default)]
    budget_usd: Option<f64>,
    #[serde(default)]
    tags: Vec<String>,
}

fn default_timeout() -> u64 {
    600
}

#[derive(Debug, serde::Serialize)]
struct TrialResult {
    task: String,
    trial: u32,
    pass: bool,
    end: String,
    secs: f64,
    cost_usd: f64,
    tool_calls: u32,
    tool_errors: u32,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    check_output: String,
    /// HAL's record of the run, for comparing with the outcome.
    facts: hal_core::TurnFacts,
}

pub async fn run(dir: &Path, filter: Option<&str>, trials: u32, args: &RunArgs) -> Result<i32> {
    let mut tasks: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("task.toml").exists())
        .filter(|p| filter.is_none_or(|f| p.file_name().unwrap().to_string_lossy().contains(f)))
        .collect();
    tasks.sort();
    if tasks.is_empty() {
        anyhow::bail!("no tasks found in {}", dir.display());
    }
    eprintln!("running {} task(s) × {trials} trial(s)", tasks.len());
    let mut results = Vec::new();
    for task in &tasks {
        let name = task.file_name().unwrap().to_string_lossy().to_string();
        let spec: TaskFile = toml::from_str(&std::fs::read_to_string(task.join("task.toml"))?)
            .with_context(|| format!("{name}/task.toml"))?;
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

async fn run_trial(
    name: &str,
    task: &Path,
    spec: &TaskFile,
    trial: u32,
    args: &RunArgs,
) -> Result<TrialResult> {
    let tmp = tempfile::Builder::new()
        .prefix(&format!("hal-eval-{name}-"))
        .tempdir()?;
    let ws = tmp.path().to_path_buf();
    let repo = task.join("repo");
    if repo.exists() {
        copy_dir(&repo, &ws)?;
    }
    let _ = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&ws)
        .status();
    let _ = std::process::Command::new("git")
        .args(["add", "-A"])
        .current_dir(&ws)
        .status();
    let _ = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=hal-eval",
            "-c",
            "user.email=eval@hal.local",
            "commit",
            "-qm",
            "init",
        ])
        .current_dir(&ws)
        .status();

    let mut a = args.clone();
    a.cwd = Some(ws.clone());
    a.mode = Some(a.mode.unwrap_or_else(|| "auto".into()));
    a.budget = a.budget.or(spec.budget_usd);
    a.resume = None;
    // An eval task is checked by its own grader, not by repo checks.
    a.unverified = true;
    let mut agent = crate::build_agent(&a, true, true).await?;
    let started = Instant::now();
    let fut = crate::headless::drive(&mut agent, &spec.prompt, false, true, false);
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(spec.timeout_s), fut)
        .await
        .ok();
    let secs = started.elapsed().as_secs_f64();
    let check = std::process::Command::new("bash")
        .args(["-c", &spec.check])
        .current_dir(&ws)
        .env("HAL_TASK_DIR", task.canonicalize()?)
        .output()?;
    let check_output = format!(
        "{}{}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let u = agent.total_usage;
    let _ = &spec.tags;
    Ok(TrialResult {
        task: name.into(),
        trial,
        pass: check.status.success(),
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

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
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

fn walk(p: &Path) -> Result<Vec<PathBuf>> {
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
