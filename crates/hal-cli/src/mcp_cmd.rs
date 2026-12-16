//! `hal mcp list` and `hal mcp trust <server>`: see what each configured
//! MCP server offers and pin its tool definitions (findings/00 §12 week 6).

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use hal_tools::mcp::{self, PinState, Pins};

#[derive(Subcommand, Debug)]
pub enum McpCmd {
    /// Configured servers and each tool's pin state.
    List,
    /// Pin a server's current tool definitions (after reading them).
    Trust { server: String },
}

/// One configured server: its command line, and its tools with their pin
/// state ("trusted" / "not trusted yet" / "blocked: changed"), or why it
/// couldn't be reached.
pub struct ServerStatus {
    pub name: String,
    pub command: String,
    pub tools: std::result::Result<Vec<(String, &'static str)>, String>,
}

pub async fn status(cfg: &crate::config::FileConfig) -> Vec<ServerStatus> {
    let pins = Pins::load();
    let mut out = vec![];
    for (name, s) in cfg.mcp.servers.clone().unwrap_or_default() {
        let command = format!("{} {}", s.command, s.args.join(" "))
            .trim()
            .to_string();
        let tools = match mcp::connect(&name, &s).await {
            Err(e) => Err(e.to_string()),
            Ok(conn) => Ok(mcp::list_tools(&conn)
                .await
                .unwrap_or_default()
                .iter()
                .map(|t| {
                    let state = match mcp::pin_state(&pins, &name, t) {
                        PinState::Trusted => "trusted",
                        PinState::New => "not trusted yet",
                        PinState::Changed => "blocked: changed since trusted",
                    };
                    (t["name"].as_str().unwrap_or("?").to_string(), state)
                })
                .collect()),
        };
        out.push(ServerStatus {
            name,
            command,
            tools,
        });
    }
    out
}

/// Pin a server's current tool definitions without printing (the TUI).
/// Returns how many tools are now trusted.
pub async fn trust(cfg: &crate::config::FileConfig, server: &str) -> Result<usize> {
    let servers = cfg.mcp.servers.clone().unwrap_or_default();
    let s = servers
        .get(server)
        .with_context(|| format!("no MCP server named {server} in your config"))?;
    let conn = mcp::connect(server, s).await.map_err(anyhow::Error::msg)?;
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
    let servers = cfg.mcp.servers.unwrap_or_default();
    if servers.is_empty() {
        println!(
            "no MCP servers configured. Add them to ~/.config/hal/config.toml:\n\n[mcp.servers.docs]\ncommand = \"docs-mcp\"\nargs = [\"--stdio\"]"
        );
        return Ok(0);
    }
    let mut pins = Pins::load();
    match cmd {
        McpCmd::List => {
            for (name, s) in &servers {
                println!("{name}  ({} {})", s.command, s.args.join(" "));
                let conn = match mcp::connect(name, s).await {
                    Ok(c) => c,
                    Err(e) => {
                        println!("  ✗ {e}");
                        continue;
                    }
                };
                for t in mcp::list_tools(&conn).await.unwrap_or_default() {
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
            let s = servers
                .get(&server)
                .with_context(|| format!("no MCP server named {server} in your config"))?;
            let conn = mcp::connect(&server, s).await.map_err(anyhow::Error::msg)?;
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
    }
    Ok(0)
}
