//! `hal verify`: set up and run a repo's verification pyramid by hand, the
//! same checks HAL runs before a turn that changed files may end.

use anyhow::{Result, bail};
use clap::Subcommand;
use hal_tools::verify::{self, Layer, Pipeline, Rule};
use hal_tools::{Tool, ToolCtx};
use std::path::Path;

#[derive(Subcommand, Debug)]
pub enum VerifyCmd {
    /// Write .hal/verify.toml (from the checks this repo has), plus starter
    /// features.toml and rules.toml. Never overwrites.
    Init,
    /// The repo's checks, in the order HAL runs them.
    Show,
    /// Run the checks on your uncommitted changes, cheapest first; stops at
    /// the first failing layer. Exit 0 pass, 1 fail, 77 nothing to check.
    Run {
        /// Run every layer and feature proof, not just what the changes touch.
        #[arg(long)]
        all: bool,
    },
    /// Correct once, lint forever: add a rule every change is checked against.
    Rule {
        /// short-kebab-id
        id: String,
        /// Regex (Rust syntax) that lines a change adds must not match.
        #[arg(long)]
        pattern: String,
        /// What to do instead (shown when it fires).
        #[arg(long)]
        message: String,
        /// Globs it applies to (repeatable; default all files).
        #[arg(long = "path")]
        paths: Vec<String>,
        /// Globs it skips (repeatable).
        #[arg(long)]
        exclude: Vec<String>,
        /// A line the rule must catch (checked before saving).
        #[arg(long)]
        example: Option<String>,
    },
}

const FEATURES_STARTER: &str = r#"# The feature map: what exists, how people reach it, and what proves it
# works. When a change touches a feature's paths, HAL runs its proof
# before the turn may end.
#
# [[feature]]
# name = "login"
# how = "POST /login, the sign-in page"
# paths = ["src/auth/**"]
# proof = "pytest -q tests/test_login.py"
"#;

const RULES_STARTER: &str = r#"# Corrections, made permanent. HAL checks every line a change adds.
# `hal verify rule ID --pattern … --message …` appends one, and the agent
# can propose one (rule_add) when you correct it.
#
# [[rule]]
# id = "no-ad-hoc-timers"
# message = "use the scheduler, not setTimeout"
# pattern = 'setTimeout\('
# paths = ["src/**"]
#
# Directory structure is context: what a folder may not import.
# [[ban_import]]
# from = "src/ui/**"
# pattern = "db"
# message = "the UI goes through the API, never the database"
#
# Comments are liabilities: refuse new comment lines in code.
# [comments]
# added = "deny"
"#;

fn toml_list(v: &[String]) -> String {
    format!(
        "[{}]",
        v.iter()
            .map(|s| toml::Value::String(s.clone()).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn init(ws: &Path) -> Result<i32> {
    let dir = Pipeline::dir(ws);
    std::fs::create_dir_all(&dir)?;
    let vp = dir.join("verify.toml");
    if vp.exists() {
        println!("kept {} (already there)", vp.display());
    } else {
        let (st, tests) = verify::detect(ws);
        let s = format!(
            "# HAL runs these, cheapest first, before a turn that changed files may end.\n\
             # A failing layer goes back to the agent; after max_attempts the turn ends\n\
             # \"needs your review\". Commands run in the shell sandbox.\n\
             max_attempts = 3\n\n\
             [static]   # lints, types, compilers\ncommands = {}\n\n\
             [tests]\ncommands = {}\n\n\
             [runtime]  # drive the real thing: a smoke script, a CLI run, a screenshot check\ncommands = []\n",
            toml_list(&st),
            toml_list(&tests)
        );
        std::fs::write(&vp, s)?;
        println!("wrote {}", vp.display());
        if st.is_empty() && tests.is_empty() {
            println!("  found no lint or test setup: add the commands that prove a change works");
        } else {
            for c in st.iter().chain(&tests) {
                println!("  {c}");
            }
        }
    }
    for (name, body) in [
        ("features.toml", FEATURES_STARTER),
        ("rules.toml", RULES_STARTER),
    ] {
        let p = dir.join(name);
        if p.exists() {
            println!("kept {}", p.display());
        } else {
            std::fs::write(&p, body)?;
            println!("wrote {}", p.display());
        }
    }
    println!("commit .hal/ so everyone (and every agent) gets the same checks");
    Ok(0)
}

fn show(p: &Pipeline) {
    for e in &p.problems {
        println!("✗ {e}");
    }
    if p.is_empty() {
        println!("no checks: `hal verify init` sets them up");
        return;
    }
    println!(
        "cheapest first, up to {} attempt(s) per turn:",
        p.max_attempts
    );
    let mut n = 0;
    let mut head = |label: &str| {
        n += 1;
        println!("\n{n} {label}");
    };
    if p.has_rules() {
        head(&format!(
            "repo rules: {} rule(s){}",
            p.rules.rule.len() + p.rules.ban_import.len(),
            if p.rules.comments.added.as_deref() == Some("deny") {
                " + no new comments"
            } else {
                ""
            }
        ));
        for r in &p.rules.rule {
            println!("    {:<24} /{}/  {}", r.id, r.pattern, r.message);
        }
        for b in &p.rules.ban_import {
            println!(
                "    {:<24} {} ✗ /{}/  {}",
                "ban_import", b.from, b.pattern, b.message
            );
        }
    }
    for (label, cmds) in [("static analysis", &p.static_), ("tests", &p.tests)] {
        if !cmds.is_empty() {
            head(label);
            for c in cmds.iter() {
                println!("    {c}");
            }
        }
    }
    if !p.features.is_empty() {
        head("feature proofs (for features a change touches)");
        for f in &p.features {
            println!(
                "    {:<20} {}\n      reached by: {}\n      paths: {}",
                f.name,
                f.proof,
                if f.how.is_empty() { "?" } else { &f.how },
                f.paths.join(", ")
            );
        }
    }
    if !p.runtime.is_empty() {
        head("runtime checks");
        for c in &p.runtime {
            println!("    {c}");
        }
    }
    head("human review: if a layer still fails after the attempts, HAL says so and stops");
}

/// Files changed since HEAD, plus untracked ones.
fn changed_files(ws: &Path) -> Vec<String> {
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(ws)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default()
    };
    let mut out: Vec<String> = run(&["diff", "--name-only", "HEAD"])
        .lines()
        .chain(run(&["ls-files", "--others", "--exclude-standard"]).lines())
        .map(str::to_string)
        .filter(|l| !l.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

async fn run(ws: &Path, p: &Pipeline, all: bool) -> Result<i32> {
    for e in &p.problems {
        println!("✗ {e}");
    }
    if p.is_empty() {
        println!("no checks to run: `hal verify init` sets them up");
        return Ok(77);
    }
    let changed = changed_files(ws);
    if changed.is_empty() && !all {
        println!("no uncommitted changes (use --all to run every check anyway)");
        return Ok(77);
    }
    if p.has_rules() {
        let added = verify::added_lines(ws, &changed);
        let v = p.check_rules(&added);
        if v.is_empty() {
            println!("✓ repo rules · {} added line(s)", added.len());
        } else {
            println!("✗ repo rules · {} violation(s)", v.len());
            for v in &v {
                println!(
                    "  {}:{}  [{}] {}\n      {}",
                    v.path, v.line, v.rule, v.message, v.text
                );
            }
            return Ok(1);
        }
    }
    let mut steps = p.plan(&changed);
    if all {
        for f in &p.features {
            if !steps.iter().any(|s| s.command == f.proof) {
                steps.push(verify::Step {
                    layer: Layer::Features,
                    name: f.name.clone(),
                    command: f.proof.clone(),
                });
            }
        }
        steps.sort_by_key(|s| s.layer);
    }
    if steps.is_empty() {
        return Ok(0);
    }
    let sandbox = hal_sandbox::SandboxConfig::new(ws);
    if !sandbox.active() {
        bail!("the checks run only in the shell sandbox (bubblewrap), which isn't available here");
    }
    let ctx = ToolCtx::new(ws, ws.join(".hal").join("artifacts"), sandbox);
    let bash = hal_tools::bash::Bash::new();
    for s in steps {
        let label = match s.layer {
            Layer::Features => format!("feature {}", s.name),
            l => l.label().to_string(),
        };
        let started = std::time::Instant::now();
        let out = bash
            .run(
                serde_json::json!({"command": s.command, "why": "hal verify"}),
                &ctx,
            )
            .await;
        let secs = started.elapsed().as_secs_f32();
        if out.is_error {
            println!("✗ {label} · {} · {secs:.1}s", s.command);
            let tail: Vec<&str> = out.text.lines().rev().take(30).collect();
            for l in tail.into_iter().rev() {
                println!("    {l}");
            }
            return Ok(1);
        }
        println!("✓ {label} · {} · {secs:.1}s", s.command);
    }
    Ok(0)
}

pub async fn verify_cmd(cmd: Option<VerifyCmd>) -> Result<i32> {
    let ws = crate::workspace(&None)?;
    let test_cmd = crate::config::load(&ws)?.test_cmd;
    let p = Pipeline::load(&ws, test_cmd.as_deref());
    match cmd.unwrap_or(VerifyCmd::Run { all: false }) {
        VerifyCmd::Init => init(&ws),
        VerifyCmd::Show => {
            show(&p);
            Ok(0)
        }
        VerifyCmd::Run { all } => run(&ws, &p, all).await,
        VerifyCmd::Rule {
            id,
            pattern,
            message,
            paths,
            exclude,
            example,
        } => {
            if let Some(e) = &example
                && !regex::Regex::new(&pattern)?.is_match(e)
            {
                bail!("the pattern doesn't match your example, so it wouldn't catch it");
            }
            let path = verify::append_rule(
                &ws,
                &Rule {
                    id: id.clone(),
                    message,
                    pattern,
                    paths,
                    exclude,
                },
            )
            .map_err(anyhow::Error::msg)?;
            println!("added rule {id} to {}", path.display());
            Ok(0)
        }
    }
}
