//! `hal jobs`, `hal attach` and `hal runner` (findings/00 §12 week 6).
//!
//! A runner claims queued runs from the gateway, clones the job's repo into
//! a fresh directory, and runs HAL headless there: always sandboxed, nobody
//! to ask (questions become denials), and every model call made with a
//! token the gateway minted for the job's owner, so budgets and the ledger
//! apply. Events stream back for `hal attach`; the result goes to the
//! owner's notifications.

use crate::gateway::load_credentials;
use anyhow::{Context, Result, bail};
use clap::Subcommand;
use hal_core::{AgentEvent, EndReason};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Subcommand, Debug)]
pub enum JobsCmd {
    /// Define a job (run on demand, or on a UTC cron schedule).
    Add {
        name: String,
        #[arg(long)]
        prompt: String,
        /// Git URL the runner clones (https://, ssh://, git@ or file://).
        #[arg(long)]
        repo: String,
        #[arg(long, default_value = "HEAD")]
        r#ref: String,
        /// 5-field cron in UTC, e.g. "0 2 * * *" for 02:00 nightly.
        #[arg(long)]
        cron: Option<String>,
        /// USD cap for one run.
        #[arg(long, default_value_t = 2.0)]
        budget: f64,
        #[arg(long)]
        model: Option<String>,
    },
    /// Your team's jobs and their latest runs.
    List,
    /// Queue a run now.
    Run { name: String },
    /// Stop scheduling a job.
    Disable { name: String },
    /// Results of runs that finished since you last looked.
    Inbox,
}

struct Gw {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Gw {
    fn from_login() -> Result<Self> {
        let creds = load_credentials();
        let base = std::env::var("HAL_GATEWAY_URL")
            .ok()
            .or_else(|| creds.as_ref().map(|c| c.gateway_url.clone()))
            .context("not logged in to a gateway: run `hal login <url>`")?;
        let token = std::env::var("HAL_TOKEN")
            .ok()
            .or_else(|| creds.map(|c| c.token))
            .context("not logged in to a gateway: run `hal login <url>`")?;
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()?,
            base: base.trim_end_matches('/').to_string(),
            token,
        })
    }

    async fn call(
        &self,
        m: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Value)> {
        let mut r = self
            .http
            .request(m, format!("{}{path}", self.base))
            .header("x-api-key", &self.token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let resp = r
            .send()
            .await
            .with_context(|| format!("reaching {}", self.base))?;
        let s = resp.status().as_u16();
        Ok((s, resp.json().await.unwrap_or(Value::Null)))
    }

    async fn ok(&self, m: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        let (s, v) = self.call(m, path, body).await?;
        if !(200..300).contains(&s) {
            bail!(
                "{}",
                v["error"]["message"]
                    .as_str()
                    .unwrap_or("the gateway refused the request")
            );
        }
        Ok(v)
    }
}

/// Your team's jobs with their latest run (the TUI's /chiya panel).
pub async fn list() -> Result<Vec<Value>> {
    let gw = Gw::from_login()?;
    let v = gw.ok(reqwest::Method::GET, "/v1/hal/jobs", None).await?;
    Ok(v.as_array().cloned().unwrap_or_default())
}

/// Queue a run of a job now (the TUI's /chiya panel); the run's id.
pub async fn run_now(name: &str) -> Result<String> {
    let gw = Gw::from_login()?;
    let v = gw
        .ok(
            reqwest::Method::POST,
            &format!("/v1/hal/jobs/{name}/run"),
            None,
        )
        .await?;
    Ok(v["run_id"].as_str().unwrap_or("").to_string())
}

/// Stop a job's schedule.
pub async fn disable(name: &str) -> Result<()> {
    let gw = Gw::from_login()?;
    gw.ok(
        reqwest::Method::POST,
        &format!("/v1/hal/jobs/{name}/disable"),
        None,
    )
    .await?;
    Ok(())
}

pub async fn jobs(cmd: JobsCmd) -> Result<i32> {
    use reqwest::Method as M;
    let gw = Gw::from_login()?;
    match cmd {
        JobsCmd::Add {
            name,
            prompt,
            repo,
            r#ref,
            cron,
            budget,
            model,
        } => {
            let v = gw
                .ok(
                    M::POST,
                    "/v1/hal/jobs",
                    Some(json!({"name": name, "prompt": prompt, "repo": repo,
                    "ref": r#ref, "cron": cron, "budget_usd": budget, "model": model})),
                )
                .await?;
            println!("job {name} · {}", v["id"].as_str().unwrap_or(""));
            if let Some(c) = cron {
                println!("runs on \"{c}\" (UTC); `hal jobs run {name}` runs it now");
            }
        }
        JobsCmd::List => {
            let v = gw.ok(M::GET, "/v1/hal/jobs", None).await?;
            let rows = v.as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                println!("no jobs in your team yet: hal jobs add <name> --prompt … --repo …");
            }
            for j in rows {
                let last = &j["last_run"];
                println!(
                    "{:<20} {:<12} {:>6}  {}{}",
                    j["name"].as_str().unwrap_or(""),
                    j["cron"].as_str().unwrap_or("on demand"),
                    format!("${:.2}", j["budget_usd"].as_f64().unwrap_or(0.0)),
                    if last.is_null() {
                        "never run".to_string()
                    } else {
                        format!(
                            "last: {} ({})",
                            last["status"].as_str().unwrap_or(""),
                            last["id"].as_str().unwrap_or("")
                        )
                    },
                    if j["enabled"] == false {
                        "  [disabled]"
                    } else {
                        ""
                    }
                );
            }
        }
        JobsCmd::Run { name } => {
            let v = gw
                .ok(M::POST, &format!("/v1/hal/jobs/{name}/run"), None)
                .await?;
            let run = v["run_id"].as_str().unwrap_or("");
            println!("queued run {run}\nfollow it with: hal attach {run}");
        }
        JobsCmd::Disable { name } => {
            gw.ok(M::POST, &format!("/v1/hal/jobs/{name}/disable"), None)
                .await?;
            println!("{name} won't run on its schedule any more");
        }
        JobsCmd::Inbox => {
            let v = gw.ok(M::GET, "/v1/hal/notifications", None).await?;
            let rows = v.as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                println!("nothing new");
            }
            for n in rows {
                let b = &n["body"];
                println!(
                    "{} · job {} · {} · {}",
                    n["at"].as_str().unwrap_or("").get(..16).unwrap_or(""),
                    b["job"].as_str().unwrap_or(""),
                    b["status"].as_str().unwrap_or(""),
                    b["outcome"]["summary"]
                        .as_str()
                        .or(b["outcome"]["detail"].as_str())
                        .unwrap_or("")
                );
            }
        }
    }
    Ok(0)
}

/// Print one streamed event the way headless text mode does.
fn print_event(e: &Value) {
    match e["type"].as_str() {
        Some("delta") => {
            if let Some(t) = e["delta"]["text"].as_str() {
                print!("{t}");
            }
        }
        Some("tool_started") => eprintln!("\n● {}", e["summary"].as_str().unwrap_or("")),
        Some("tool_finished") => {
            let first = e["preview"]
                .as_str()
                .unwrap_or("")
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .chars()
                .take(100)
                .collect::<String>();
            eprintln!(
                "  ⎿ {} {}ms  {first}",
                if e["is_error"] == true { "✗" } else { "✓" },
                e["ms"]
            );
        }
        Some("notice") => eprintln!(
            "{}: {}",
            e["level"].as_str().unwrap_or("info"),
            e["text"].as_str().unwrap_or("")
        ),
        Some("end") => eprintln!(
            "\n[{}{}]",
            e["reason"].as_str().unwrap_or(""),
            e["detail"]
                .as_str()
                .map(|d| format!(": {d}"))
                .unwrap_or_default()
        ),
        _ => {}
    }
}

/// Follow a run: its events as they arrive, until it ends.
pub async fn attach(run: &str) -> Result<i32> {
    use std::io::Write;
    let gw = Gw::from_login()?;
    let mut after = 0i64;
    loop {
        let v = gw
            .ok(
                reqwest::Method::GET,
                &format!("/v1/hal/runs/{run}?after={after}"),
                None,
            )
            .await?;
        for e in v["events"].as_array().cloned().unwrap_or_default() {
            print_event(&e["event"]);
            after = e["seq"].as_i64().unwrap_or(after) + 1;
        }
        let _ = std::io::stdout().flush();
        let status = v["status"].as_str().unwrap_or("");
        if !matches!(status, "queued" | "running")
            && after >= v["event_count"].as_i64().unwrap_or(0)
        {
            eprintln!(
                "run {status}{}",
                v["outcome"]["cost_usd"]
                    .as_f64()
                    .map(|c| format!(" · ${c:.4}"))
                    .unwrap_or_default()
            );
            return Ok(if status == "done" { 0 } else { 2 });
        }
        if status == "queued" && after == 0 {
            eprint!("\rwaiting for a runner…");
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

// ---------------------------------------------------------------- runner

/// Claim and execute runs until stopped (or one pass with `once`).
pub async fn runner(once: bool, poll: u64, gvisor: Option<std::path::PathBuf>) -> Result<i32> {
    if !hal_sandbox::available() {
        bail!("runners only execute jobs sandboxed, and bubblewrap isn't available here");
    }
    let gw = Arc::new(Gw::from_login()?);
    eprintln!(
        "hal runner: polling {} every {poll}s · isolation: {}",
        gw.base,
        if gvisor.is_some() {
            "bubblewrap + gVisor"
        } else {
            "bubblewrap"
        }
    );
    loop {
        let (s, claim) = gw
            .call(reqwest::Method::POST, "/v1/hal/runner/claim", None)
            .await?;
        match s {
            200 => {
                let run = claim["run_id"].as_str().unwrap_or("").to_string();
                eprintln!(
                    "run {run}: job {} (attempt {})",
                    claim["name"].as_str().unwrap_or(""),
                    claim["attempt"]
                );
                let (status, outcome) = match execute(&gw, &claim, gvisor.clone()).await {
                    Ok(r) => r,
                    Err(e) => (
                        "failed",
                        json!({"reason": "Error", "detail": format!("runner: {e:#}")}),
                    ),
                };
                eprintln!("run {run}: {status}");
                let _ = gw
                    .call(
                        reqwest::Method::POST,
                        &format!("/v1/hal/runner/runs/{run}/finish"),
                        Some(json!({"status": status, "outcome": outcome})),
                    )
                    .await;
                if once {
                    return Ok(0);
                }
            }
            204 => {
                if once {
                    eprintln!("nothing queued");
                    return Ok(0);
                }
                tokio::time::sleep(Duration::from_secs(poll)).await;
            }
            _ => bail!(
                "claim refused: {}",
                claim["error"]["message"].as_str().unwrap_or("?")
            ),
        }
    }
}

async fn execute(
    gw: &Arc<Gw>,
    c: &Value,
    gvisor: Option<std::path::PathBuf>,
) -> Result<(&'static str, Value)> {
    let run = c["run_id"].as_str().context("run_id")?.to_string();
    let dir = tempfile::Builder::new().prefix("hal-run-").tempdir()?;
    let ws = dir.path().join("work");
    // The clone happens on the runner host, outside the sandbox: the agent
    // itself never gets network access.
    let repo = c["repo"].as_str().unwrap_or("");
    let rf = c["ref"].as_str().unwrap_or("HEAD");
    let out = std::process::Command::new("git")
        .args(["clone", "--quiet", "--", repo])
        .arg(&ws)
        .output()?;
    if !out.status.success() {
        bail!(
            "git clone failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    if rf != "HEAD" {
        let out = std::process::Command::new("git")
            .args(["checkout", "--quiet", rf, "--"])
            .current_dir(&ws)
            .output()?;
        if !out.status.success() {
            bail!(
                "git checkout {rf} failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
    }
    let provider: Arc<dyn hal_providers::Provider> =
        Arc::new(hal_providers::anthropic::Anthropic::new(
            gw.base.clone(),
            hal_providers::anthropic::Auth::Bearer(
                c["token"].as_str().context("token")?.to_string(),
            ),
        ));
    let model = c["model"].as_str().unwrap_or("claude-opus-5-5").to_string();
    let args = crate::RunArgs {
        cwd: Some(ws.clone()),
        budget: c["budget_usd"].as_f64(),
        mode: Some("auto".into()),
        json: true,
        gvisor,
        ..Default::default()
    };
    // The job's team playbook and the owner's role grants, fetched as the
    // job's owner.
    let team = crate::gateway::team_state_with(&gw.base, c["token"].as_str().unwrap_or("")).await;
    let mut agent =
        crate::build_agent_with(&args, true, true, Some((provider, model)), team).await?;
    if !agent.ctx.sandbox.active() {
        bail!("refusing to run a job unsandboxed");
    }

    // Events → gateway, batched; also the heartbeat.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<AgentEvent>();
    let fwd_gw = gw.clone();
    let fwd_run = run.clone();
    let forward = tokio::spawn(async move {
        let mut buf: Vec<Value> = vec![];
        let mut sent = 0i64;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut end: Option<(EndReason, Option<String>, Value)> = None;
        let mut text = String::new();
        let mut cost = 0.0f64;
        let flush = |buf: &mut Vec<Value>, sent: &mut i64| {
            let gw = fwd_gw.clone();
            let run = fwd_run.clone();
            let batch: Vec<Value> = std::mem::take(buf);
            let from = *sent;
            async move {
                let (s, v) = gw
                    .call(
                        reqwest::Method::POST,
                        &format!("/v1/hal/runner/runs/{run}/events"),
                        Some(json!({"from": from, "events": batch})),
                    )
                    .await
                    .unwrap_or((0, Value::Null));
                (s, v["stored"].as_i64())
            }
        };
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Some(ev) => {
                        match &ev {
                            AgentEvent::ApprovalNeeded { .. } | AgentEvent::EscalationNeeded { .. } => {}
                            AgentEvent::AssistantDone { text: t } => text = t.clone(),
                            AgentEvent::Usage { session_cost_usd, .. }
                            | AgentEvent::HelperUsage { session_cost_usd, .. } => cost = *session_cost_usd,
                            AgentEvent::TurnEnded { reason, detail, facts } => {
                                end = Some((*reason, detail.clone(), serde_json::to_value(facts).unwrap_or(Value::Null)));
                            }
                            _ => {}
                        }
                        // Answer prompts nobody will see: unattended runs never wait.
                        match ev {
                            AgentEvent::ApprovalNeeded { reply, summary, reason, id, .. } => {
                                buf.push(json!({"type": "approval", "id": id, "summary": summary, "reason": reason, "answer": "denied (unattended)"}));
                                let _ = reply.send(hal_core::ApprovalAnswer::Deny { note: Some("unattended job".into()) });
                            }
                            AgentEvent::EscalationNeeded { reply, .. } => {
                                let _ = reply.send(hal_core::routing::EscalationAnswer::Keep);
                            }
                            other => {
                                if let Some(v) = crate::headless::event_json(&other) {
                                    buf.push(v);
                                }
                            }
                        }
                        if buf.len() >= 200
                            && let (_, Some(n)) = flush(&mut buf, &mut sent).await
                        {
                            sent = n;
                        }
                    }
                    None => break,
                },
                _ = tick.tick() => {
                    // Flushes double as the heartbeat (an empty batch too).
                    if let (_, Some(n)) = flush(&mut buf, &mut sent).await { sent = n; }
                }
            }
        }
        if let (_, Some(n)) = flush(&mut buf, &mut sent).await {
            sent = n;
        }
        let _ = sent;
        (end, text, cost)
    });
    let prompt = c["prompt"].as_str().unwrap_or("").to_string();
    let cancel = CancellationToken::new();
    agent.run_turn(&prompt, &tx, &cancel).await;
    drop(tx);
    let (end, text, cost) = forward.await.unwrap_or((None, String::new(), 0.0));
    let (reason, detail, facts) =
        end.unwrap_or((EndReason::Error, Some("no end event".into()), Value::Null));
    let status = match reason {
        EndReason::Done => "done",
        EndReason::NeedsInput => "needs_input",
        _ => "failed",
    };
    let summary: String = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect();
    Ok((
        status,
        json!({"reason": format!("{reason:?}"), "detail": detail, "facts": facts, "cost_usd": cost,
               "summary": summary, "final_text": text.chars().take(4000).collect::<String>()}),
    ))
}
