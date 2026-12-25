//! `hal mcp`: add servers (a local command or a remote URL), sign in to
//! remote ones, see what each offers, and pin (trust) its tool definitions
//! (findings/00 §12 week 6).

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use hal_tools::mcp::{self, PinState, Pins, ServerCfg};
use hal_tools::mcp_auth::{self, Secrets};

#[derive(Subcommand, Debug)]
pub enum McpCmd {
    /// Configured servers and each tool's pin state.
    List,
    /// Pin a server's current tool definitions (after reading them).
    Trust { server: String },
    /// Add a server: a remote one by `--url`, or a local one by its command
    /// after `--` (e.g. `hal mcp add notes -- npx -y some-mcp-server ~/notes`).
    Add {
        name: String,
        /// The remote server's address (streamable HTTP).
        #[arg(long, conflicts_with = "command")]
        url: Option<String>,
        /// `-` reads an API key from stdin. Leave out to sign in with the browser.
        #[arg(long, requires = "url")]
        key: Option<String>,
        /// Read the API key from this environment variable at use time.
        #[arg(long, requires = "url", conflicts_with = "key")]
        key_env: Option<String>,
        /// An app you registered with the server, if it needs one.
        #[arg(long, requires = "url")]
        client_id: Option<String>,
        /// The port in that app's redirect address (http://127.0.0.1:PORT/callback).
        #[arg(long, requires = "client_id")]
        callback_port: Option<u16>,
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Sign in to a remote server in your browser, or give it a new API key.
    Login {
        server: String,
        /// `-` reads an API key from stdin instead.
        #[arg(long)]
        key: Option<String>,
    },
    /// Forget a remote server's key or sign-in on this machine.
    Logout { server: String },
    /// Remove a server, its saved sign-in and its trusted tools.
    Remove { server: String },
}

/// One configured server: its command line, and its tools with their pin
/// state ("trusted" / "not trusted yet" / "blocked: changed"), or why it
/// couldn't be reached.
pub struct ServerStatus {
    pub name: String,
    pub command: String,
    pub remote: bool,
    /// "API key" or "signed in" (remote servers).
    pub auth: Option<&'static str>,
    pub needs_login: bool,
    pub tools: std::result::Result<Vec<(String, &'static str)>, String>,
}

fn secrets() -> Result<Secrets> {
    Secrets::user().context("no config directory")
}

pub async fn status(cfg: &crate::config::FileConfig) -> Vec<ServerStatus> {
    let pins = Pins::load();
    let servers = cfg.mcp.servers.clone().unwrap_or_default();
    futures::future::join_all(servers.iter().map(|(name, s)| one(name, s, &pins))).await
}

async fn one(name: &str, s: &ServerCfg, pins: &Pins) -> ServerStatus {
    let mut needs_login = false;
    let tools = match mcp::connect(name, s).await {
        Err(e) => {
            needs_login = e.needs_login;
            Err(e.to_string())
        }
        Ok(conn) => mcp::list_tools(&conn).await.map(|tools| {
            tools
                .iter()
                .map(|t| {
                    let state = match mcp::pin_state(pins, name, t) {
                        PinState::Trusted => "trusted",
                        PinState::New => "not trusted yet",
                        PinState::Changed => "blocked: changed since trusted",
                    };
                    (t["name"].as_str().unwrap_or("?").to_string(), state)
                })
                .collect()
        }),
    };
    ServerStatus {
        name: name.into(),
        command: s.label(),
        remote: s.url.is_some(),
        auth: secrets().ok().and_then(|x| x.describe(name, s)),
        needs_login,
        tools,
    }
}

fn find(cfg: &crate::config::FileConfig, server: &str) -> Result<ServerCfg> {
    cfg.mcp
        .servers
        .as_ref()
        .and_then(|m| m.get(server))
        .cloned()
        .with_context(|| format!("no MCP server named {server} in your config"))
}

/// Add a server and keep its API key, if any.
pub fn add(name: &str, cfg: &ServerCfg, key: Option<&str>) -> Result<()> {
    crate::config_edit::add_mcp_server(name, cfg)?;
    // Nothing left over from an earlier server of this name.
    secrets()?.forget(name);
    let mut pins = Pins::load();
    pins.forget(name);
    pins.save()?;
    if let (Some(k), Some(url)) = (key, &cfg.url)
        && let Err(e) = secrets()?.set_key(name, url, k)
    {
        crate::config_edit::remove_mcp_server(name)?;
        bail!(e);
    }
    Ok(())
}

/// Remove a server with its key or sign-in and its pins.
pub fn remove(name: &str) -> Result<()> {
    crate::config_edit::remove_mcp_server(name)?;
    secrets()?.forget(name);
    let mut pins = Pins::load();
    pins.forget(name);
    pins.save()?;
    Ok(())
}

pub fn logout(server: &str) -> Result<bool> {
    Ok(secrets()?.forget(server))
}

/// Sign in with the browser, from the TUI: nothing may be printed.
pub async fn login_quiet(cfg: &crate::config::FileConfig, server: &str) -> Result<()> {
    let s = find(cfg, server)?;
    let show = |url: &str| {
        if mcp_auth::open_browser(url) {
            Ok(())
        } else {
            Err(format!(
                "can't open a browser here; run `hal mcp login {server}` in a terminal, it prints the link"
            ))
        }
    };
    mcp_auth::login(&secrets()?, server, &s, show, None)
        .await
        .map_err(anyhow::Error::msg)
}

fn read_key(key: Option<&str>) -> Result<Option<String>> {
    match key {
        None => Ok(None),
        Some("-") => {
            let mut s = String::new();
            std::io::stdin().read_line(&mut s)?;
            let s = s.trim();
            if s.is_empty() {
                bail!("no key on stdin");
            }
            Ok(Some(s.into()))
        }
        Some(_) => bail!(
            "pass the key on stdin (`--key -`), not as an argument: arguments end up in shell history"
        ),
    }
}

async fn login(cfg: &crate::config::FileConfig, server: &str, key: Option<&str>) -> Result<()> {
    let s = find(cfg, server)?;
    if let Some(k) = read_key(key)? {
        let url = s
            .url
            .as_deref()
            .with_context(|| format!("{server} runs on this machine and takes no key"))?;
        if let Some(v) = &s.key_env {
            bail!("{server} reads its key from ${v}; change it there");
        }
        secrets()?
            .set_key(server, url, &k)
            .map_err(anyhow::Error::msg)?;
        println!("saved the key for {server}");
        return Ok(());
    }
    // The browser may be on another machine: its last address can be pasted.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let show = |url: &str| {
        let opened = mcp_auth::open_browser(url);
        println!(
            "{}\n\n  {url}\n\nBrowser on another machine? Sign in there, then paste the address it ends on (http://127.0.0.1:…) here.",
            if opened {
                "Sign in in your browser. If it didn't open, go to:"
            } else {
                "To sign in, open:"
            }
        );
        std::thread::spawn(move || {
            for l in std::io::stdin().lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        Ok(())
    };
    mcp_auth::login(&secrets()?, server, &s, show, Some(rx))
        .await
        .map_err(anyhow::Error::msg)?;
    println!("signed in to {server}");
    Ok(())
}

/// Pin a server's current tool definitions without printing (the TUI).
/// Returns how many tools are now trusted.
pub async fn trust(cfg: &crate::config::FileConfig, server: &str) -> Result<usize> {
    let conn = mcp::connect(server, &find(cfg, server)?).await?;
    let tools = mcp::list_tools(&conn).await.map_err(anyhow::Error::msg)?;
    if tools.is_empty() {
        bail!("{server} lists no tools");
    }
    let mut pins = Pins::load();
    pins.trust(server, &tools);
    pins.save()?;
    Ok(tools.len())
}

pub async fn run(cmd: McpCmd) -> Result<i32> {
    let ws = crate::workspace(&None)?;
    let cfg = crate::config::load(&ws)?;
    crate::access::resolve(None)
        .await?
        .require("mcp", "MCP servers (hal mcp)")?;
    let cmd = match cmd {
        McpCmd::Add {
            name,
            url,
            key,
            key_env,
            client_id,
            callback_port,
            command,
        } => {
            let mut command = command.into_iter();
            let s = ServerCfg {
                command: command.next().unwrap_or_default(),
                args: command.collect(),
                url,
                key_env,
                client_id,
                callback_port,
                ..Default::default()
            };
            add(&name, &s, read_key(key.as_deref())?.as_deref())?;
            println!("added {name} ({})", s.label());
            let st = one(&name, &s, &Pins::load()).await;
            match st.tools {
                Ok(t) => println!(
                    "it answers and offers {} tool(s): `hal mcp list` shows them, `hal mcp trust {name}` lets HAL use them",
                    t.len()
                ),
                Err(_) if st.needs_login => {
                    println!("next: `hal mcp login {name}` to sign in")
                }
                Err(e) => println!("it doesn't answer yet: {e}"),
            }
            return Ok(0);
        }
        McpCmd::Login { server, key } => {
            login(&cfg, &server, key.as_deref()).await?;
            println!(
                "next: `hal mcp trust {server}`, once you've read its tools in `hal mcp list`"
            );
            return Ok(0);
        }
        McpCmd::Logout { server } => {
            println!(
                "{}",
                if logout(&server)? {
                    format!(
                        "forgot the key or sign-in for {server} (to revoke it, use the server's own settings)"
                    )
                } else {
                    format!("nothing was saved for {server}")
                }
            );
            return Ok(0);
        }
        McpCmd::Remove { server } => {
            remove(&server)?;
            println!("removed {server}");
            return Ok(0);
        }
        c => c,
    };
    let servers = cfg.mcp.servers.clone().unwrap_or_default();
    if servers.is_empty() {
        println!(
            "no MCP servers yet. Add one:\n\n  hal mcp add linear --url https://mcp.linear.app/mcp     (remote)\n  hal mcp add notes -- npx -y some-mcp-server ~/notes     (runs on this machine)"
        );
        return Ok(0);
    }
    let mut pins = Pins::load();
    match cmd {
        McpCmd::List => {
            for (name, s) in &servers {
                println!("{name}  ({})", s.label());
                let conn = match mcp::connect(name, s).await {
                    Ok(c) => c,
                    Err(e) => {
                        println!("  ✗ {e}");
                        continue;
                    }
                };
                let tools = match mcp::list_tools(&conn).await {
                    Ok(t) => t,
                    Err(e) => {
                        println!("  ✗ {e}");
                        continue;
                    }
                };
                for t in tools {
                    let (mark, note) = match mcp::pin_state(&pins, name, &t) {
                        PinState::Trusted => ("✓", "trusted"),
                        PinState::New => ("·", "not trusted yet"),
                        PinState::Changed => ("✗", "BLOCKED: changed since trusted"),
                    };
                    println!(
                        "  {mark} {:<28} {note}\n      {}",
                        t["name"].as_str().unwrap_or("?"),
                        t["description"].as_str().unwrap_or("").replace('\n', " ")
                    );
                }
            }
        }
        McpCmd::Trust { server } => {
            let conn = mcp::connect(&server, &find(&cfg, &server)?).await?;
            let tools = mcp::list_tools(&conn).await.map_err(anyhow::Error::msg)?;
            if tools.is_empty() {
                bail!("{server} lists no tools");
            }
            println!(
                "Trusting {} tool(s) from {server}. HAL will block any of them whose name, description or input schema later changes:\n",
                tools.len()
            );
            for t in &tools {
                let state = mcp::pin_state(&pins, &server, t);
                println!(
                    "  {} {}{}\n      {}",
                    if state == PinState::Changed {
                        "↻"
                    } else {
                        "+"
                    },
                    t["name"].as_str().unwrap_or("?"),
                    if state == PinState::Changed {
                        " (changed)"
                    } else {
                        ""
                    },
                    t["description"].as_str().unwrap_or("").replace('\n', " ")
                );
            }
            pins.trust(&server, &tools);
            pins.save()?;
            println!(
                "\npinned in {}",
                Pins::path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            );
        }
        _ => unreachable!("handled above"),
    }
    Ok(0)
}
