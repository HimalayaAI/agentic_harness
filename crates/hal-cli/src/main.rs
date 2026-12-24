//! `hal`: an open-source research agent for your terminal.

mod access;
mod capture;
mod config;
mod config_edit;
mod connections;
mod eco;
mod eco_tools;
mod eval;
mod evidence;
mod findings;
mod gateway;
mod headless;
mod helper_lane;
mod improve;
mod jobs;
mod mcp_cmd;
mod models;
mod panels;
mod profile;
mod progress;
mod research;
mod seek;
mod snapshot;
mod study;
mod update;
mod verify_cmd;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use hal_core::{Agent, AgentConfig, Record, SessionLog};
use hal_policy::{Mode, Policy};
use hal_providers::Provider;
use hal_providers::anthropic::{Anthropic, Auth, DEFAULT_BASE_URL};
use hal_providers::openai::OpenAiCompat;
use hal_sandbox::SandboxConfig;
use hal_tools::{Registry, ToolCtx};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "hal",
    version,
    about = "HAL: an open-source research agent for your terminal",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// Run one prompt without the TUI and print the result.
    #[arg(short = 'p', long = "print", value_name = "PROMPT")]
    print: Option<String>,
    #[command(flatten)]
    run: RunArgs,
}

#[derive(Args, Clone, Debug, Default)]
pub struct RunArgs {
    /// Model backend: `anthropic` (direct or via HAL gateway) or `local` (OpenAI-compatible server).
    #[arg(long, env = "HAL_BACKEND", global = true)]
    pub backend: Option<String>,
    #[arg(long, short = 'm', env = "HAL_MODEL", global = true)]
    pub model: Option<String>,
    /// Run on a model-server connection from `hal eco` (openai, anthropic or ollama kind).
    #[arg(long, env = "HAL_PROVIDER", global = true)]
    pub provider: Option<String>,
    /// Override the backend URL (Anthropic API / HAL gateway, or local server `/v1` URL).
    #[arg(long, global = true)]
    pub base_url: Option<String>,
    /// low | medium | high | xhigh | max (Claude only).
    #[arg(long, global = true)]
    pub effort: Option<String>,
    /// ask | accept-edits | plan | auto
    #[arg(long, global = true)]
    pub mode: Option<String>,
    /// Run shell commands without the bubblewrap sandbox.
    #[arg(long, global = true)]
    pub no_sandbox: bool,
    /// Allow network access inside the sandbox.
    #[arg(long, global = true)]
    pub allow_network: bool,
    /// Let sandboxed commands reach this domain through HAL's egress proxy,
    /// and web_read open its pages without asking (repeatable).
    #[arg(long = "allow-domain", global = true, value_name = "DOMAIN")]
    pub allow_domains: Vec<String>,
    /// Stop when this session has spent this many USD.
    #[arg(long, global = true)]
    pub budget: Option<f64>,
    /// Skip the boot animation.
    #[arg(long, global = true)]
    pub no_intro: bool,
    /// Test command HAL runs itself (sandboxed) before a turn that changed files may end.
    #[arg(long, global = true)]
    pub test_cmd: Option<String>,
    /// Headless: emit one JSON event per line.
    #[arg(long)]
    pub json: bool,
    /// Headless: approve anything that would ask (once each). Hard denies still apply.
    #[arg(long)]
    pub yes: bool,
    /// Let an unattended run change files even though the repo has no checks
    /// (.hal/verify.toml, features.toml, rules.toml or test_cmd). Without
    /// this, HAL refuses: don't automate a loop nothing verifies.
    #[arg(long)]
    pub unverified: bool,
    /// Workspace directory (default: current directory).
    #[arg(long, short = 'C', global = true)]
    pub cwd: Option<PathBuf>,
    /// Set by `hal runner --isolation gvisor`: sandboxed commands also run
    /// under gVisor (findings/00 §9 tier T1). Not a command-line flag.
    #[arg(skip)]
    pub gvisor: Option<PathBuf>,
    /// Run turns on HAL's own loop (default) or on Claude Code
    /// (`claude-code`: the `claude` CLI, isolated, routed through the
    /// gateway, with HAL deciding permissions).
    #[arg(long, global = true)]
    pub engine: Option<String>,
    /// Use the lessons in this file instead of the adopted ones (for testing a playbook).
    #[arg(long, global = true, value_name = "FILE")]
    pub playbook: Option<PathBuf>,
    /// Resume a session: a path to its .jsonl, or no value for the latest in this workspace.
    #[arg(long, num_args = 0..=1, default_missing_value = "latest")]
    pub resume: Option<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the eval suite: tasks in evals/tasks/*/task.toml.
    Eval {
        /// Directory of tasks.
        #[arg(default_value = "evals/tasks")]
        dir: PathBuf,
        /// Only tasks whose name contains this.
        #[arg(long)]
        filter: Option<String>,
        /// Trials per task (pass^k needs k ≥ 2).
        #[arg(long, default_value_t = 1)]
        trials: u32,
        #[command(flatten)]
        run: RunArgs,
    },
    /// List sessions for this workspace.
    Sessions {
        #[arg(long, short = 'C')]
        cwd: Option<PathBuf>,
    },
    /// Check backends, sandbox and configuration.
    Doctor {
        #[command(flatten)]
        run: RunArgs,
    },
    /// Every yeti pose, animating (the mascot sheet).
    Yeti,
    /// Play a mockup screen through the real UI with the mock backend:
    /// `hal demo 17`, `hal demo 03_working`, or `hal demo all`.
    Demo {
        #[arg(default_value = "all")]
        id: String,
    },
    /// Log in to a HAL gateway (hald): approve a code in its console, or use
    /// an invite or a token.
    ///
    ///   hal login https://hal.example.internal                          (shows a code to approve)
    ///   hal login https://hal.example.internal --invite ABCD-EFGH-JKLM   (from your admin)
    ///   hal login https://hal.example.internal hal_vt_…                 (a token you were given)
    /// Join your organization's HAL server (the individual plan needs no
    /// login). Without a URL: the org server you set up before.
    Login {
        gateway_url: Option<String>,
        /// A token issued to you (`hal_vt_…`).
        #[arg(conflicts_with = "invite")]
        token: Option<String>,
        /// A one-time invite code; this machine turns it into its own token.
        #[arg(long)]
        invite: Option<String>,
    },
    /// Forget the stored gateway credentials.
    Logout,
    /// Administer users, teams, tokens and budgets on the gateway.
    #[command(subcommand)]
    Admin(gateway::AdminCmd),
    /// Unattended jobs: define, schedule, run, and read results.
    #[command(subcommand)]
    Jobs(jobs::JobsCmd),
    /// Follow a job run's output as it happens.
    Attach { run: String },
    /// Print the gateway token (Claude Code's apiKeyHelper for the bridge).
    Token,
    /// Choose your plan (individual or organization), theme and accent.
    /// Interactive without flags; switch plans any time:
    ///   hal setup --mode individual
    ///   hal setup --mode organization --invite https://hal.acme.internal/join/CODE
    Setup(profile::SetupArgs),
    /// Skills: playbooks the agent loads on demand (built in, ~/.config/hal/skills,
    /// <workspace>/.hal/skills).
    Skills {
        #[command(subcommand)]
        cmd: Option<SkillsCmd>,
    },
    /// The repo's verification pyramid: what HAL checks, cheapest first, before
    /// a turn that changed files may end (init, show, run, rule).
    Verify {
        #[command(subcommand)]
        cmd: Option<verify_cmd::VerifyCmd>,
    },
    /// Connections to your ecosystem: model servers, agent harnesses, HTTP agents, data services.
    Eco {
        #[command(subcommand)]
        cmd: eco::EcoCmd,
    },
    /// Your findings (individual plan): list, search, verify, invalidate, lint, log.
    Findings {
        #[command(subcommand)]
        cmd: findings::FindingsCmd,
    },
    /// Update hal from the signed release (verified against your pinned key).
    Update {
        /// Only say whether a newer release exists.
        #[arg(long)]
        check: bool,
    },
    /// Improve something that has a score, over many unattended attempts.
    Research {
        #[command(subcommand)]
        cmd: research::ResearchCmd,
    },
    /// Answer an open question from sources, each claim with a checked quote.
    Study(study::StudyArgs),
    /// Make HAL better at your work: practise on test cases, keep what helps.
    Improve {
        #[command(subcommand)]
        cmd: improve::ImproveCmd,
    },
    /// MCP servers: list their tools, and pin (trust) their definitions.
    #[command(subcommand)]
    Mcp(mcp_cmd::McpCmd),
    /// Execute queued job runs on this machine (needs a runner token).
    Runner {
        /// Take at most one run, then exit.
        #[arg(long)]
        once: bool,
        /// `bwrap` (default), or `gvisor`: commands also run under gVisor's
        /// own kernel (needs `runsc`, rootless).
        #[arg(long, default_value = "bwrap", value_parser = ["bwrap", "gvisor"])]
        isolation: String,
        /// The runsc binary (default: on PATH, or ~/.local/bin/runsc).
        #[arg(long)]
        runsc: Option<PathBuf>,
        /// Seconds between polls when idle.
        #[arg(long, default_value_t = 10)]
        poll: u64,
    },
}

fn main() {
    // Inside the sandbox: `hal __egress-bridge <socket> <port> -- cmd..`.
    // Handled before clap and before any runtime starts.
    let raw: Vec<String> = std::env::args().collect();
    if raw.get(1).map(String::as_str) == Some("__egress-bridge") {
        std::process::exit(egress_bridge(&raw[2..]));
    }
    async_main();
}

fn egress_bridge(a: &[String]) -> i32 {
    let (Some(sock), Some(port), Some("--")) = (a.first(), a.get(1), a.get(2).map(String::as_str))
    else {
        eprintln!("usage: hal __egress-bridge <socket> <port> -- <program> [args..]");
        return 2;
    };
    let Some(program) = a.get(3) else {
        return 2;
    };
    let port = port.parse().unwrap_or(hal_sandbox::bridge::BRIDGE_PORT);
    hal_sandbox::bridge::run(std::path::Path::new(sock), port, program, &a[4..])
}

#[tokio::main]
async fn async_main() {
    let cli = Cli::parse();
    if std::env::var_os("HAL_LOG").is_some() {
        tracing_subscriber::fmt()
            .with_env_filter(std::env::var("HAL_LOG").unwrap())
            .with_writer(std::io::stderr)
            .init();
    }
    let code = match run(cli).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("hal: {e:#}");
            1
        }
    };
    std::process::exit(code);
}

async fn run(cli: Cli) -> Result<i32> {
    profile::apply_theme();
    match cli.cmd {
        Some(Cmd::Setup(a)) => profile::setup(a).await,
        Some(Cmd::Skills { cmd }) => skills_cmd(cmd).await.map(|()| 0),
        Some(Cmd::Verify { cmd }) => verify_cmd::verify_cmd(cmd).await,
        Some(Cmd::Findings { cmd }) => findings::cli(cmd).await,
        Some(Cmd::Eco { cmd }) => eco::cli(cmd).await,
        Some(Cmd::Eval {
            dir,
            filter,
            trials,
            run,
        }) => {
            access::resolve(None).await?.require("eval", "hal eval")?;
            eval::run(&dir, filter.as_deref(), trials, &run).await
        }
        Some(Cmd::Login {
            gateway_url,
            token,
            invite,
        }) => {
            let saved = profile::load().ok().flatten().and_then(|p| p.org_server);
            let Some(gateway_url) = gateway_url.or(saved) else {
                let individual = !profile::current().is_org();
                if individual {
                    println!(
                        "You're on the individual plan: HAL runs on this machine and needs no login."
                    );
                    println!("Just run `hal`.");
                    println!();
                }
                println!(
                    "To join an organization's HAL server, use the address your admin gave you:"
                );
                println!(
                    "  hal login https://hal.your-org.internal            approve a code in its console"
                );
                println!("  hal login https://hal.your-org.internal --invite CODE");
                println!(
                    "or an invite link:  hal setup --mode organization --invite https://hal.your-org.internal/join/CODE"
                );
                return Ok(if individual { 0 } else { 2 });
            };
            match (token, invite) {
                (_, Some(code)) => gateway::login_invite(&gateway_url, &code).await,
                (Some(t), None) => gateway::login(&gateway_url, &t).await,
                (None, None) => gateway::login_device(&gateway_url).await,
            }
        }
        Some(Cmd::Logout) => {
            if let Some(p) = gateway::credentials_path().filter(|p| p.exists()) {
                std::fs::remove_file(&p)?;
                println!("removed {}", p.display());
            } else {
                println!("not logged in");
            }
            Ok(0)
        }
        Some(Cmd::Admin(cmd)) => gateway::admin(cmd).await,
        Some(Cmd::Jobs(cmd)) => jobs::jobs(cmd).await,
        Some(Cmd::Attach { run }) => jobs::attach(&run).await,
        Some(Cmd::Research { cmd }) => research::cli(cmd, &cli.run).await,
        Some(Cmd::Study(a)) => study::cli(a, &cli.run).await,
        Some(Cmd::Improve { cmd }) => improve::cli(cmd, &cli.run).await,
        Some(Cmd::Mcp(cmd)) => mcp_cmd::run(cmd).await,
        Some(Cmd::Update { check }) => {
            let cfg = config::load(&workspace(&None)?)?;
            update::run(
                check,
                std::env::var("HAL_UPDATE_URL")
                    .ok()
                    .or(cfg.update.url.clone()),
                cfg.update.pubkey.clone(),
            )
            .await
        }
        Some(Cmd::Token) => {
            let t = std::env::var("HAL_TOKEN")
                .ok()
                .or_else(|| gateway::load_credentials().map(|c| c.token))
                .context("not logged in to a gateway")?;
            println!("{t}");
            Ok(0)
        }
        Some(Cmd::Runner {
            once,
            poll,
            isolation,
            runsc,
        }) => {
            let gvisor = if isolation == "gvisor" {
                let p = runsc
                    .or_else(|| which("runsc"))
                    .or_else(|| dirs::home_dir().map(|h| h.join(".local/bin/runsc")))
                    .context("--isolation gvisor needs runsc (pass --runsc)")?;
                if !hal_sandbox::gvisor_available(&p) {
                    bail!(
                        "gVisor doesn't run here under bubblewrap ({}): it needs rootless user namespaces and the gvisor-bin/ helpers next to runsc",
                        p.display()
                    );
                }
                Some(p)
            } else {
                None
            };
            jobs::runner(once, poll, gvisor).await
        }
        Some(Cmd::Yeti) => {
            hal_tui::showcase::yeti_sheet().await?;
            Ok(0)
        }
        Some(Cmd::Demo { id }) => {
            let ids = if id == "all" {
                hal_ui::demo::all_ids()
            } else {
                match hal_ui::demo::resolve(&id) {
                    Some(i) => vec![i],
                    None => bail!(
                        "no screen '{id}'; try one of: {}",
                        hal_ui::demo::all_ids().join(", ")
                    ),
                }
            };
            hal_tui::showcase::demo(ids).await?;
            Ok(0)
        }
        Some(Cmd::Sessions { cwd }) => {
            let ws = workspace(&cwd)?;
            let dir = SessionLog::sessions_dir(&ws);
            let mut files: Vec<_> = std::fs::read_dir(&dir)
                .map(|r| r.flatten().map(|e| e.path()).collect())
                .unwrap_or_default();
            files.sort();
            if files.is_empty() {
                println!("no sessions for {}", ws.display());
            }
            for f in files.iter().rev().take(20) {
                let msgs = SessionLog::read_messages(f).unwrap_or_default();
                let first = msgs.first().map(|m| {
                    let t = m
                        .content
                        .iter()
                        .filter_map(|b| b.as_text())
                        .filter(|t| !t.starts_with("<env>"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    t.chars().take(70).collect::<String>()
                });
                println!(
                    "{}  {:>3} msgs  {}",
                    f.file_stem().unwrap().to_string_lossy(),
                    msgs.len(),
                    first.unwrap_or_default()
                );
            }
            Ok(0)
        }
        Some(Cmd::Doctor { run }) => doctor(&run).await,
        None => {
            use std::io::IsTerminal;
            let headless = cli.print.is_some();
            let tty = std::io::stdout().is_terminal() && std::io::stdin().is_terminal();
            // First boot on a terminal: the logo, then plan / theme / accent.
            let mut intro_done = false;
            if !headless && tty && profile::load()?.is_none() {
                match hal_tui::showcase::setup(None, !cli.run.no_intro, "").await? {
                    Some((p, code)) => {
                        profile::finish(None, p, code).await?;
                    }
                    None => {
                        println!(
                            "setup skipped: individual plan for now; run `hal setup` any time"
                        );
                        profile::save(&hal_ui::profile::Profile::default())?;
                    }
                }
                intro_done = true;
            }
            let agent = build_agent(&cli.run, headless, true).await?;
            let cases = match cli.print {
                Some(_) => None,
                None => capture::source(&agent, &config::load(&workspace(&cli.run.cwd)?)?),
            };
            let agent_hidden = access::last().map(|a| a.hidden()).unwrap_or_default();
            match cli.print {
                Some(prompt) => {
                    let log = agent.session_path().map(|p| p.to_path_buf());
                    let code = headless::run(agent, &prompt, &cli.run).await?;
                    let sync_on = config::load(&workspace(&cli.run.cwd)?)?
                        .sync
                        .sessions
                        .unwrap_or(true);
                    if let (Some(log), true, Some(_)) =
                        (log, sync_on, gateway::sync_source(sync_on))
                        && let Err(e) = gateway::sync_session(&log).await
                    {
                        eprintln!("hal: session sync skipped: {e}");
                    }
                    Ok(code)
                }
                None => {
                    let creds = gateway::load_credentials();
                    let plan = profile::load()?.unwrap_or_default();
                    let opts = hal_tui::TuiOpts {
                        connected: creds
                            .as_ref()
                            .map(|c| vec![c.gateway_url.clone()])
                            .unwrap_or_default(),
                        badge: plan.badge(),
                        hidden: agent_hidden.clone(),
                        panels: Some(Arc::new(panels::CliPanels::new(
                            workspace(&cli.run.cwd)?,
                            config::load(&workspace(&cli.run.cwd)?)?,
                            access::last().unwrap_or_else(access::Access::individual),
                            research::ModelArgs::of(&cli.run),
                        ))),
                        models: Some(Arc::new(models::CliModels::new(
                            config::load(&workspace(&cli.run.cwd)?)?,
                            access::last().unwrap_or_else(access::Access::individual),
                        ))),
                        cases: cases.clone(),
                        budget: gateway::budget_source(),
                        sync: gateway::sync_source(
                            config::load(&workspace(&cli.run.cwd)?)?
                                .sync
                                .sessions
                                .unwrap_or(true),
                        ),
                        intro: !cli.run.no_intro && tty && !intro_done,
                    };
                    hal_tui::run(agent, opts).await?;
                    Ok(0)
                }
            }
        }
    }
}

pub fn workspace(cwd: &Option<PathBuf>) -> Result<PathBuf> {
    let p = match cwd {
        Some(p) => p.clone(),
        None => std::env::current_dir()?,
    };
    p.canonicalize()
        .with_context(|| format!("workspace {}", p.display()))
}

pub fn parse_mode(s: &str) -> Result<Mode> {
    Ok(match s {
        "ask" | "default" => Mode::Ask,
        "accept-edits" | "acceptEdits" | "edits" => Mode::AcceptEdits,
        "plan" => Mode::Plan,
        "auto" => Mode::Auto,
        o => bail!("unknown mode '{o}' (ask | accept-edits | plan | auto)"),
    })
}

/// Pick the backend and build a provider.
pub async fn build_provider(
    args: &RunArgs,
    cfg: &config::FileConfig,
    verbose: bool,
) -> Result<(Arc<dyn Provider>, String)> {
    if let Some(name) = &args.provider {
        let eco = eco::Eco::load()?;
        return eco::provider(&eco, name, args.model.clone(), cfg, verbose).await;
    }
    // Guests default to local models; their own key is the other option.
    let has_claude_creds = claude_available();
    let backend = args
        .backend
        .clone()
        .or_else(|| cfg.backend.clone())
        .unwrap_or_else(|| {
            if has_claude_creds {
                "anthropic".into()
            } else {
                "local".into()
            }
        });
    match backend.as_str() {
        "anthropic" | "claude" => {
            let (p, default_model) = claude_provider(args.base_url.clone(), cfg)?;
            let model = args
                .model
                .clone()
                .or_else(|| cfg.anthropic.model.clone())
                .unwrap_or(default_model);
            Ok((p, model))
        }
        "local" | "ollama" | "openai" => {
            let base = args
                .base_url
                .clone()
                .or_else(|| cfg.local.base_url.clone())
                .or_else(|| std::env::var("HAL_LOCAL_URL").ok())
                .unwrap_or_else(|| "http://localhost:11434/v1".into());
            let model = match args.model.clone().or_else(|| cfg.local.model.clone()) {
                Some(m) => m,
                None => first_local_model(&base).await.with_context(|| {
                    format!("no local model configured and none found at {base}; pass --model")
                })?,
            };
            let key = std::env::var("HAL_LOCAL_API_KEY").ok();
            local_provider(&base, key, model, cfg, verbose, "local").await
        }
        o => bail!("unknown backend '{o}' (anthropic | local)"),
    }
}

/// The role's say on where a model runs: a connection, or a local server.
pub fn require_provider(
    access: &access::Access,
    connection: bool,
    kind: Option<hal_providers::ProviderKind>,
) -> Result<()> {
    if connection {
        access.require("eco", "running on a connection (--provider)")
    } else if kind == Some(hal_providers::ProviderKind::OpenAiCompat) {
        access.require("local_models", "running local models")
    } else {
        Ok(())
    }
}

/// A provider for an OpenAI-compatible server at `base` (`.../v1`): Ollama's
/// native API with an auto-tuned context window when it's Ollama and there's
/// no key, else plain OpenAI-compatible.
pub async fn local_provider(
    base: &str,
    key: Option<String>,
    model: String,
    cfg: &config::FileConfig,
    verbose: bool,
    label: &str,
) -> Result<(Arc<dyn Provider>, String)> {
    // Ollama: native API with an auto-tuned context window.
    if key.is_none() && hal_providers::local::ollama::detect(base).await {
        use hal_providers::local::ollama::{Ollama, OllamaOpts};
        use hal_providers::local::tune::{KvType, TuneOpts};
        let mut tune = TuneOpts {
            override_ctx: cfg.local.num_ctx,
            ..TuneOpts::default()
        };
        if let Some(m) = cfg.local.max_ctx {
            tune.max_ctx = m;
        }
        if let Some(k) = cfg.local.kv_cache_type.as_deref() {
            tune.kv_type = KvType::parse(k)
                .with_context(|| format!("local.kv_cache_type '{k}' (f16 | q8_0 | q4_0)"))?;
        }
        let p = Ollama::connect(
            base,
            &model,
            OllamaOpts {
                tune,
                think: cfg.local.think,
                any_memory: cfg.local.memory_check == Some(false),
            },
        )
        .await
        .map_err(|e| anyhow::anyhow!("{}", e.message))?;
        if verbose {
            eprintln!("hal: local {model}: {}", p.plan.summary());
            for w in &p.plan.warnings {
                eprintln!("hal: note: {w}");
            }
        }
        return Ok((Arc::new(p), model));
    }
    let ctx = cfg
        .local
        .num_ctx
        .or(hal_providers::local::discover_context(base).await);
    Ok((
        Arc::new(OpenAiCompat::new(base, key, format!("{label}@{base}")).with_context(ctx)),
        model,
    ))
}

/// Whether Claude can be used: a gateway login, HAL_TOKEN, or an
/// Anthropic key (guests: only their own key).
pub fn claude_available() -> bool {
    let own_key = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]
        .iter()
        .any(|k| std::env::var_os(k).is_some());
    if gateway::is_guest() {
        own_key
    } else {
        gateway::load_credentials().is_some() || std::env::var_os("HAL_TOKEN").is_some() || own_key
    }
}

/// The Claude provider from the user's credentials: a HAL gateway login,
/// HAL_TOKEN, or an Anthropic key. Returns it with the default model.
pub fn claude_provider(
    base_url: Option<String>,
    cfg: &config::FileConfig,
) -> Result<(Arc<dyn Provider>, String)> {
    // A guest's own key goes straight to Anthropic and never to the org
    // (§9: "own key stays local"); the org's Claude needs a host's grant.
    if gateway::is_guest() {
        let base = cfg
            .anthropic
            .base_url
            .clone()
            .unwrap_or_else(|| DEFAULT_BASE_URL.into());
        if let Ok(k) = std::env::var("ANTHROPIC_API_KEY") {
            return Ok((
                Arc::new(Anthropic::new(base, Auth::ApiKey(k))),
                "claude-opus-5-5".into(),
            ));
        }
        if let Ok(t) = std::env::var("ANTHROPIC_AUTH_TOKEN") {
            return Ok((
                Arc::new(Anthropic::new(base, Auth::Bearer(t))),
                "claude-opus-5-5".into(),
            ));
        }
    }
    let creds = gateway::load_credentials();
    // A gateway token only ever goes to its own gateway.
    let from_login = std::env::var_os("HAL_TOKEN").is_none() && creds.is_some();
    let base = base_url
        .or_else(|| std::env::var("HAL_GATEWAY_URL").ok())
        .or_else(|| {
            from_login
                .then(|| creds.as_ref().map(|c| c.gateway_url.clone()))
                .flatten()
        })
        .or_else(|| cfg.anthropic.base_url.clone())
        .or_else(|| std::env::var("ANTHROPIC_BASE_URL").ok())
        .unwrap_or_else(|| DEFAULT_BASE_URL.into());
    let auth = if let Ok(t) = std::env::var("HAL_TOKEN") {
        Auth::Bearer(t)
    } else if let Some(c) = creds.as_ref() {
        Auth::Bearer(c.token.clone())
    } else if let Ok(k) = std::env::var("ANTHROPIC_API_KEY") {
        Auth::ApiKey(k)
    } else if let Ok(t) = std::env::var("ANTHROPIC_AUTH_TOKEN") {
        Auth::Bearer(t)
    } else {
        bail!(
            "no Claude credentials: set HAL_TOKEN (HAL gateway) or ANTHROPIC_API_KEY, or use --backend local"
        );
    };
    Ok((
        Arc::new(Anthropic::new(base, auth)),
        "claude-opus-5-5".into(),
    ))
}

/// The Claude lane for a local session (findings/00 §6), when routing is on
/// and Claude credentials exist.
fn route_cfg(cfg: &config::FileConfig) -> Option<hal_core::routing::RouteCfg> {
    if cfg.routing.enabled == Some(false) {
        return None;
    }
    // Guests escalate only with their own key (§6.4).
    if gateway::is_guest()
        && std::env::var_os("ANTHROPIC_API_KEY").is_none()
        && std::env::var_os("ANTHROPIC_AUTH_TOKEN").is_none()
    {
        return None;
    }
    let (provider, default_model) = claude_provider(None, cfg).ok()?;
    let model = cfg
        .routing
        .claude_model
        .clone()
        .or_else(|| cfg.anthropic.model.clone())
        .unwrap_or(default_model);
    Some(hal_core::routing::RouteCfg {
        claude: hal_core::routing::ClaudeLane {
            provider,
            model,
            effort: cfg
                .routing
                .effort
                .clone()
                .or_else(|| cfg.anthropic.effort.clone()),
        },
        auto: cfg.routing.auto.unwrap_or(false),
        routine_local: cfg.routing.routine_local.unwrap_or(false),
    })
}

async fn first_local_model(base: &str) -> Result<String> {
    let url = format!("{}/models", base.trim_end_matches('/'));
    let v: serde_json::Value = reqwest::get(&url).await?.json().await?;
    v["data"][0]["id"]
        .as_str()
        .map(str::to_owned)
        .context("server listed no models")
}

pub async fn build_agent(args: &RunArgs, headless: bool, with_log: bool) -> Result<Agent> {
    build_agent_with(args, headless, with_log, None, None).await
}

/// `build_agent`, optionally with a given provider (job runs use a token
/// minted for the job's owner instead of this machine's credentials).
pub async fn build_agent_with(
    args: &RunArgs,
    headless: bool,
    with_log: bool,
    provider: Option<(Arc<dyn Provider>, String)>,
    team: Option<gateway::TeamState>,
) -> Result<Agent> {
    let ws = workspace(&args.cwd)?;
    let cfg = config::load(&ws)?;
    // A given provider means someone else's identity (a job run): the
    // caller passes the team state fetched for that identity.
    let own_identity = provider.is_none();
    let team = match team {
        Some(t) => Some(t),
        None if own_identity => gateway::team_state().await,
        None => None,
    };
    // What this session may use: everything alone; the role's grants in an
    // org (findings/10 R2: unusable tools are never registered).
    let access = access::resolve(team.as_ref()).await?;
    let (provider, model) = match provider {
        Some(p) => p,
        None => build_provider(args, &cfg, !args.json).await?,
    };
    require_provider(&access, args.provider.is_some(), Some(provider.kind()))?;

    let mut sandbox = SandboxConfig::new(&ws);
    sandbox.enabled = !args.no_sandbox && cfg.sandbox.unwrap_or(true);
    sandbox.allow_network = args.allow_network || cfg.allow_network.unwrap_or(false);
    // The guest floor (findings/00 §9) is deterministic: always sandboxed,
    // no network, and a denial limit. Nothing a guest passes turns it off.
    sandbox.gvisor = args.gvisor.clone();
    let guest = gateway::is_guest();
    if guest {
        if !sandbox.enabled || sandbox.allow_network {
            eprintln!(
                "hal: guest sessions always run sandboxed without network; ignoring --no-sandbox/--allow-network"
            );
        }
        sandbox.enabled = true;
        sandbox.allow_network = false;
        if !hal_sandbox::available() {
            bail!(
                "guest sessions need the sandbox, and bubblewrap isn't available here (install the `bubblewrap` package)"
            );
        }
    }
    if sandbox.enabled && !hal_sandbox::available() {
        eprintln!(
            "hal: warning: bubblewrap is unavailable; shell commands will run unsandboxed and require approval"
        );
    }
    let mut domains = cfg.network.allow.clone().unwrap_or_default();
    domains.extend(args.allow_domains.iter().cloned());
    if !access.can("tools.web") {
        sandbox.allow_network = false;
        domains.clear();
    }
    if guest {
        domains.clear();
    }
    if sandbox.active() && !sandbox.allow_network && !domains.is_empty() {
        sandbox.egress = Some(start_egress(&domains)?);
    }
    let mut ctx = ToolCtx::new(&ws, ws.join(".hal").join("out"), sandbox.clone());
    // The Commons, when logged in to a gateway: search and read for everyone
    // the policy allows (guests: the org-wide shelf), saving for members.
    let commons = gateway::CommonsClient::from_login(&model).map(std::sync::Arc::new);
    // Individual plan: findings live in a local SQLite store with the same
    // API and rules as the org's Commons.
    let local_findings = if commons.is_none() && !access.org {
        match findings::open_default(&cfg, &model).await {
            Ok(s) => Some(std::sync::Arc::new(s)),
            Err(e) => {
                eprintln!("hal: local findings store unavailable: {e:#}");
                None
            }
        }
    } else {
        None
    };
    let mut extra: Vec<std::sync::Arc<dyn hal_tools::Tool>> = vec![];
    // Web pages, one approved site at a time; with nobody there to approve,
    // only the sites named up front.
    if access.can("tools.web") && !guest && !(headless && domains.is_empty()) {
        extra.push(std::sync::Arc::new(hal_tools::web::WebRead::new(
            headless.then(|| domains.clone()),
        )));
    }
    // Searches ask each time, so somebody has to be there. `hal study` does
    // its own, when told to.
    if access.can("tools.web") && !guest && !headless {
        extra.push(std::sync::Arc::new(hal_tools::search::Search::papers()));
        match cfg.search.engine() {
            Ok(e) => extra.push(std::sync::Arc::new(hal_tools::search::Search::web(e))),
            Err(e) => eprintln!("hal: no web search: {e:#}"),
        }
    }
    // MCP servers (only tools whose pins hold) and the user's connections
    // (hal eco): list / ask / fetch.
    let follow = connections::Follow::new(&ws, &access);
    let connected = hal_core::connections::Connections::current(&follow).await;
    extra.extend(connected.tools.iter().cloned());
    let mut notes = connected.notes.clone();
    if let Some(c) = commons.as_ref().filter(|_| access.can("commons.read")) {
        ctx.commons = Some(c.clone());
        extra.push(std::sync::Arc::new(hal_tools::commons::CommonsSearch::new()));
        extra.push(std::sync::Arc::new(hal_tools::commons::CommonsGet::new()));
        if !gateway::is_guest() && access.can("commons.write") {
            extra.push(std::sync::Arc::new(hal_tools::commons::CommonsSave::new()));
        }
    } else if let Some(l) = &local_findings {
        ctx.commons = Some(l.clone());
        extra.push(std::sync::Arc::new(hal_tools::commons::CommonsSearch::new()));
        extra.push(std::sync::Arc::new(hal_tools::commons::CommonsGet::new()));
        extra.push(std::sync::Arc::new(hal_tools::commons::CommonsSave::new()));
    }
    // Skills (findings/10 R7): built in, the user's, the project's; those
    // needing a function the role lacks are left out.
    let (skills, bad) = hal_tools::skills::discover(&ws, hal_tools::skills::user_dir().as_deref());
    for b in bad {
        notes.push(format!("skipped a skill: {b}"));
    }
    let skills = hal_tools::skills::visible(skills, |f| access.can(f));
    let skills_index = hal_tools::skills::index_prompt(&skills);
    if !skills.is_empty() {
        let skills = std::sync::Arc::new(skills);
        extra.push(std::sync::Arc::new(hal_tools::skills::SkillTool::new(
            skills.clone(),
        )));
        if hal_tools::skills::SkillCheck::needed(&skills) && access.can("tools.shell") {
            extra.push(std::sync::Arc::new(hal_tools::skills::SkillCheck::new(
                skills,
            )));
        }
    }
    if access.org {
        let off = access.off_list();
        if !off.is_empty() {
            notes.push(format!(
                "your org role ({}) has these turned off: {}",
                access.role.as_deref().unwrap_or("?"),
                off.join(", ")
            ));
        }
        if access.source == "cache" {
            notes.push("org server unreachable: using your role's last known permissions".into());
        }
    }
    // Helpers: the main agent can split a task across parallel sub-agents.
    if access.can("agents") {
        extra.push(std::sync::Arc::new(hal_core::delegate::Delegate::new()));
    }
    // Scored research runs: set up here, run in the background.
    if access.can("research") && !headless && sandbox.active() {
        extra.push(std::sync::Arc::new(research::ResearchStart::new(args)));
    }
    // Correct once, lint forever: corrections become repo rules.
    if access.can("tools.edit") {
        extra.push(std::sync::Arc::new(hal_tools::verify::RuleAdd::new()));
    }
    let mut builtin_off = vec![];
    if !access.can("tools.shell") {
        builtin_off.push("bash");
    } else if sandbox.active() {
        // Bash first: with a sandboxed shell, searching goes through rg,
        // grep and find, which combine with pipes and git in one call.
        // Models pick dedicated search tools whenever they are offered,
        // whatever the prompt says.
        builtin_off.extend(["grep", "glob"]);
    }
    if !access.can("tools.edit") {
        builtin_off.extend(["write_file", "edit_file"]);
    }
    let mut policy = Policy::new(sandbox.masked.clone());
    policy.headless = headless && !args.yes;
    policy.grants = hal_tools::web::grants(&domains);

    let mut acfg = AgentConfig::new(&model);
    acfg.effort = args
        .effort
        .clone()
        .or_else(|| cfg.anthropic.effort.clone())
        .or(acfg.effort);
    acfg.budget_usd = args.budget.or(cfg.budget_usd);
    // Headless runs (-p, evals, jobs) have nobody to answer questions.
    acfg.interactive = !headless;
    acfg.test_cmd = args.test_cmd.clone().or(cfg.test_cmd.clone());
    // The repo's checks, loaded once: a turn can't loosen its own gate.
    let pipeline = hal_tools::verify::Pipeline::load(&ws, acfg.test_cmd.as_deref());
    for p in &pipeline.problems {
        notes.push(format!("verification config: {p}"));
    }
    acfg.verify = Some(std::sync::Arc::new(pipeline));
    if guest {
        acfg.denial_limit = Some((3, 20));
    }

    let (log, messages) = if !with_log {
        (None, vec![])
    } else if let Some(r) = &args.resume {
        let path = if r == "latest" {
            SessionLog::latest(&ws).context("no previous session in this workspace")?
        } else {
            PathBuf::from(r)
        };
        let (log, mut msgs) = SessionLog::open(&path)?;
        hal_core::session::repair_dangling(&mut msgs);
        (Some(log), msgs)
    } else {
        let meta = Record::Meta {
            session_id: String::new(),
            workspace: ws.display().to_string(),
            model: model.clone(),
            provider: provider.label(),
            created: chrono::Local::now().to_rfc3339(),
            hal_version: env!("CARGO_PKG_VERSION").into(),
        };
        (
            Some(SessionLog::create(&SessionLog::sessions_dir(&ws), meta)?),
            vec![],
        )
    };

    let mut agent = Agent::new(
        provider,
        Registry::builtin().without(&builtin_off).with(extra),
        ctx,
        policy,
        acfg,
        log,
        messages,
    );
    let mode = args
        .mode
        .clone()
        .or(cfg.mode.clone())
        .map(|m| parse_mode(&m))
        .transpose()?
        .unwrap_or(Mode::Ask);
    // Improve the loop, then automate it: nobody reviews an unattended run
    // that changes files, so the repo's own checks have to.
    let unattended_edits = headless && (args.yes || matches!(mode, Mode::Auto | Mode::AcceptEdits));
    if unattended_edits
        && !args.unverified
        && agent.cfg.verify.as_ref().is_none_or(|p| p.is_empty())
        && agent.cfg.test_cmd.is_none()
    {
        bail!(
            "refusing to run unattended: this repo has no checks, so nothing would verify what HAL changes.\n\
             Add them first (`hal verify init` writes .hal/verify.toml from what it finds), or pass --unverified \
             to run anyway and review the result yourself."
        );
    }
    agent.mode.set(mode);
    // A local primary with Claude credentials gets the hybrid route.
    if agent.provider.kind() == hal_providers::ProviderKind::OpenAiCompat
        && let Some(r) = route_cfg(&cfg)
    {
        agent.set_route(r);
    }
    agent.notes = notes;
    agent.follow_connections(std::sync::Arc::new(follow), connected);
    agent.set_skills_index(skills_index);
    // Lessons: the team's, accepted in the console (findings/00 §8), or on
    // the individual plan the ones adopted from `hal improve`. Read once, so
    // the prompt cache holds all session.
    let mut lessons = match &args.playbook {
        Some(p) => improve::lessons(
            &std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?,
        ),
        None if !access.org => improve::accepted(&model),
        None => vec![],
    };
    if let Some(t) = &team {
        lessons.splice(0..0, t.playbook.iter().cloned());
    }
    if !lessons.is_empty() {
        agent.set_playbook(lessons);
    }
    if let Some(team) = team
        && let Some(r) = agent.route.as_mut()
    {
        r.routine_local |= team.routine_local;
    }
    // The Claude Code engine (findings/00 §10).
    let engine = args
        .engine
        .clone()
        .or(cfg.engine.clone())
        .unwrap_or_else(|| "hal".into());
    match engine.as_str() {
        "hal" => {}
        "claude-code" | "claude_code" | "cc" => {
            access.require("bridge.claude_code", "the Claude Code engine")?;
            // Claude Code brings its own tools; HAL's never reach it.
            agent.connections = None;
            let claude = which("claude").context(
                "--engine claude-code needs the `claude` CLI on PATH (https://claude.com/claude-code)",
            )?;
            let creds = gateway::load_credentials();
            let gw = std::env::var("HAL_GATEWAY_URL")
                .ok()
                .or_else(|| creds.as_ref().map(|c| c.gateway_url.clone()));
            let key_helper = gw.as_ref().map(|_| {
                format!(
                    "{} token",
                    std::env::current_exe()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| "hal".into())
                )
            });
            let id = agent.session_id().unwrap_or("default").to_string();
            agent.bridge = Some(hal_core::bridge::ClaudeBridge::new(
                hal_core::bridge::BridgeCfg {
                    claude,
                    base_url: gw,
                    key_helper,
                    model: args
                        .model
                        .clone()
                        .or(cfg.anthropic.model.clone())
                        .unwrap_or_else(|| "claude-opus-5-5".into()),
                    max_turns: agent.cfg.max_iterations,
                    config_dir: dirs::data_dir()
                        .unwrap_or_else(|| PathBuf::from("."))
                        .join("hal")
                        .join("bridge")
                        .join(id),
                },
            ));
        }
        o => bail!("unknown engine '{o}' (hal | claude-code)"),
    }
    // Read-only helpers on another model, if the user set one. Not for job
    // runs: they carry their owner's identity, not this machine's.
    if own_identity && agent.bridge.is_none() && agent.tools.get(hal_core::delegate::NAME).is_some()
    {
        match helper_lane::connect(args, &cfg, &access).await {
            Ok(l) => agent.read_lane = l,
            Err(note) => agent.notes.push(note),
        }
    }
    if let Some(id) = agent.session_id() {
        if let Some(c) = &commons {
            *c.session.lock().unwrap() = Some(id.to_string());
        }
        if let Some(l) = &local_findings {
            *l.session.lock().unwrap() = Some(id.to_string());
        }
    }
    Ok(agent)
}

/// Start the allowlisting proxy on a socket in a directory only this user
/// can open.
fn start_egress(domains: &[String]) -> Result<hal_sandbox::Egress> {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!("hal-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let proxy = hal_sandbox::egress::EgressProxy::start(
        &dir.join("egress.sock"),
        hal_sandbox::egress::Allowlist::new(domains.iter().cloned()),
    )
    .context("starting the egress proxy")?;
    Ok(hal_sandbox::Egress {
        proxy: std::sync::Arc::new(proxy),
        bridge_exe: std::env::current_exe()?,
    })
}

async fn doctor(args: &RunArgs) -> Result<i32> {
    let ws = workspace(&args.cwd)?;
    println!("workspace     {}", ws.display());
    println!(
        "config        {}",
        config::user_config_path()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    );
    println!(
        "sandbox       {}",
        if hal_sandbox::available() {
            "bubblewrap OK"
        } else {
            "bubblewrap UNAVAILABLE"
        }
    );
    println!("sessions      {}", SessionLog::sessions_dir(&ws).display());
    let cfg = config::load(&ws)?;
    let mut domains = cfg.network.allow.clone().unwrap_or_default();
    domains.extend(args.allow_domains.iter().cloned());
    println!(
        "network       {}",
        if args.allow_network || cfg.allow_network.unwrap_or(false) {
            "open (sandbox network allowed)".to_string()
        } else if domains.is_empty() {
            "off in the sandbox (allow domains with network.allow or --allow-domain)".to_string()
        } else {
            format!("egress proxy for: {}", domains.join(", "))
        }
    );
    for backend in ["anthropic", "local"] {
        let a = RunArgs {
            backend: Some(backend.into()),
            ..args.clone()
        };
        match build_provider(&a, &cfg, true).await {
            Ok((p, model)) => println!("{backend:<13} {} model={model}", p.label()),
            Err(e) => println!("{backend:<13} unavailable: {e:#}"),
        }
    }
    Ok(0)
}

/// A program on PATH, like `command -v`.
fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|d| std::path::Path::new(d).join(name))
        .find(|p| {
            use std::os::unix::fs::PermissionsExt;
            p.metadata()
                .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        })
}

#[derive(Subcommand, Debug)]
pub enum SkillsCmd {
    /// List the skills this workspace loads (the default).
    List {
        #[arg(long)]
        json: bool,
    },
    /// Print one skill's playbook.
    Show { name: String },
}

async fn skills_cmd(cmd: Option<SkillsCmd>) -> Result<()> {
    use hal_tools::skills;
    let ws = workspace(&None)?;
    let (all, bad) = skills::discover(&ws, skills::user_dir().as_deref());
    let access = access::resolve(None).await?;
    let (shown, gated): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|s| s.functions.iter().all(|f| access.can(f)));
    match cmd.unwrap_or(SkillsCmd::List { json: false }) {
        SkillsCmd::List { json: true } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "skills": shown, "not_allowed": gated, "errors": bad,
                }))?
            );
        }
        SkillsCmd::List { json: false } => {
            for s in &shown {
                let src = format!("{:?}", s.source).to_lowercase();
                let chk = if s.check.is_some() { "  [check]" } else { "" };
                println!("{:<14} {:<8} {}{chk}", s.name, src, s.description);
            }
            for s in &gated {
                println!(
                    "{:<14} {:<8} (not allowed for your org role: needs {})",
                    s.name,
                    "",
                    s.functions.join(", ")
                );
            }
            for b in &bad {
                eprintln!("hal: skipped {b}");
            }
        }
        SkillsCmd::Show { name } => {
            let s = shown
                .iter()
                .find(|s| s.name == name)
                .with_context(|| format!("no skill {name} (see `hal skills`)"))?;
            if let Some(c) = &s.credit {
                println!("<!-- from {c} -->");
            }
            println!("{}", s.body);
        }
    }
    Ok(())
}
