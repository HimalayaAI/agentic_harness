//! `hal -p "…"`: one turn without the TUI. Assistant text goes to stdout,
//! progress to stderr, so `hal -p … > out.md` captures just the answer.
//! `--json` prints one event per line on stdout for scripts and runners.

use crate::RunArgs;
use anyhow::Result;
use hal_core::{Agent, AgentEvent, ApprovalAnswer, EndReason, NoticeLevel};
use hal_proto::StreamDelta;
use serde_json::json;
use std::io::Write;
use tokio_util::sync::CancellationToken;

pub struct Outcome {
    pub reason: EndReason,
    pub detail: Option<String>,
    pub tool_calls: u32,
    pub tool_errors: u32,
    pub final_text: String,
    pub facts: hal_core::TurnFacts,
}

/// Drive one turn, rendering events. Shared by `-p` and the eval runner.
pub async fn drive(
    agent: &mut Agent,
    prompt: &str,
    json_out: bool,
    quiet: bool,
    auto_approve: bool,
) -> Outcome {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let sig = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            c2.cancel();
        }
    });
    let printer = tokio::spawn(async move {
        let mut out = Outcome {
            reason: EndReason::Error,
            detail: None,
            tool_calls: 0,
            tool_errors: 0,
            final_text: String::new(),
            facts: Default::default(),
        };
        let mut last_text = String::new();
        let mut cost = 0.0;
        let mut cache_hit = 0.0;
        let stdout = std::io::stdout();
        while let Some(ev) = rx.recv().await {
            if json_out && let Some(v) = event_json(&ev) {
                let _ = writeln!(stdout.lock(), "{v}");
            }
            match ev {
                AgentEvent::Delta(StreamDelta::Text { text }) => {
                    last_text.push_str(&text);
                    if !json_out && !quiet {
                        let mut s = stdout.lock();
                        let _ = s.write_all(text.as_bytes());
                        let _ = s.flush();
                    }
                }
                AgentEvent::Delta(StreamDelta::Retrying {
                    attempt,
                    wait_ms,
                    reason,
                }) if !quiet && !json_out => {
                    eprintln!("\n  ↻ retry {attempt} in {wait_ms}ms: {reason}");
                }
                AgentEvent::Delta(StreamDelta::Info { text }) if !quiet && !json_out => {
                    eprintln!("note: {text}");
                }
                AgentEvent::AssistantDone { text } => {
                    if !text.is_empty() {
                        out.final_text = text;
                    }
                    if !json_out && !quiet && !last_text.is_empty() && !last_text.ends_with('\n') {
                        println!();
                    }
                    last_text.clear();
                }
                AgentEvent::ToolStarted { summary, .. } => {
                    out.tool_calls += 1;
                    if !json_out && !quiet {
                        eprintln!("● {summary}");
                    }
                }
                AgentEvent::ToolFinished {
                    is_error,
                    preview,
                    ms,
                    ..
                } => {
                    out.tool_errors += is_error as u32;
                    if !json_out && !quiet {
                        let first = preview
                            .lines()
                            .find(|l| !l.trim().is_empty())
                            .unwrap_or("")
                            .chars()
                            .take(100)
                            .collect::<String>();
                        eprintln!("  ⎿ {} {ms}ms  {first}", if is_error { "✗" } else { "✓" });
                    }
                }
                AgentEvent::ApprovalNeeded {
                    summary,
                    reason,
                    reply,
                    ..
                } => {
                    let a = if auto_approve {
                        ApprovalAnswer::Once
                    } else {
                        ApprovalAnswer::Deny {
                            note: Some("headless run".into()),
                        }
                    };
                    if !json_out && !quiet {
                        eprintln!(
                            "  ? {summary} ({reason}) → {}",
                            if auto_approve {
                                "approved (--yes)"
                            } else {
                                "denied"
                            }
                        );
                    }
                    let _ = reply.send(a);
                }
                AgentEvent::HelpersStarted { helpers, .. } if !quiet && !json_out => {
                    for (i, h) in helpers.iter().enumerate() {
                        let owns = if h.files.is_empty() {
                            "reads only".to_string()
                        } else {
                            format!("owns {}", h.files.join(", "))
                        };
                        let on = h.model.as_ref().map(|m| format!(" on {m}"));
                        eprintln!(
                            "  ⑂ s{} {} ({owns}){}",
                            i + 1,
                            h.label,
                            on.unwrap_or_default()
                        );
                    }
                }
                AgentEvent::HelperProgress {
                    index, activity, ..
                } if !quiet && !json_out => {
                    let a: String = activity.chars().take(100).collect();
                    eprintln!("    s{} · {a}", index + 1);
                }
                AgentEvent::HelperUsage {
                    session_cost_usd, ..
                } => cost = session_cost_usd,
                AgentEvent::Notice { level, text } if !quiet && !json_out => {
                    let tag = match level {
                        NoticeLevel::Info => "info",
                        NoticeLevel::Warn => "warning",
                        NoticeLevel::Error => "error",
                    };
                    eprintln!("{tag}: {text}");
                }
                // Unattended runs never get here (the agent only asks when a
                // person can answer), but if one does, it stays local.
                AgentEvent::EscalationNeeded { reply, .. } => {
                    let _ = reply.send(hal_core::routing::EscalationAnswer::Keep);
                }
                AgentEvent::LaneChanged { model, reason, .. } if !quiet && !json_out => {
                    eprintln!("info: now on {model}: {reason}");
                }
                AgentEvent::EscalationSuggested { reason } if !quiet && !json_out => {
                    eprintln!(
                        "warning: {reason}. Re-run with --backend anthropic to hand this task to Claude."
                    );
                }
                AgentEvent::Usage {
                    session_cost_usd,
                    usage,
                    ..
                } => {
                    cost = session_cost_usd;
                    cache_hit = usage.cache_hit_rate();
                }
                AgentEvent::TurnEnded {
                    reason,
                    detail,
                    facts,
                } => {
                    out.reason = reason;
                    out.detail = detail.clone();
                    if !json_out
                        && !quiet
                        && let Some(f) = facts.summary()
                    {
                        eprintln!("[facts: {f}]");
                    }
                    out.facts = facts;
                    if !json_out && !quiet {
                        eprintln!(
                            "[{reason:?}{} · {} tool calls · ${cost:.4} · cache {:.0}%]",
                            detail.map(|d| format!(": {d}")).unwrap_or_default(),
                            out.tool_calls,
                            cache_hit * 100.0
                        );
                    }
                    break;
                }
                _ => {}
            }
        }
        out
    });
    agent.run_turn(prompt, &tx, &cancel).await;
    drop(tx);
    sig.abort();
    printer.await.unwrap_or(Outcome {
        reason: EndReason::Error,
        detail: Some("printer failed".into()),
        tool_calls: 0,
        tool_errors: 0,
        final_text: String::new(),
        facts: Default::default(),
    })
}

pub async fn run(mut agent: Agent, prompt: &str, args: &RunArgs) -> Result<i32> {
    if !args.json {
        for n in &agent.notes {
            eprintln!("warning: {n}");
        }
    }
    let o = drive(&mut agent, prompt, args.json, false, args.yes).await;
    if let (Some(id), false) = (agent.session_id(), args.json) {
        eprintln!("session {id} · resume with: hal --resume");
    }
    if o.reason == EndReason::NeedsInput && !args.json {
        eprintln!(
            "needs input: {}\nanswer with: hal --resume -p \"<your answer>\"",
            o.detail.as_deref().unwrap_or("")
        );
    }
    Ok(match o.reason {
        EndReason::Done => 0,
        EndReason::Interrupted => 130,
        EndReason::Error => 1,
        EndReason::NeedsInput => 3,
        _ => 2,
    })
}

pub fn event_json(ev: &AgentEvent) -> Option<serde_json::Value> {
    Some(match ev {
        AgentEvent::Delta(d) => json!({"type": "delta", "delta": d}),
        AgentEvent::AssistantDone { text } => json!({"type": "assistant", "text": text}),
        AgentEvent::ToolStarted { id, name, summary } => {
            json!({"type": "tool_started", "id": id, "name": name, "summary": summary})
        }
        AgentEvent::ToolFinished {
            id,
            name,
            is_error,
            preview,
            ms,
        } => {
            json!({"type": "tool_finished", "id": id, "name": name, "is_error": is_error, "preview": preview, "ms": ms})
        }
        AgentEvent::ApprovalNeeded {
            id,
            summary,
            reason,
            ..
        } => json!({"type": "approval", "id": id, "summary": summary, "reason": reason}),
        AgentEvent::Usage {
            model,
            usage,
            cost_usd,
            session_cost_usd,
            context_tokens,
        } => json!({
            "type": "usage", "model": model, "usage": usage, "cost_usd": cost_usd,
            "session_cost_usd": session_cost_usd, "context_tokens": context_tokens}),
        AgentEvent::Todos(t) => {
            json!({"type": "todos", "items": t.iter().map(|i| json!({"content": i.content, "status": i.status})).collect::<Vec<_>>()})
        }
        AgentEvent::Notice { level, text } => {
            json!({"type": "notice", "level": format!("{level:?}").to_lowercase(), "text": text})
        }
        AgentEvent::EscalationSuggested { reason } => {
            json!({"type": "escalation_suggested", "reason": reason})
        }
        AgentEvent::EscalationNeeded { offer, .. } => {
            json!({"type": "escalation_needed", "reason": offer.reason, "to_model": offer.to_model, "est_usd": offer.est_usd})
        }
        AgentEvent::LaneChanged {
            lane,
            model,
            reason,
        } => {
            json!({"type": "lane_changed", "lane": format!("{lane:?}").to_lowercase(), "model": model, "reason": reason})
        }
        AgentEvent::HelpersStarted {
            id,
            helpers,
            parallel,
            ..
        } => json!({"type": "helpers_started", "id": id, "parallel": parallel,
            "helpers": helpers.iter().map(|h| json!({"label": h.label, "task": h.task, "files": h.files, "model": h.model})).collect::<Vec<_>>()}),
        AgentEvent::HelperProgress {
            id,
            index,
            steps,
            tool,
            activity,
        } => {
            json!({"type": "helper_progress", "id": id, "index": index, "steps": steps, "tool": tool, "activity": activity})
        }
        AgentEvent::HelperUsage {
            id,
            index,
            model,
            cost_usd,
            tokens,
            session_cost_usd,
        } => json!({"type": "helper_usage", "id": id, "index": index, "model": model,
            "cost_usd": cost_usd, "tokens": tokens, "session_cost_usd": session_cost_usd}),
        AgentEvent::HelpersFinished { id, results, ms } => {
            json!({"type": "helpers_finished", "id": id, "ms": ms,
            "results": results.iter().map(|r| json!({"label": r.label, "reason": format!("{:?}", r.reason),
                "steps": r.steps, "changed": r.changed, "cost_usd": r.cost_usd,
                "tokens": r.tokens, "model": r.model, "stopped": r.stopped})).collect::<Vec<_>>()})
        }
        AgentEvent::TurnEnded {
            reason,
            detail,
            facts,
        } => {
            json!({"type": "end", "reason": format!("{reason:?}"), "detail": detail, "facts": facts})
        }
    })
}
