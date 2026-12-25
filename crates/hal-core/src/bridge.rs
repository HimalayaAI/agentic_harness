//! The Claude Code bridge (findings/00 §10): run a turn on the `claude` CLI
//! instead of HAL's own loop, with HAL in charge of the parts that matter.
//!
//! * **Isolation.** `claude -p --bare` (no hooks, CLAUDE.md discovery,
//!   plugins or keychain), an empty `--strict-mcp-config`, explicit
//!   `--settings`, and a per-session `CLAUDE_CONFIG_DIR`: nothing a repo
//!   ships runs silently.
//! * **Routing.** `ANTHROPIC_BASE_URL` points at the HAL gateway and the
//!   key comes from `apiKeyHelper` = `hal token`, so budgets and the ledger
//!   apply. `--max-budget-usd` and `--max-turns` mirror HAL's limits.
//! * **Approvals.** Claude Code asks its host over the stream-json control
//!   protocol (`can_use_tool`); HAL's policy decides, and "ask" goes to the
//!   person through the normal approval card.
//! * **Mirroring.** The stream becomes HAL events (text, tools, usage,
//!   end) and every line is journaled as a child session, badged
//!   "mirrored: Claude Code".

use crate::events::{AgentEvent, ApprovalAnswer, EndReason, NoticeLevel, TurnFacts};
use hal_policy::{Call, Decision, Grant, Mode, Policy};
use hal_proto::{Effects, StreamDelta, Usage};
use hal_tools::ToolCtx;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct BridgeCfg {
    /// The `claude` executable.
    pub claude: PathBuf,
    /// Gateway URL (ANTHROPIC_BASE_URL); None = Claude Code's default.
    pub base_url: Option<String>,
    /// Command whose stdout is the API key (`hal token`).
    pub key_helper: Option<String>,
    pub model: String,
    pub max_turns: u32,
    /// Per-session Claude Code state (CLAUDE_CONFIG_DIR).
    pub config_dir: PathBuf,
}

pub struct ClaudeBridge {
    pub cfg: BridgeCfg,
    /// Claude Code's own session, resumed on the next turn.
    pub session: Option<String>,
}

/// How HAL's policy sees a Claude Code tool call.
pub fn call_for(tool: &str, input: &Value, ctx: &ToolCtx) -> Call {
    let s = |k: &str| input.get(k).and_then(|v| v.as_str());
    let path = s("file_path")
        .or(s("notebook_path"))
        .or(s("path"))
        .map(|p| ctx.resolve(p));
    let (effects, command) = match tool {
        "Read" | "Glob" | "Grep" | "LS" | "NotebookRead" | "TodoWrite" | "TodoRead" => {
            (Effects::Read, None)
        }
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => (Effects::Write, None),
        "Bash" => (Effects::External, s("command").map(str::to_string)),
        // WebFetch, WebSearch, mcp__*, Task, anything new: crosses the boundary.
        _ => (Effects::External, None),
    };
    let paths: Vec<PathBuf> = path.into_iter().collect();
    Call {
        tool: tool.to_string(),
        effects,
        in_workspace: paths.iter().all(|p| ctx.in_workspace(p)),
        paths,
        command,
        host: None,
        // Claude Code runs tools in its own process, outside HAL's sandbox.
        sandboxed: false,
    }
}

fn summary_for(tool: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(|v| v.as_str()).unwrap_or("");
    match tool {
        "Bash" => format!("bash: {}", s("command")),
        "Read" => format!("read {}", s("file_path")),
        "Write" => format!("write {}", s("file_path")),
        "Edit" | "MultiEdit" => format!("edit {}", s("file_path")),
        "Grep" => format!("grep {}", s("pattern")),
        "Glob" => format!("glob {}", s("pattern")),
        other => format!(
            "{other} {}",
            input.to_string().chars().take(80).collect::<String>()
        ),
    }
}

impl ClaudeBridge {
    pub fn new(cfg: BridgeCfg) -> Self {
        Self { cfg, session: None }
    }

    /// The command line for one turn.
    pub fn command(
        &self,
        workspace: &std::path::Path,
        budget_usd: Option<f64>,
    ) -> std::io::Result<tokio::process::Command> {
        std::fs::create_dir_all(&self.cfg.config_dir)?;
        let settings = self.cfg.config_dir.join("hal-settings.json");
        let mut s = json!({});
        if let Some(h) = &self.cfg.key_helper {
            s["apiKeyHelper"] = json!(h);
        }
        std::fs::write(&settings, serde_json::to_string_pretty(&s)?)?;
        let mcp = self.cfg.config_dir.join("hal-mcp.json");
        std::fs::write(&mcp, r#"{"mcpServers":{}}"#)?;
        let mut c = tokio::process::Command::new(&self.cfg.claude);
        c.arg("-p")
            .args([
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
            ])
            .arg("--verbose")
            .arg("--include-partial-messages")
            .arg("--bare")
            .arg("--settings")
            .arg(&settings)
            .arg("--strict-mcp-config")
            .arg("--mcp-config")
            .arg(&mcp)
            .args(["--permission-prompt-tool", "stdio"])
            .args(["--model", &self.cfg.model])
            .args(["--max-turns", &self.cfg.max_turns.to_string()]);
        if let Some(b) = budget_usd {
            c.args(["--max-budget-usd", &format!("{b:.2}")]);
        }
        if let Some(id) = &self.session {
            c.args(["--resume", id]);
        }
        c.current_dir(workspace)
            .env("CLAUDE_CONFIG_DIR", &self.cfg.config_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(u) = &self.cfg.base_url {
            c.env("ANTHROPIC_BASE_URL", u);
        }
        if self.cfg.key_helper.is_some() {
            // Through the gateway, the only key is HAL's (via apiKeyHelper).
            c.env_remove("ANTHROPIC_API_KEY");
        }
        Ok(c)
    }

    /// Run one turn on Claude Code. `journal` receives every stream line.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_turn(
        &mut self,
        input: &str,
        ctx: &ToolCtx,
        policy: &mut Policy,
        mode: Mode,
        budget_usd: Option<f64>,
        tx: &UnboundedSender<AgentEvent>,
        cancel: &CancellationToken,
        journal: &mut (dyn FnMut(&Value) + Send),
    ) -> (EndReason, Option<String>, f64) {
        let mut child = match self
            .command(&ctx.workspace, budget_usd)
            .and_then(|mut c| c.spawn())
        {
            Ok(c) => c,
            Err(e) => {
                return (
                    EndReason::Error,
                    Some(format!("can't start {}: {e}", self.cfg.claude.display())),
                    0.0,
                );
            }
        };
        // An Option: dropping it is what closes the pipe (shutdown alone
        // only flushes), and Claude Code exits on end of input.
        let mut stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout");
        let user = json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": input}]}});
        let first = match stdin.as_mut() {
            Some(s) => s.write_all(format!("{user}\n").as_bytes()).await,
            None => Err(std::io::Error::other("no stdin")),
        };
        if first.is_err() {
            return (
                EndReason::Error,
                Some("Claude Code closed its input".into()),
                0.0,
            );
        }
        let _ = tx.send(AgentEvent::Notice {
            level: NoticeLevel::Info,
            text: "mirrored: Claude Code (permissions decided by HAL)".into(),
        });
        let mut lines = BufReader::new(stdout).lines();
        let mut end: Option<(EndReason, Option<String>, f64)> = None;
        let mut names: std::collections::HashMap<String, String> = Default::default();
        loop {
            let line = tokio::select! {
                l = lines.next_line() => l,
                _ = cancel.cancelled() => {
                    let _ = child.kill().await;
                    return (EndReason::Interrupted, None, 0.0);
                }
            };
            let Ok(Some(line)) = line else { break };
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            journal(&v);
            match v["type"].as_str() {
                Some("system") if v["subtype"] == "init" => {
                    if let Some(id) = v["session_id"].as_str() {
                        self.session = Some(id.to_string());
                    }
                }
                Some("stream_event") => {
                    let e = &v["event"];
                    if e["type"] == "content_block_delta"
                        && e["delta"]["type"] == "text_delta"
                        && let Some(t) = e["delta"]["text"].as_str()
                    {
                        let _ = tx.send(AgentEvent::Delta(StreamDelta::Text {
                            text: t.to_string(),
                        }));
                    }
                }
                Some("assistant") => {
                    let mut text = String::new();
                    for b in v["message"]["content"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                    {
                        match b["type"].as_str() {
                            Some("text") => text.push_str(b["text"].as_str().unwrap_or("")),
                            Some("tool_use") => {
                                let id = b["id"].as_str().unwrap_or("").to_string();
                                let name = b["name"].as_str().unwrap_or("").to_string();
                                names.insert(id.clone(), name.clone());
                                let _ = tx.send(AgentEvent::ToolStarted {
                                    id,
                                    summary: summary_for(&name, &b["input"]),
                                    name,
                                });
                            }
                            _ => {}
                        }
                    }
                    if !text.is_empty() {
                        let _ = tx.send(AgentEvent::AssistantDone { text });
                    }
                }
                Some("user") => {
                    for b in v["message"]["content"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                    {
                        if b["type"] == "tool_result" {
                            let id = b["tool_use_id"].as_str().unwrap_or("").to_string();
                            let preview = match &b["content"] {
                                Value::String(s) => s.clone(),
                                Value::Array(a) => a
                                    .iter()
                                    .filter_map(|c| c["text"].as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                                _ => String::new(),
                            };
                            let _ = tx.send(AgentEvent::ToolFinished {
                                name: names.get(&id).cloned().unwrap_or_default(),
                                id,
                                is_error: b["is_error"] == true,
                                preview: preview.lines().take(6).collect::<Vec<_>>().join("\n"),
                                ms: 0,
                            });
                        }
                    }
                }
                Some("control_request") => {
                    let rid = v["request_id"].as_str().unwrap_or("").to_string();
                    let req = &v["request"];
                    let reply = if req["subtype"] == "can_use_tool" {
                        let tool = req["tool_name"].as_str().unwrap_or("");
                        let input = req["input"].clone();
                        let call = call_for(tool, &input, ctx);
                        let decision = match policy.decide(mode, &call) {
                            Decision::Allow => Ok(()),
                            Decision::Deny { reason } => Err(reason),
                            Decision::Ask { reason } => {
                                let grant = Grant::suggest(&call);
                                let (rtx, rrx) = tokio::sync::oneshot::channel();
                                let sent = tx.send(AgentEvent::ApprovalNeeded {
                                    id: rid.clone(),
                                    summary: summary_for(tool, &input),
                                    reason,
                                    detail: call.command.clone().unwrap_or_else(|| {
                                        serde_json::to_string_pretty(&input).unwrap_or_default()
                                    }),
                                    grant: grant.clone(),
                                    reply: rtx,
                                });
                                let ans = if sent.is_err() {
                                    ApprovalAnswer::Deny {
                                        note: Some("nobody to ask".into()),
                                    }
                                } else {
                                    tokio::select! {
                                        a = rrx => a.unwrap_or(ApprovalAnswer::Deny { note: None }),
                                        _ = cancel.cancelled() => ApprovalAnswer::Deny { note: Some("interrupted".into()) },
                                    }
                                };
                                match ans {
                                    ApprovalAnswer::Once => Ok(()),
                                    ApprovalAnswer::Session => {
                                        policy.grants.push(grant);
                                        Ok(())
                                    }
                                    ApprovalAnswer::Deny { note } => {
                                        Err(note.unwrap_or_else(|| "the user declined".into()))
                                    }
                                }
                            }
                        };
                        match decision {
                            Ok(()) => json!({"behavior": "allow", "updatedInput": input}),
                            Err(why) => {
                                json!({"behavior": "deny", "message": format!("HAL policy: {why}")})
                            }
                        }
                    } else {
                        // Requests HAL doesn't handle get an empty success.
                        json!({})
                    };
                    let resp = json!({"type": "control_response",
                        "response": {"subtype": "success", "request_id": rid, "response": reply}});
                    if let Some(s) = stdin.as_mut() {
                        let _ = s.write_all(format!("{resp}\n").as_bytes()).await;
                    }
                }
                Some("result") => {
                    let cost = v["total_cost_usd"].as_f64().unwrap_or(0.0);
                    if let Ok(u) = serde_json::from_value::<Usage>(v["usage"].clone()) {
                        let _ = tx.send(AgentEvent::Usage {
                            model: self.cfg.model.clone(),
                            usage: u,
                            cost_usd: cost,
                            session_cost_usd: cost,
                            context_tokens: 0,
                        });
                    }
                    let sub = v["subtype"].as_str().unwrap_or("");
                    let reason = match sub {
                        "success" if v["is_error"] != true => EndReason::Done,
                        "error_max_turns" => EndReason::MaxIterations,
                        "error_max_budget_usd" => EndReason::BudgetExhausted,
                        _ => EndReason::Error,
                    };
                    let detail = (reason != EndReason::Done).then(|| {
                        v["result"]
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| sub.to_string())
                    });
                    end = Some((reason, detail, cost));
                    // The turn is over: close input so the process exits.
                    drop(stdin.take());
                }
                _ => {}
            }
        }
        let _ = child.wait().await;
        let (reason, detail, cost) = end.unwrap_or((
            EndReason::Error,
            Some("Claude Code ended without a result".into()),
            0.0,
        ));
        let _ = tx.send(AgentEvent::TurnEnded {
            reason,
            detail: detail.clone(),
            facts: TurnFacts::default(),
        });
        (reason, detail, cost)
    }
}
