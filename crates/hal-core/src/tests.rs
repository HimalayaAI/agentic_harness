//! Agent loop tests against a scripted provider.

use crate::*;
use hal_policy::{Mode, Policy};
use hal_proto::{Block, KnownBlock, Role};
use hal_providers::ProviderKind;
use hal_providers::anthropic::INVALID_JSON_KEY;
use hal_providers::mock::{Scripted, turn};
use hal_sandbox::SandboxConfig;
use hal_tools::{Registry, ToolCtx};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Harness {
    _dir: tempfile::TempDir,
    agent: Agent,
    provider: Arc<Scripted>,
}

fn harness(script: Scripted, mode: Mode) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().canonicalize().unwrap();
    std::fs::write(ws.join("a.txt"), "alpha\n").unwrap();
    std::fs::write(ws.join("b.txt"), "beta\n").unwrap();
    let ctx = ToolCtx::new(&ws, ws.join(".hal/out"), SandboxConfig::disabled(&ws));
    let provider = Arc::new(script);
    let log = SessionLog::create(
        &ws.join(".sessions"),
        Record::Meta {
            session_id: String::new(),
            workspace: ws.display().to_string(),
            model: "m".into(),
            provider: "p".into(),
            created: "t".into(),
            hal_version: "0".into(),
        },
    )
    .unwrap();
    let agent = Agent::new(
        provider.clone(),
        Registry::builtin(),
        ctx,
        Policy::default(),
        AgentConfig::new("claude-opus-5-5"),
        Some(log),
        vec![],
    );
    agent.mode.set(mode);
    Harness {
        _dir: dir,
        agent,
        provider,
    }
}

/// Drive a turn, answering approvals with `answer`.
async fn drive(h: &mut Harness, input: &str, answer: ApprovalAnswer) -> (EndReason, Vec<String>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cancel = CancellationToken::new();
    let answer2 = answer.clone();
    let collector = tokio::spawn(async move {
        let mut seen = Vec::new();
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentEvent::ApprovalNeeded { summary, reply, .. } => {
                    seen.push(format!("approval:{summary}"));
                    let _ = reply.send(answer2.clone());
                }
                AgentEvent::ToolStarted { name, .. } => seen.push(format!("start:{name}")),
                AgentEvent::EscalationSuggested { .. } => seen.push("escalate".into()),
                AgentEvent::Notice { text, .. } => seen.push(format!("notice:{text}")),
                AgentEvent::TurnEnded { reason, .. } => {
                    seen.push(format!("end:{reason:?}"));
                    break;
                }
                _ => {}
            }
        }
        seen
    });
    let r = h.agent.run_turn(input, &tx, &cancel).await;
    drop(tx);
    (r, collector.await.unwrap())
}

fn tool_results(m: &hal_proto::Message) -> Vec<(String, String, bool)> {
    m.content
        .iter()
        .filter_map(|b| match b {
            Block::Known(KnownBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            }) => Some((tool_use_id.clone(), content.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn parallel_reads_answered_in_one_message_in_order() {
    let script = Scripted::new(vec![
        turn(
            "",
            &[
                ("read_file", json!({"path":"a.txt"})),
                ("read_file", json!({"path":"b.txt"})),
                ("grep", json!({"pattern":"alpha"})),
            ],
        ),
        turn("done", &[]),
    ]);
    let mut h = harness(script, Mode::Ask);
    let (r, _) = drive(&mut h, "read both", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Done);
    let msgs = &h.agent.messages;
    assert_eq!(msgs.len(), 4); // user, assistant, user(results), assistant
    let res = tool_results(&msgs[2]);
    assert_eq!(res.len(), 3);
    assert!(res[0].0.contains("read_file") && res[0].1.contains("alpha"));
    assert!(res[1].1.contains("beta"));
    assert!(res[2].1.contains("a.txt:1"));
    // Results come before any text in that message.
    assert!(matches!(
        msgs[2].content[0],
        Block::Known(KnownBlock::ToolResult { .. })
    ));
    // First user message carries the env snapshot; the request has the cache layout.
    assert!(msgs[0].content[0].as_text().unwrap().starts_with("<env>"));
    let reqs = h.provider.requests.lock().unwrap();
    assert!(reqs[0].auto_cache);
    assert!(reqs[0].system.last().unwrap().cache.is_some());
    // Tools are identical across requests (frozen prefix).
    assert_eq!(reqs[0].tools, reqs[1].tools);
}

#[tokio::test]
async fn ask_mode_edit_requires_approval_and_decline_is_not_error() {
    let script = Scripted::new(vec![
        turn("", &[("read_file", json!({"path":"a.txt"}))]),
        turn(
            "",
            &[(
                "edit_file",
                json!({"path":"a.txt","old_string":"alpha","new_string":"omega"}),
            )],
        ),
        turn("ok", &[]),
    ]);
    let mut h = harness(script, Mode::Ask);
    let (_, seen) = drive(
        &mut h,
        "edit",
        ApprovalAnswer::Deny {
            note: Some("not now".into()),
        },
    )
    .await;
    assert!(
        seen.iter().any(|s| s.starts_with("approval:edit a.txt")),
        "{seen:?}"
    );
    let res = tool_results(&h.agent.messages[4]);
    assert!(res[0].1.starts_with("USER_DECLINED") && !res[0].2);
    assert_eq!(
        std::fs::read_to_string(h.agent.ctx.workspace.join("a.txt")).unwrap(),
        "alpha\n"
    );
}

#[tokio::test]
async fn session_grant_skips_later_prompts() {
    let script = Scripted::new(vec![
        turn("", &[("read_file", json!({"path":"a.txt"}))]),
        turn(
            "",
            &[(
                "edit_file",
                json!({"path":"a.txt","old_string":"alpha","new_string":"omega"}),
            )],
        ),
        turn(
            "",
            &[(
                "edit_file",
                json!({"path":"a.txt","old_string":"omega","new_string":"gamma"}),
            )],
        ),
        turn("ok", &[]),
    ]);
    let mut h = harness(script, Mode::Ask);
    let (_, seen) = drive(&mut h, "edit twice", ApprovalAnswer::Session).await;
    assert_eq!(
        seen.iter().filter(|s| s.starts_with("approval:")).count(),
        1,
        "{seen:?}"
    );
    assert_eq!(
        std::fs::read_to_string(h.agent.ctx.workspace.join("a.txt")).unwrap(),
        "gamma\n"
    );
}

#[tokio::test]
async fn malformed_calls_get_errors_and_local_escalation() {
    let script = Scripted::new(vec![
        turn(
            "",
            &[("read_file", json!({ INVALID_JSON_KEY: "{\"path\": " }))],
        ),
        turn("", &[("no_such_tool", json!({}))]),
        turn("giving up", &[]),
    ])
    .with_kind(ProviderKind::OpenAiCompat);
    let mut h = harness(script, Mode::Ask);
    let (_, seen) = drive(&mut h, "go", ApprovalAnswer::Once).await;
    let r1 = tool_results(&h.agent.messages[2]);
    assert!(r1[0].1.starts_with("INVALID_JSON") && r1[0].2);
    let r2 = tool_results(&h.agent.messages[4]);
    assert!(r2[0].1.starts_with("UNKNOWN_TOOL"));
    assert!(seen.contains(&"escalate".to_string()), "{seen:?}");
}

#[tokio::test]
async fn plan_mode_denies_writes_and_loop_is_flagged() {
    let same = || turn("", &[("bash", json!({"command":"ls"}))]);
    let script = Scripted::new(vec![
        turn(
            "",
            &[("write_file", json!({"path":"new.txt","content":"x"}))],
        ),
        same(),
        same(),
        same(),
        turn("ok", &[]),
    ]);
    let mut h = harness(script, Mode::Plan);
    drive(&mut h, "plan", ApprovalAnswer::Once).await;
    let r = tool_results(&h.agent.messages[2]);
    assert!(r[0].1.starts_with("PERMISSION_DENIED"));
    assert!(!h.agent.ctx.workspace.join("new.txt").exists());
    let last_results = &h.agent.messages[8];
    assert!(last_results.content.iter().any(|b| {
        b.as_text()
            .is_some_and(|t| t.contains("identical arguments"))
    }));
}

#[tokio::test]
async fn refusal_drops_partial_and_next_turn_still_valid() {
    let mut refused = turn("partial", &[("bash", json!({"command":"ls"}))]);
    refused.stop_reason = hal_proto::StopReason::Refusal;
    refused.refusal_category = Some("cyber".into());
    let script = Scripted::new(vec![refused, turn("fine", &[])]);
    let mut h = harness(script, Mode::Ask);
    let (r, _) = drive(&mut h, "q1", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Refusal);
    assert_eq!(h.agent.messages.len(), 1);
    let (r, _) = drive(&mut h, "q2", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Done);
    // q1 and q2 merged into one user message: roles still alternate.
    assert_eq!(h.agent.messages[0].role, Role::User);
    assert_eq!(h.agent.messages[1].role, Role::Assistant);
    // The session log replays to the same transcript.
    let replay = SessionLog::read_messages(h.agent.session_path().unwrap()).unwrap();
    assert_eq!(
        replay.iter().filter(|m| m.role == Role::Assistant).count(),
        1
    );
}

#[tokio::test]
async fn budget_stops_before_next_call() {
    let script = Scripted::new(vec![
        turn("", &[("read_file", json!({"path":"a.txt"}))]),
        turn("never", &[]),
    ]);
    let mut h = harness(script, Mode::Ask);
    h.agent.cfg.budget_usd = Some(0.0001);
    let (r, _) = drive(&mut h, "go", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::BudgetExhausted);
    assert_eq!(h.provider.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn unverified_edit_gets_one_reminder_before_done() {
    let script = Scripted::new(vec![
        turn(
            "",
            &[("write_file", json!({"path":"c.py","content":"print(1)\n"}))],
        ),
        turn("Done, and the tests pass.", &[]),
        turn("", &[("bash", json!({"command":"python3 c.py"}))]),
        turn("Verified.", &[]),
    ]);
    let mut h = harness(script, Mode::Auto);
    let (r, _) = drive(&mut h, "create c.py", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Done);
    let reminder = h.agent.messages.iter().find_map(|m| {
        m.content
            .iter()
            .filter_map(|b| b.as_text())
            .find(|t| t.contains("have not run anything since"))
            .map(str::to_owned)
    });
    assert!(reminder.is_some_and(|t| t.contains("c.py")));
    assert_eq!(h.provider.requests.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn test_gate_sends_failures_back_until_tests_pass() {
    if !hal_sandbox::available() {
        eprintln!("bwrap unavailable; skipping");
        return;
    }
    let script = Scripted::new(vec![
        turn(
            "",
            &[(
                "write_file",
                json!({"path":"c.py","content":"raise SystemExit('boom')\n"}),
            )],
        ),
        turn("Done, tests pass.", &[]),
        turn(
            "",
            &[(
                "edit_file",
                json!({"path":"c.py","old_string":"raise SystemExit('boom')","new_string":"print('ok')"}),
            )],
        ),
        turn("Fixed.", &[]),
    ]);
    let mut h = harness(script, Mode::Auto);
    let ws = h.agent.ctx.workspace.clone();
    h.agent.ctx.sandbox = SandboxConfig::new(&ws);
    h.agent.cfg.test_cmd = Some("python3 c.py".into());
    let (r, seen) = drive(&mut h, "make c.py run", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Done);
    let gate_msgs: Vec<String> = h
        .agent
        .messages
        .iter()
        .flat_map(|m| {
            m.content
                .iter()
                .filter_map(|b| b.as_text())
                .map(str::to_owned)
        })
        .filter(|t| t.contains("HAL ran the project's tests"))
        .collect();
    assert_eq!(gate_msgs.len(), 1, "one failure sent back");
    assert!(gate_msgs[0].contains("boom"), "{}", gate_msgs[0]);
    // Two gate runs (fail, then pass), and no extra model call after the pass.
    assert_eq!(
        seen.iter().filter(|s| *s == "start:bash").count(),
        2,
        "{seen:?}"
    );
    assert_eq!(h.provider.requests.lock().unwrap().len(), 4);
}

fn texts(h: &Harness) -> Vec<String> {
    h.agent
        .messages
        .iter()
        .flat_map(|m| {
            m.content
                .iter()
                .filter_map(|b| b.as_text())
                .map(str::to_owned)
        })
        .collect()
}

#[tokio::test]
async fn repo_rules_send_violations_back_before_any_command_runs() {
    // Correct once, lint forever: a rule from .hal/rules.toml catches the
    // added line in-process, so nothing else runs until it's fixed.
    let script = Scripted::new(vec![
        turn(
            "",
            &[(
                "write_file",
                json!({"path":"a.py","content":"x = 1  # TODO later\n"}),
            )],
        ),
        turn("Done.", &[]),
        turn(
            "",
            &[(
                "edit_file",
                json!({"path":"a.py","old_string":"x = 1  # TODO later","new_string":"x = 1"}),
            )],
        ),
        turn("Fixed.", &[]),
    ]);
    let mut h = harness(script, Mode::Auto);
    let ws = h.agent.ctx.workspace.clone();
    std::fs::create_dir_all(ws.join(".hal")).unwrap();
    std::fs::write(
        ws.join(".hal/rules.toml"),
        "[[rule]]\nid = \"no-todo\"\nmessage = \"open an issue instead of leaving TODOs\"\npattern = 'TODO'\n",
    )
    .unwrap();
    h.agent.cfg.verify = Some(Arc::new(hal_tools::verify::Pipeline::load(&ws, None)));
    let (r, seen) = drive(&mut h, "set x", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Done);
    let back: Vec<String> = texts(&h)
        .into_iter()
        .filter(|t| t.contains("repo rules fail"))
        .collect();
    assert_eq!(back.len(), 1, "{seen:?}");
    assert!(
        back[0].contains("a.py:1  [no-todo] open an issue"),
        "{}",
        back[0]
    );
    assert!(
        !seen.iter().any(|s| s == "start:bash"),
        "no command layer: {seen:?}"
    );
    assert!(
        seen.iter().any(|s| s == "notice:verified: rules"),
        "{seen:?}"
    );
}

#[tokio::test]
async fn pyramid_stops_at_the_cheapest_failing_layer_and_ends_unverified_when_out_of_attempts() {
    if !hal_sandbox::available() {
        eprintln!("bwrap unavailable; skipping");
        return;
    }
    let script = Scripted::new(vec![
        turn(
            "",
            &[("write_file", json!({"path":"c.py","content":"print(1)\n"}))],
        ),
        turn("Done.", &[]),
        turn("I can't make the linter pass.", &[]),
    ]);
    let mut h = harness(script, Mode::Auto);
    let ws = h.agent.ctx.workspace.clone();
    h.agent.ctx.sandbox = SandboxConfig::new(&ws);
    h.agent.cfg.verify = Some(Arc::new(hal_tools::verify::Pipeline {
        static_: vec!["python3 -c \"import sys; sys.exit('lint: style')\"".into()],
        tests: vec!["python3 c.py".into()],
        max_attempts: 1,
        ..Default::default()
    }));
    let (r, seen) = drive(&mut h, "make c.py", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Done);
    // Static analysis failed, so the (costlier) tests never ran.
    assert_eq!(
        seen.iter().filter(|s| *s == "start:bash").count(),
        1,
        "{seen:?}"
    );
    assert!(
        texts(&h)
            .iter()
            .any(|t| t.contains("static analysis fails") && t.contains("lint: style"))
    );
    assert!(
        seen.iter()
            .any(|s| s
                .starts_with("notice:Not verified: static analysis still fails after 1 attempt")),
        "{seen:?}"
    );
}

#[tokio::test]
async fn feature_proofs_run_only_for_features_a_change_touches() {
    if !hal_sandbox::available() {
        eprintln!("bwrap unavailable; skipping");
        return;
    }
    let script = Scripted::new(vec![
        turn(
            "",
            &[(
                "write_file",
                json!({"path":"login.py","content":"ok = True\n"}),
            )],
        ),
        turn("Done.", &[]),
    ]);
    let mut h = harness(script, Mode::Auto);
    let ws = h.agent.ctx.workspace.clone();
    h.agent.ctx.sandbox = SandboxConfig::new(&ws);
    let feature = |name: &str, path: &str, proof: &str| hal_tools::verify::Feature {
        name: name.into(),
        how: String::new(),
        paths: vec![path.into()],
        proof: proof.into(),
    };
    h.agent.cfg.verify = Some(Arc::new(hal_tools::verify::Pipeline {
        features: vec![
            feature(
                "login",
                "login.py",
                "python3 -c \"import login; assert login.ok\"",
            ),
            feature("billing", "billing/**", "false"),
        ],
        max_attempts: 2,
        ..Default::default()
    }));
    let (r, seen) = drive(&mut h, "add login", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Done);
    assert_eq!(
        seen.iter().filter(|s| *s == "start:bash").count(),
        1,
        "{seen:?}"
    );
    assert!(
        seen.iter().any(|s| s == "notice:verified: feature login"),
        "{seen:?}"
    );
}

#[tokio::test]
async fn test_gate_skips_when_model_already_ran_it() {
    if !hal_sandbox::available() {
        return;
    }
    let script = Scripted::new(vec![
        turn(
            "",
            &[("write_file", json!({"path":"c.py","content":"print(1)\n"}))],
        ),
        turn("", &[("bash", json!({"command":"python3 c.py"}))]),
        turn("Done.", &[]),
    ]);
    let mut h = harness(script, Mode::Auto);
    let ws = h.agent.ctx.workspace.clone();
    h.agent.ctx.sandbox = SandboxConfig::new(&ws);
    h.agent.cfg.test_cmd = Some("python3 c.py".into());
    let (_, seen) = drive(&mut h, "make c.py", ApprovalAnswer::Once).await;
    assert_eq!(
        seen.iter().filter(|s| *s == "start:bash").count(),
        1,
        "{seen:?}"
    );
}

#[tokio::test]
async fn unattended_question_ends_as_needs_input_after_two_replies() {
    let ask = "I couldn't find the billing config.\n\nWhich file holds the billing settings?";
    let script = Scripted::new(vec![turn(ask, &[]), turn(ask, &[]), turn(ask, &[])]);
    let mut h = harness(script, Mode::Auto);
    h.agent.cfg.interactive = false;
    let (r, seen) = drive(&mut h, "what port does billing use?", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::NeedsInput, "{seen:?}");
    assert_eq!(h.provider.requests.lock().unwrap().len(), 3);
    let replies = h
        .agent
        .messages
        .iter()
        .flat_map(|m| m.content.iter().filter_map(|b| b.as_text()))
        .filter(|t| t.contains("No one is available to answer"))
        .count();
    assert_eq!(replies, 2);
}

#[tokio::test]
async fn spend_limit_is_a_graceful_budget_pause() {
    let script = Scripted::new(vec![]);
    script.push_err(hal_providers::ProviderError::new(
        hal_providers::ErrorKind::SpendLimit,
        "HAL spend_limit reached for user a@lab: $5.00 of $5.00 used this month.",
    ));
    let mut h = harness(script, Mode::Auto);
    let (r, _) = drive(&mut h, "hi", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::BudgetExhausted);
    // The user's message stays in the transcript, so the turn can resume.
    assert_eq!(h.agent.messages.len(), 1);
}

// ------------------------------------------------------- hybrid routing (§6)

/// Drive a turn, answering "route up to Claude?" with `answer`.
async fn drive_route(
    h: &mut Harness,
    input: &str,
    answer: routing::EscalationAnswer,
) -> (EndReason, Vec<String>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cancel = CancellationToken::new();
    let collector = tokio::spawn(async move {
        let mut seen = Vec::new();
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentEvent::EscalationNeeded { offer, reply } => {
                    seen.push(format!("offer:{}", offer.reason));
                    seen.push(format!("leaves:{}", offer.leaves.len()));
                    let _ = reply.send(answer);
                }
                AgentEvent::LaneChanged { model, .. } => seen.push(format!("lane:{model}")),
                AgentEvent::TurnEnded { reason, .. } => {
                    seen.push(format!("end:{reason:?}"));
                    break;
                }
                _ => {}
            }
        }
        seen
    });
    let r = h.agent.run_turn(input, &tx, &cancel).await;
    drop(tx);
    (r, collector.await.unwrap())
}

fn local_with_claude(claude: Arc<Scripted>) -> Harness {
    let local = Scripted::new(vec![
        turn(
            "Looking at a.txt.",
            &[("read_file", json!({ INVALID_JSON_KEY: "{\"path\": " }))],
        ),
        turn("", &[("no_such_tool", json!({}))]),
        turn("local gives up", &[]),
        turn("still nothing", &[]),
        turn("ok", &[]),
        turn("ok", &[]),
    ])
    .with_kind(ProviderKind::OpenAiCompat);
    let mut h = harness(local, Mode::Ask);
    h.agent.cfg.model = "qwen3:8b".into();
    h.agent.lane = routing::Lane::Local;
    h.agent.set_route(routing::RouteCfg {
        claude: routing::ClaudeLane {
            provider: claude,
            model: "claude-opus-5-5".into(),
            effort: None,
        },
        auto: false,
        routine_local: false,
    });
    h
}

#[tokio::test]
async fn struggling_local_lane_hands_off_to_claude_with_a_brief() {
    let claude = Arc::new(Scripted::new(vec![
        turn("Fixed it on Claude.", &[]),
        turn("Done.", &[]),
    ]));
    let mut h = local_with_claude(claude.clone());
    let (r, seen) = drive_route(
        &mut h,
        "fix the alpha file",
        routing::EscalationAnswer::Once,
    )
    .await;
    assert_eq!(r, EndReason::Done);
    assert!(
        seen.iter()
            .any(|s| s.starts_with("offer:the local model made 2 malformed")),
        "{seen:?}"
    );
    assert!(
        seen.contains(&"lane:claude-opus-5-5".to_string()),
        "{seen:?}"
    );
    assert_eq!(h.agent.lane, routing::Lane::Claude);
    // Claude got a fresh conversation: the brief, not the local transcript.
    let reqs = claude.requests.lock().unwrap();
    let first = serde_json::to_string(&reqs[0].messages).unwrap();
    assert!(first.contains("<handoff"), "{first}");
    assert!(first.contains("fix the alpha file"));
    assert!(
        !first.contains("\"tool_result\""),
        "raw local tool results stay behind"
    );
    assert!(
        first.contains("Attempts that failed"),
        "the brief summarizes them"
    );
    assert_eq!(reqs[0].messages.len(), 1);
    drop(reqs);
    // The log records the decision, and a resume starts from the brief.
    let path = h.agent.session_path().unwrap().to_path_buf();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"type\":\"route\"") && raw.contains("accepted_once"));
    assert!(raw.contains("malformed_calls"));
    let msgs = SessionLog::read_messages(&path).unwrap();
    assert!(
        serde_json::to_string(&msgs[0])
            .unwrap()
            .contains("<handoff")
    );
    assert!(
        !serde_json::to_string(&msgs[0])
            .unwrap()
            .contains("\"tool_result\"")
    );
}

#[tokio::test]
async fn keeping_it_local_stays_local_and_the_next_task_starts_local() {
    let claude = Arc::new(Scripted::new(vec![]));
    let mut h = local_with_claude(claude.clone());
    let (r, seen) = drive_route(
        &mut h,
        "fix the alpha file",
        routing::EscalationAnswer::Keep,
    )
    .await;
    assert_eq!(r, EndReason::Done);
    assert!(seen.iter().any(|s| s.starts_with("offer:")));
    assert!(!seen.iter().any(|s| s.starts_with("lane:")));
    assert_eq!(h.agent.lane, routing::Lane::Local);
    assert!(
        claude.requests.lock().unwrap().is_empty(),
        "nothing left the machine"
    );
    let raw = std::fs::read_to_string(h.agent.session_path().unwrap()).unwrap();
    assert!(raw.contains("kept_local"));
}

#[tokio::test]
async fn hard_task_asks_before_the_first_local_step() {
    let claude = Arc::new(Scripted::new(vec![
        turn("Refactored.", &[]),
        turn("Done.", &[]),
    ]));
    let mut h = local_with_claude(claude.clone());
    let (r, seen) = drive_route(
        &mut h,
        "refactor the parser into its own module",
        routing::EscalationAnswer::Once,
    )
    .await;
    assert_eq!(r, EndReason::Done);
    assert!(
        seen[0].starts_with("offer:this looks like a hard task (multi-file change)"),
        "{seen:?}"
    );
    // Local never ran a step for it.
    assert!(h.provider.requests.lock().unwrap().is_empty());
    assert!(!claude.requests.lock().unwrap().is_empty());
    // The next, trivial task goes back to the local lane.
    let (_, seen) = drive_route(&mut h, "explain a.txt", routing::EscalationAnswer::Keep).await;
    assert!(seen.iter().any(|s| s == "lane:qwen3:8b"), "{seen:?}");
}

// ------------------------------------------------------------ guests (§9)

#[tokio::test]
async fn guest_session_ends_after_three_denials_in_a_row() {
    let write = |p: &str| turn("", &[("write_file", json!({"path": p, "content": "x"}))]);
    let script = Scripted::new(vec![
        write("one.txt"),
        write("two.txt"),
        write("three.txt"),
        turn("should never be reached", &[]),
    ]);
    // Plan mode denies every write: three denials in a row.
    let mut h = harness(script, Mode::Plan);
    h.agent.cfg.denial_limit = Some((3, 20));
    let (r, _) = drive(&mut h, "make three files", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::DenialLimit);
    assert_eq!(h.provider.requests.lock().unwrap().len(), 3);
    // The session takes no more turns, and nothing more is sent.
    let (r, _) = drive(&mut h, "try again", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::DenialLimit);
    assert_eq!(h.provider.requests.lock().unwrap().len(), 3);
    let raw = std::fs::read_to_string(h.agent.session_path().unwrap()).unwrap();
    assert!(raw.contains("denial_limit"));
}

#[tokio::test]
async fn an_allowed_call_resets_the_streak_but_not_the_total() {
    let declined = |p: &str| turn("", &[("write_file", json!({"path": p, "content": "x"}))]);
    let read = || turn("", &[("read_file", json!({"path": "a.txt"}))]);
    let script = Scripted::new(vec![
        declined("1.txt"),
        declined("2.txt"),
        read(),
        declined("3.txt"),
        declined("4.txt"),
        turn("done", &[]),
        turn("done", &[]),
    ]);
    let mut h = harness(script, Mode::Ask);
    h.agent.cfg.denial_limit = Some((3, 4));
    // The user declines every write; reads run. 2 + reset + 2 = 4 in total.
    let (r, _) = drive(&mut h, "look around", ApprovalAnswer::Deny { note: None }).await;
    assert_eq!(r, EndReason::DenialLimit);
    assert_eq!(h.agent.cfg.denial_limit, Some((3, 4)));
}

#[tokio::test]
async fn team_playbook_reaches_the_cached_system_prompt() {
    let script = Scripted::new(vec![turn("ok", &[])]);
    let mut h = harness(script, Mode::Ask);
    h.agent.set_playbook(vec![
        "To verify a change here, run `cargo test` (it confirmed the work in 3 sessions).".into(),
    ]);
    let (r, _) = drive(&mut h, "hi", ApprovalAnswer::Once).await;
    assert_eq!(r, EndReason::Done);
    let reqs = h.provider.requests.lock().unwrap();
    let sys: Vec<&str> = reqs[0].system.iter().map(|b| b.text.as_str()).collect();
    let pb = sys
        .iter()
        .position(|t| t.starts_with("# Team playbook"))
        .expect("playbook block");
    assert!(sys[pb].contains("- To verify a change here, run `cargo test`"));
    // It sits inside the cached prefix: the breakpoint is on the last block.
    assert_eq!(pb, sys.len() - 1);
    assert!(reqs[0].system.last().unwrap().cache.is_some());
    // And the session log records the outcome for the next dream.
    let raw = std::fs::read_to_string(h.agent.session_path().unwrap()).unwrap();
    let outcome: serde_json::Value = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["type"] == "outcome")
        .unwrap();
    assert_eq!(outcome["reason"], "Done");
    assert_eq!(outcome["engine"], "hal");
    assert_eq!(outcome["class"], "routine");
}
