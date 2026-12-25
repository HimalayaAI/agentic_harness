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
    assert_eq!(h.agent.facts.fixed, ["python3 c.py"]);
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
        .position(|t| t.starts_with("# Playbook"))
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

// ---- helpers (`delegate`, `/batch`) ----

/// Sends each request to a script by its first user message: a helper's
/// brief names its part; anything else is the main agent. Helpers run at the
/// same time, so one shared queue would hand turns out in a random order.
struct Router {
    main: Scripted,
    helpers: Vec<(&'static str, Scripted)>,
}

#[async_trait::async_trait]
impl hal_providers::Provider for Router {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Anthropic
    }
    fn label(&self) -> String {
        "router".into()
    }
    async fn send(
        &self,
        req: &hal_providers::ModelRequest,
        on_delta: hal_providers::DeltaSink<'_>,
    ) -> Result<hal_proto::AssistantTurn, hal_providers::ProviderError> {
        let first = req
            .messages
            .iter()
            .find(|m| m.role == Role::User)
            .map(|m| m.text())
            .unwrap_or_default();
        for (part, s) in &self.helpers {
            if first.contains(&format!("## Your part: {part}\n")) {
                let t = s.send(req, on_delta).await?;
                if t.message.text() == HANG {
                    std::future::pending::<()>().await;
                }
                return Ok(t);
            }
        }
        self.main.send(req, on_delta).await
    }
}

/// A helper's scripted reply that never arrives.
const HANG: &str = "(hang)";

struct Seen {
    events: Vec<String>,
    changed: Vec<String>,
    finished: Vec<HelperResult>,
    /// Two helper approvals were shown at once.
    overlapped: bool,
}

async fn drive_helpers(agent: &mut Agent, input: &str, hold: bool) -> (EndReason, Seen) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cancel = CancellationToken::new();
    let collector = tokio::spawn(async move {
        let mut s = Seen {
            events: vec![],
            changed: vec![],
            finished: vec![],
            overlapped: false,
        };
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentEvent::ApprovalNeeded { reason, reply, .. } => {
                    s.events.push(format!("approval:{reason}"));
                    if hold {
                        // While this prompt is up, no other helper may ask.
                        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                        while let Ok(e) = rx.try_recv() {
                            if matches!(e, AgentEvent::ApprovalNeeded { .. }) {
                                s.overlapped = true;
                            }
                        }
                    }
                    let _ = reply.send(ApprovalAnswer::Once);
                }
                AgentEvent::ToolStarted { name, .. } => s.events.push(format!("start:{name}")),
                AgentEvent::HelpersStarted { helpers, .. } => s.events.push(format!(
                    "helpers:{}",
                    helpers
                        .iter()
                        .map(|h| h.label.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                )),
                AgentEvent::HelperProgress { index, tool, .. } => {
                    s.events.push(format!("progress:{index}:{tool}"))
                }
                AgentEvent::HelpersFinished { results, .. } => s.finished = results,
                AgentEvent::Notice { text, .. } => s.events.push(format!("notice:{text}")),
                AgentEvent::TurnEnded { facts, .. } => {
                    s.changed = facts.changed;
                    break;
                }
                _ => {}
            }
        }
        s
    });
    let r = agent.run_turn(input, &tx, &cancel).await;
    drop(tx);
    (r, collector.await.unwrap())
}

fn helper_agent(router: Router, mode: Mode) -> (tempfile::TempDir, Agent, Arc<Router>) {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().canonicalize().unwrap();
    std::fs::write(ws.join("a.txt"), "alpha\n").unwrap();
    std::fs::write(ws.join("b.txt"), "beta\n").unwrap();
    let ctx = ToolCtx::new(&ws, ws.join(".hal/out"), SandboxConfig::disabled(&ws));
    let router = Arc::new(router);
    let agent = Agent::new(
        router.clone(),
        Registry::builtin().with(vec![Arc::new(delegate::Delegate::new())]),
        ctx,
        Policy::default(),
        AgentConfig::new("claude-opus-5-5"),
        None,
        vec![],
    );
    agent.mode.set(mode);
    (dir, agent, router)
}

fn tool_names(r: &Scripted) -> Vec<String> {
    r.requests.lock().unwrap()[0]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

#[tokio::test]
async fn helpers_run_in_parallel_within_their_files_and_their_edits_join_the_turn() {
    let router = Router {
        main: Scripted::new(vec![
            turn(
                "",
                &[(
                    "delegate",
                    json!({"tasks":[
                        {"label":"alpha","brief":"Uppercase the word in a.txt.","files":["a.txt"]},
                        {"label":"beta","brief":"Say what b.txt contains."}
                    ]}),
                )],
            ),
            turn("a.txt is uppercased; b.txt says beta.", &[]),
        ]),
        helpers: vec![
            (
                "alpha",
                Scripted::new(vec![
                    turn(
                        "",
                        &[
                            ("read_file", json!({"path":"a.txt"})),
                            ("read_file", json!({"path":"b.txt"})),
                        ],
                    ),
                    turn(
                        "",
                        &[
                            (
                                "edit_file",
                                json!({"path":"b.txt","old_string":"beta","new_string":"oops"}),
                            ),
                            (
                                "edit_file",
                                json!({"path":"a.txt","old_string":"alpha","new_string":"ALPHA"}),
                            ),
                        ],
                    ),
                    turn("Changed a.txt:1 to ALPHA. b.txt isn't mine.", &[]),
                ]),
            ),
            (
                "beta",
                Scripted::new(vec![
                    turn(
                        "",
                        &[(
                            "edit_file",
                            json!({"path":"b.txt","old_string":"beta","new_string":"x"}),
                        )],
                    ),
                    turn("b.txt:1 says beta.", &[]),
                ]),
            ),
        ],
    };
    let (dir, mut agent, router) = helper_agent(router, Mode::AcceptEdits);
    let (r, seen) = drive_helpers(&mut agent, "fix a, read b", false).await;
    assert_eq!(r, EndReason::Done, "{:?}", seen.events);
    let ws = dir.path();
    // The writer changed its own file and was refused the other one; the
    // read-only helper had no edit tool at all.
    assert_eq!(
        std::fs::read_to_string(ws.join("a.txt")).unwrap(),
        "ALPHA\n"
    );
    assert_eq!(std::fs::read_to_string(ws.join("b.txt")).unwrap(), "beta\n");
    let alpha = &router.helpers[0].1;
    let beta = &router.helpers[1].1;
    let alpha_results = tool_results(&alpha.requests.lock().unwrap()[2].messages[4]);
    assert!(
        alpha_results[0].1.contains("OUT_OF_SCOPE"),
        "{alpha_results:?}"
    );
    assert!(
        !alpha_results[1].2,
        "own file edits fine: {alpha_results:?}"
    );
    assert!(
        !tool_names(alpha).contains(&"delegate".to_string()),
        "no recursion"
    );
    assert!(tool_names(alpha).contains(&"edit_file".to_string()));
    assert!(
        !tool_names(beta).contains(&"edit_file".to_string()),
        "read-only"
    );
    // Helpers start from their brief alone, not the main conversation.
    let brief = alpha.requests.lock().unwrap()[0].messages[0].text();
    assert!(brief.contains("Uppercase the word") && !brief.contains("fix a, read b"));

    // The main agent got both reports, labelled, with what changed.
    let res = tool_results(&agent.messages[2]);
    let report = &res[0].1;
    assert!(!res[0].2, "{report}");
    assert!(report.starts_with("2 of 2 helpers finished"), "{report}");
    assert!(
        report.contains("## alpha: done · 4 steps · changed a.txt"),
        "{report}"
    );
    assert!(report.contains("Changed a.txt:1 to ALPHA"));
    assert!(
        report.contains("## beta: done · 1 step\nb.txt:1 says beta."),
        "{report}"
    );

    // The UI saw them start, climb and finish; the turn owns their edits.
    assert!(seen.events.contains(&"helpers:alpha,beta".to_string()));
    assert!(seen.events.contains(&"progress:0:read_file".to_string()));
    assert!(seen.events.contains(&"progress:1:edit_file".to_string()));
    assert_eq!(seen.finished.len(), 2);
    assert_eq!(seen.finished[0].changed, vec!["a.txt".to_string()]);
    assert!(seen.finished[1].changed.is_empty());
    assert_eq!(seen.changed, vec!["a.txt".to_string()]);
    assert!(agent.session_cost >= seen.finished.iter().map(|r| r.cost_usd).sum::<f64>());
    assert!(seen.finished[0].cost_usd > 0.0);
}

#[tokio::test]
async fn helper_approvals_come_one_at_a_time_and_say_whose_they_are() {
    let edit = |f: &str, from: &str| {
        Scripted::new(vec![
            turn("", &[("read_file", json!({"path": f}))]),
            turn(
                "",
                &[(
                    "edit_file",
                    json!({"path": f, "old_string": from, "new_string": "done"}),
                )],
            ),
            turn("edited", &[]),
        ])
    };
    let router = Router {
        main: Scripted::new(vec![
            turn(
                "",
                &[(
                    "delegate",
                    json!({"tasks":[
                        {"label":"alpha","brief":"Edit a.txt","files":["a.txt"]},
                        {"label":"beta","brief":"Edit b.txt","files":["b.txt"]}
                    ]}),
                )],
            ),
            turn("both edited", &[]),
        ]),
        helpers: vec![
            ("alpha", edit("a.txt", "alpha")),
            ("beta", edit("b.txt", "beta")),
        ],
    };
    let (dir, mut agent, _router) = helper_agent(router, Mode::Ask);
    let (r, seen) = drive_helpers(&mut agent, "edit both", true).await;
    assert_eq!(r, EndReason::Done, "{:?}", seen.events);
    let asks: Vec<&String> = seen
        .events
        .iter()
        .filter(|e| e.starts_with("approval:"))
        .collect();
    assert_eq!(asks.len(), 2, "{:?}", seen.events);
    assert!(
        asks.iter()
            .any(|a| a.starts_with("approval:helper 'alpha': "))
    );
    assert!(
        asks.iter()
            .any(|a| a.starts_with("approval:helper 'beta': "))
    );
    assert!(!seen.overlapped, "two approval prompts at once");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "done\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("b.txt")).unwrap(),
        "done\n"
    );
}

#[tokio::test]
async fn overlapping_helper_files_are_refused_before_anything_runs() {
    let router = Router {
        main: Scripted::new(vec![
            turn(
                "",
                &[(
                    "delegate",
                    json!({"tasks":[
                        {"label":"alpha","brief":"x","files":["."]},
                        {"label":"beta","brief":"y","files":["b.txt"]}
                    ]}),
                )],
            ),
            turn("ok, I'll do it myself", &[]),
        ]),
        helpers: vec![],
    };
    let (_dir, mut agent, _router) = helper_agent(router, Mode::AcceptEdits);
    let (r, seen) = drive_helpers(&mut agent, "go", false).await;
    assert_eq!(r, EndReason::Done);
    let res = tool_results(&agent.messages[2]);
    assert!(res[0].2 && res[0].1.contains("INVALID_TASKS"), "{res:?}");
    assert!(!seen.events.iter().any(|e| e.starts_with("helpers:")));
}

fn git_init(ws: &std::path::Path) {
    for a in [
        &["init", "-q"][..],
        &["add", "-A"],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "i",
        ],
    ] {
        let ok = std::process::Command::new("git")
            .args(a)
            .current_dir(ws)
            .status()
            .unwrap();
        assert!(ok.success());
    }
}

fn delegate_call(tasks: serde_json::Value) -> hal_proto::AssistantTurn {
    turn("", &[("delegate", json!({ "tasks": tasks }))])
}

/// In a git repo with the sandbox on: a helper's commands write only what it
/// owns, a read-only helper's commands write nothing, and each change is
/// credited to the helper that made it.
#[tokio::test]
async fn helper_commands_cannot_leave_their_files_and_changes_are_credited_right() {
    if !hal_sandbox::available() {
        eprintln!("bwrap unavailable; skipping");
        return;
    }
    let sh = |c: &str| turn("", &[("bash", json!({ "command": c }))]);
    let router = Router {
        main: Scripted::new(vec![
            delegate_call(json!([
                {"label":"alpha","brief":"Uppercase a.txt","files":["a.txt"]},
                {"label":"beta","brief":"Read b.txt"}
            ])),
            turn("done", &[]),
            turn("done", &[]),
        ]),
        helpers: vec![
            (
                "alpha",
                Scripted::new(vec![
                    sh("echo ALPHA > a.txt; echo stolen > b.txt; git stash; echo end"),
                    turn("Uppercased a.txt.", &[]),
                ]),
            ),
            (
                "beta",
                Scripted::new(vec![
                    sh("cat b.txt; echo x > b.txt; echo y > new.txt; echo end"),
                    turn("b.txt says beta.", &[]),
                ]),
            ),
        ],
    };
    let (dir, mut agent, router) = helper_agent(router, Mode::Auto);
    let ws = dir.path().canonicalize().unwrap();
    git_init(&ws);
    agent.ctx.sandbox = SandboxConfig::new(&ws);
    let (_, seen) = drive_helpers(&mut agent, "go", false).await;
    let read = |f: &str| std::fs::read_to_string(ws.join(f)).unwrap();
    assert_eq!(read("a.txt"), "ALPHA\n");
    assert_eq!(read("b.txt"), "beta\n");
    assert!(!ws.join("new.txt").exists());
    let beta = tool_results(&router.helpers[1].1.requests.lock().unwrap()[1].messages[2]);
    assert!(
        beta[0].1.contains("beta") && beta[0].1.contains("end"),
        "{beta:?}"
    );
    assert_eq!(seen.finished[0].changed, vec!["a.txt".to_string()]);
    assert!(seen.finished[1].changed.is_empty(), "{:?}", seen.finished);
    // No "run the tests" nudge while siblings are mid-edit.
    assert_eq!(router.helpers[0].1.requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_helper_out_of_steps_still_reports_and_the_main_agent_keeps_budget() {
    let mut steps: Vec<_> = (0..delegate::HELPER_STEPS)
        .map(|i| {
            turn(
                if i == 0 {
                    "Let me look around first"
                } else {
                    ""
                },
                &[("grep", json!({"pattern": format!("p{i}")}))],
            )
        })
        .collect();
    steps.push(turn("Found it at a.txt:1; b.txt is left.", &[]));
    let router = Router {
        main: Scripted::new(vec![
            delegate_call(json!([{"label":"alpha","brief":"Look for alpha"}])),
            turn("combined", &[]),
        ]),
        helpers: vec![("alpha", Scripted::new(steps))],
    };
    let (_dir, mut agent, _r) = helper_agent(router, Mode::Ask);
    let (r, seen) = drive_helpers(&mut agent, "go", false).await;
    assert_eq!(r, EndReason::Done);
    let res = tool_results(&agent.messages[2]);
    assert!(res[0].1.contains("step limit"), "{}", res[0].1);
    assert!(res[0].1.contains("Found it at a.txt:1"), "{}", res[0].1);
    assert_eq!(seen.finished[0].reason, EndReason::MaxIterations);

    // A budget the helper uses up: the main agent still answers.
    let one = seen.finished[0].cost_usd / (delegate::HELPER_STEPS + 1) as f64;
    let mut looks: Vec<_> = (0..20)
        .map(|i| turn("", &[("grep", json!({"pattern": format!("q{i}")}))]))
        .collect();
    looks.push(turn("partial", &[]));
    let router = Router {
        main: Scripted::new(vec![
            delegate_call(json!([{"label":"alpha","brief":"Look"}])),
            turn("combined", &[]),
        ]),
        helpers: vec![("alpha", Scripted::new(looks))],
    };
    let (_dir, mut agent, _r) = helper_agent(router, Mode::Ask);
    agent.cfg.budget_usd = Some(one * 17.0);
    let (r, seen) = drive_helpers(&mut agent, "go", false).await;
    assert_eq!(seen.finished[0].reason, EndReason::BudgetExhausted);
    assert_eq!(r, EndReason::Done, "{:?}", seen.events);
}

/// Two helpers want the same kind of approval. `Session` answers both; an
/// interrupt during the first prompt means the second never shows.
#[tokio::test]
async fn session_grants_reach_waiting_helpers_and_interrupts_stop_prompts() {
    for interrupt in [false, true] {
        let env = |f: &str| {
            Scripted::new(vec![
                turn("", &[("bash", json!({"command": format!("make {f}")}))]),
                turn("ok", &[]),
                turn("ok", &[]),
            ])
        };
        let router = Router {
            main: Scripted::new(vec![
                delegate_call(json!([
                    {"label":"alpha","brief":"Look at it","files":["a.txt"]},
                    {"label":"beta","brief":"Look at it","files":["b.txt"]}
                ])),
                turn("done", &[]),
            ]),
            helpers: vec![("alpha", env("x")), ("beta", env("x"))],
        };
        let (_dir, mut agent, _r) = helper_agent(router, Mode::Ask);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let c2 = cancel.clone();
        let asks = tokio::spawn(async move {
            let mut n = 0;
            while let Some(ev) = rx.recv().await {
                if let AgentEvent::ApprovalNeeded { reply, .. } = ev {
                    n += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                    if interrupt {
                        c2.cancel();
                    } else {
                        let _ = reply.send(ApprovalAnswer::Session);
                    }
                }
            }
            n
        });
        let r = agent.run_turn("go", &tx, &cancel).await;
        drop(tx);
        assert_eq!(asks.await.unwrap(), 1, "interrupt={interrupt}");
        assert_eq!(r == EndReason::Interrupted, interrupt);
    }
}

#[test]
fn batch_wording_does_not_change_the_route() {
    let task = "add a --json flag to the export command";
    let p = delegate::batch_prompt(task);
    assert_eq!(delegate::user_task(&p), task);
    assert_ne!(routing::classify(task).0, routing::classify(&p).0);
}

/// `Router` as a local server under another label (Ollama, say).
struct Labelled(&'static str, Router);

#[async_trait::async_trait]
impl hal_providers::Provider for Labelled {
    fn kind(&self) -> ProviderKind {
        ProviderKind::OpenAiCompat
    }
    fn label(&self) -> String {
        self.0.into()
    }
    async fn send(
        &self,
        req: &hal_providers::ModelRequest,
        on_delta: hal_providers::DeltaSink<'_>,
    ) -> Result<hal_proto::AssistantTurn, hal_providers::ProviderError> {
        self.1.send(req, on_delta).await
    }
}

/// Run a turn, showing `watch` every event; it may answer or stop things.
async fn watch_helpers(
    agent: &mut Agent,
    mut watch: impl FnMut(AgentEvent) + Send + 'static,
) -> EndReason {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let watcher = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            watch(ev);
        }
    });
    let cancel = CancellationToken::new();
    let run = agent.run_turn("go", &tx, &cancel);
    let r = tokio::time::timeout(std::time::Duration::from_secs(20), run)
        .await
        .expect("a stopped helper must not hold up the turn");
    drop(tx);
    watcher.await.unwrap();
    r
}

type Shared<T> = Arc<std::sync::Mutex<T>>;

#[tokio::test]
async fn one_helper_stops_and_the_other_finishes_and_cost_is_counted_once() {
    let router = Router {
        main: Scripted::new(vec![
            delegate_call(json!([
                {"label":"alpha","brief":"Edit a.txt","files":["a.txt"]},
                {"label":"beta","brief":"Read b.txt"}
            ])),
            turn("combined", &[]),
        ]),
        helpers: vec![
            (
                "alpha",
                Scripted::new(vec![
                    turn("", &[("read_file", json!({"path":"a.txt"}))]),
                    turn(
                        "",
                        &[(
                            "edit_file",
                            json!({"path":"a.txt","old_string":"alpha","new_string":"half"}),
                        )],
                    ),
                    turn(HANG, &[]),
                    turn("Changed a.txt:1; the rest is open.", &[]),
                ]),
            ),
            (
                "beta",
                Scripted::new(vec![
                    turn("", &[("read_file", json!({"path":"b.txt"}))]),
                    turn("b.txt says beta.", &[]),
                ]),
            ),
        ],
    };
    let (dir, mut agent, _r) = helper_agent(router, Mode::AcceptEdits);
    let totals: Shared<Vec<f64>> = Default::default();
    let ends: Shared<Vec<HelperResult>> = Default::default();
    let (t2, e2) = (totals.clone(), ends.clone());
    let mut handle = delegate::HelperStops::default();
    let r = watch_helpers(&mut agent, move |ev| match ev {
        AgentEvent::HelpersStarted { stops, .. } => handle = stops,
        AgentEvent::HelperProgress {
            index: 0, steps: 2, ..
        } => {
            // Once the edit is in and it waits for the model.
            let h = handle.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                assert!(h.stop(0));
                assert!(!h.stop(0), "only once");
                assert!(!h.stop(1), "beta already finished");
            });
        }
        AgentEvent::HelperUsage {
            session_cost_usd, ..
        }
        | AgentEvent::Usage {
            session_cost_usd, ..
        } => t2.lock().unwrap().push(session_cost_usd),
        AgentEvent::HelpersFinished { results, .. } => *e2.lock().unwrap() = results,
        _ => {}
    })
    .await;
    assert_eq!(r, EndReason::Done);
    let report = tool_results(&agent.messages[2])[0].1.clone();
    for want in [
        "1 of 2 helpers finished",
        "The user stopped 'alpha': don't start that work again",
        "## alpha: stopped by the user · 2 steps · changed a.txt",
        "Changed a.txt:1; the rest is open.",
        "## beta: done",
    ] {
        assert!(report.contains(want), "no {want:?} in {report}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "half\n"
    );
    let ends = ends.lock().unwrap();
    assert!(ends[0].stopped && !ends[1].stopped);
    // Every scripted reply costs the same: main 2, alpha 2 + its last
    // report, beta 2. The total moves with each and never jumps.
    let one = ends[1].cost_usd / 2.0;
    assert!(one > 0.0);
    assert_eq!(ends[1].tokens, 240);
    let totals = totals.lock().unwrap();
    assert_eq!(totals.len(), 7);
    for (i, t) in totals.iter().enumerate() {
        assert!((t - one * (i + 1) as f64).abs() < 1e-9, "{totals:?}");
    }
    assert!((agent.session_cost - one * 7.0).abs() < 1e-9);
}

#[tokio::test]
async fn a_helper_waiting_for_approval_can_be_stopped() {
    let edit = |f: &str, from: &str| {
        Scripted::new(vec![
            turn("", &[("read_file", json!({"path": f}))]),
            turn(
                "",
                &[(
                    "edit_file",
                    json!({"path": f, "old_string": from, "new_string": "done"}),
                )],
            ),
            turn("report", &[]),
        ])
    };
    // Stop the one whose prompt is up, or the one queued behind it.
    for stop_asking in [true, false] {
        let router = Router {
            main: Scripted::new(vec![
                delegate_call(json!([
                    {"label":"alpha","brief":"Edit a.txt","files":["a.txt"]},
                    {"label":"beta","brief":"Edit b.txt","files":["b.txt"]}
                ])),
                turn("ok", &[]),
            ]),
            helpers: vec![
                ("alpha", edit("a.txt", "alpha")),
                ("beta", edit("b.txt", "beta")),
            ],
        };
        let (dir, mut agent, _r) = helper_agent(router, Mode::Ask);
        let mut handle = delegate::HelperStops::default();
        let asked: Shared<Vec<usize>> = Default::default();
        let a2 = asked.clone();
        let r = watch_helpers(&mut agent, move |ev| match ev {
            AgentEvent::HelpersStarted { stops, .. } => handle = stops,
            AgentEvent::ApprovalNeeded { id, reply, .. } => {
                let i: usize = id.split('/').nth(1).unwrap().parse().unwrap();
                a2.lock().unwrap().push(i);
                if a2.lock().unwrap().len() > 1 {
                    let _ = reply.send(ApprovalAnswer::Once);
                    return;
                }
                let h = handle.clone();
                tokio::spawn(async move {
                    // Let the other one queue for its prompt.
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    assert!(h.stop(if stop_asking { i } else { 1 - i }));
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    let _ = reply.send(ApprovalAnswer::Once);
                });
            }
            _ => {}
        })
        .await;
        assert_eq!(r, EndReason::Done);
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), if stop_asking { 2 } else { 1 });
        let files = [("a.txt", "alpha\n"), ("b.txt", "beta\n")];
        let stopped = if stop_asking { asked[0] } else { 1 - asked[0] };
        for (i, (f, before)) in files.iter().enumerate() {
            let now = std::fs::read_to_string(dir.path().join(f)).unwrap();
            assert_eq!(now, if i == stopped { *before } else { "done\n" }, "{f}");
        }
        let report = tool_results(&agent.messages[2])[0].1.clone();
        assert!(report.contains(": stopped by the user"), "{report}");
        assert!(report.contains(": done"), "{report}");
    }
}

#[tokio::test]
async fn a_helper_waiting_for_its_slot_can_be_stopped() {
    let router = Router {
        main: Scripted::new(vec![
            delegate_call(json!([
                {"label":"alpha","brief":"Look"},
                {"label":"beta","brief":"Look"}
            ])),
            turn("ok", &[]),
        ]),
        helpers: vec![
            (
                "alpha",
                Scripted::new(vec![
                    turn("Looking at a", &[("read_file", json!({"path":"a.txt"}))]),
                    turn(HANG, &[]),
                ]),
            ),
            ("beta", Scripted::new(vec![])),
        ],
    };
    let none = Router {
        main: Scripted::new(vec![]),
        helpers: vec![],
    };
    let (_dir, mut agent, _r) = helper_agent(none, Mode::Ask);
    agent.provider = Arc::new(Labelled("ollama · ctx 16K", router));
    let waits: Shared<Vec<bool>> = Default::default();
    let w2 = waits.clone();
    let r = watch_helpers(&mut agent, move |ev| {
        if let AgentEvent::HelpersStarted {
            stops,
            helpers,
            parallel,
            ..
        } = ev
        {
            assert_eq!(parallel, 1);
            *w2.lock().unwrap() = helpers.iter().map(|h| h.waits).collect();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                assert!(stops.stop(1));
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                assert!(stops.stop(0));
            });
        }
    })
    .await;
    assert_eq!(r, EndReason::Done);
    assert_eq!(*waits.lock().unwrap(), vec![false, true]);
    let res = tool_results(&agent.messages[2]);
    let report = &res[0].1;
    assert!(!res[0].2, "stopping is not an error: {report}");
    // A local model isn't asked for a last report: its last words and steps.
    assert!(
        report.contains("Looking at a\n(its last steps: read a.txt"),
        "{report}"
    );
    assert!(
        report.contains("## beta: stopped by the user · 0 steps\n(no report)"),
        "{report}"
    );
}

fn lane_agent(cheap: Labelled, main: Router) -> (tempfile::TempDir, Agent, Arc<Labelled>) {
    let (dir, mut agent, _r) = helper_agent(main, Mode::AcceptEdits);
    agent.cfg.retry.max_attempts = 1;
    let cheap = Arc::new(cheap);
    agent.read_lane = Some(delegate::HelperLane::new(
        cheap.clone(),
        "small-model".into(),
        None,
        true,
    ));
    (dir, agent, cheap)
}

#[tokio::test]
async fn read_only_helpers_use_the_configured_model_and_writers_the_main_one() {
    let main = Router {
        main: Scripted::new(vec![
            delegate_call(json!([
                {"label":"alpha","brief":"Check a.txt","files":["a.txt"]},
                {"label":"beta","brief":"Read b.txt"},
                {"label":"gamma","brief":"Read a.txt"}
            ])),
            turn("ok", &[]),
        ]),
        helpers: vec![("alpha", Scripted::new(vec![turn("nothing to do", &[])]))],
    };
    let cheap = Labelled(
        "ollama · ctx 16K",
        Router {
            main: Scripted::new(vec![]),
            helpers: vec![
                ("beta", Scripted::new(vec![turn("beta", &[])])),
                ("gamma", Scripted::new(vec![turn("gamma", &[])])),
            ],
        },
    );
    let (_dir, mut agent, cheap) = lane_agent(cheap, main);
    let ends: Shared<Vec<HelperResult>> = Default::default();
    let e2 = ends.clone();
    watch_helpers(&mut agent, move |ev| match ev {
        AgentEvent::HelpersStarted {
            helpers, parallel, ..
        } => {
            let m: Vec<_> = helpers.iter().map(|h| h.model.as_deref()).collect();
            assert_eq!(m, [None, Some("small-model"), Some("small-model")]);
            // Only the two on Ollama take turns.
            let w: Vec<_> = helpers.iter().map(|h| h.waits).collect();
            assert_eq!((parallel, w), (2, vec![false, false, true]));
        }
        AgentEvent::HelperUsage { index, model, .. } => assert_eq!(model.is_some(), index > 0),
        AgentEvent::HelpersFinished { results, .. } => *e2.lock().unwrap() = results,
        _ => {}
    })
    .await;
    assert_eq!(ends.lock().unwrap().len(), 3);
    assert!(
        ends.lock()
            .unwrap()
            .iter()
            .all(|r| r.reason == EndReason::Done)
    );
    assert_eq!(
        cheap.1.helpers[0].1.requests.lock().unwrap()[0].model,
        "small-model"
    );
    let report = tool_results(&agent.messages[2])[0].1.clone();
    assert!(
        report.contains("## beta: done · 0 steps · on small-model"),
        "{report}"
    );
    assert!(report.contains("## alpha: done · 0 steps\n"), "{report}");
    // Another main model: a lane that only named a model goes with the old one.
    let p = agent.provider.clone();
    agent.set_provider(p, "other".into());
    assert!(agent.read_lane.is_none());
}

#[tokio::test]
async fn an_unreachable_helper_model_is_reported_once_and_the_main_one_used() {
    let two = json!([{"label":"beta","brief":"Read"},{"label":"gamma","brief":"Read"}]);
    let script = || Scripted::new(vec![turn("read it", &[]), turn("read it again", &[])]);
    let main = Router {
        main: Scripted::new(vec![
            delegate_call(two.clone()),
            delegate_call(two),
            turn("ok", &[]),
        ]),
        helpers: vec![("beta", script()), ("gamma", script())],
    };
    // Every request to it fails.
    let cheap = Labelled(
        "small",
        Router {
            main: Scripted::new(vec![]),
            helpers: vec![],
        },
    );
    let (_dir, mut agent, cheap) = lane_agent(cheap, main);
    let notes: Shared<Vec<String>> = Default::default();
    let n2 = notes.clone();
    let r = watch_helpers(&mut agent, move |ev| {
        if let AgentEvent::Notice { text, .. } = ev {
            n2.lock().unwrap().push(text);
        }
    })
    .await;
    assert_eq!(r, EndReason::Done);
    let notes = notes.lock().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("couldn't use small-model"), "{notes:?}");
    assert_eq!(cheap.1.main.requests.lock().unwrap().len(), 2);
    for (m, want) in [(2, "read it"), (4, "read it again")] {
        let report = tool_results(&agent.messages[m])[0].1.clone();
        assert!(
            report.starts_with("2 of 2") && report.contains(want),
            "{report}"
        );
        assert!(!report.contains("small-model"), "{report}");
    }
}

// ---- connections that change while a session runs ----

struct Named(hal_tools::ToolSpec);

#[async_trait::async_trait]
impl hal_tools::Tool for Named {
    fn spec(&self) -> &hal_tools::ToolSpec {
        &self.0
    }
    fn describe(&self, _: &serde_json::Value, _: &ToolCtx) -> hal_tools::CallInfo {
        Default::default()
    }
    async fn run(&self, _: serde_json::Value, _: &ToolCtx) -> hal_tools::ToolOutput {
        hal_tools::ToolOutput::ok("ran")
    }
}

#[derive(Default)]
struct Shelf(std::sync::Mutex<connections::Connected>);

impl Shelf {
    fn put(&self, tools: &[(&str, &str)]) {
        let mut c = self.0.lock().unwrap();
        c.version += 1;
        c.tools = tools
            .iter()
            .map(|(n, _)| {
                Arc::new(Named(hal_tools::ToolSpec {
                    def: hal_proto::ToolDef {
                        name: n.to_string(),
                        description: String::new(),
                        input_schema: json!({"type": "object"}),
                    },
                    effects: hal_proto::Effects::Read,
                    parallel_safe: true,
                    timeout: std::time::Duration::from_secs(5),
                    max_result_tokens: 100,
                })) as Arc<dyn hal_tools::Tool>
            })
            .collect();
        c.behind = tools
            .iter()
            .map(|(n, b)| (n.to_string(), b.to_string()))
            .collect();
        c.names = tools.iter().map(|(n, _)| n.to_string()).collect();
    }
}

#[async_trait::async_trait]
impl connections::Connections for Shelf {
    fn changed(&self) -> bool {
        false
    }
    async fn current(&self) -> connections::Connected {
        self.0.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn changed_connections_reach_the_agent_and_its_helpers_between_turns() {
    let script = Scripted::new(vec![
        turn("", &[("mcp__docs__find", json!({}))]),
        turn("one", &[]),
        delegate_call(json!([{"label": "h", "brief": "look"}])),
        turn("helper", &[]),
        turn("two", &[]),
        turn("three", &[]),
    ]);
    let mut h = harness(script, Mode::Ask);
    h.agent.tools = Registry::builtin().with(vec![Arc::new(delegate::Delegate::new())]);
    let builtin = h.agent.tools.names();
    let shelf = Arc::new(Shelf::default());
    let first = shelf.0.lock().unwrap().clone();
    h.agent.follow_connections(shelf.clone(), first);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cancel = CancellationToken::new();
    let mut said = move || {
        let mut v = vec![];
        while let Ok(e) = rx.try_recv() {
            if let AgentEvent::Notice { text, .. } = e {
                v.push(text);
            }
        }
        v
    };

    shelf.put(&[("mcp__docs__find", "v1")]);
    // Nothing moves until the turn boundary.
    assert_eq!(h.agent.tools.names(), builtin);
    h.agent.sync_connections(&tx, &cancel).await;
    assert_eq!(said(), ["HAL can now use: mcp__docs__find"]);
    let grant = hal_policy::Grant {
        tool: "mcp__docs__find".into(),
        pattern: None,
    };
    h.agent.policy.grants.push(grant.clone());
    drive(&mut h, "find it", ApprovalAnswer::Once).await;
    assert_eq!(tool_results(&h.agent.messages[2])[0].1, "ran");
    drive(&mut h, "split it", ApprovalAnswer::Once).await;
    {
        let reqs = h.provider.requests.lock().unwrap();
        let helper = &reqs[3];
        assert!(helper.tools.iter().any(|t| t.name == "mcp__docs__find"));
    }

    // Same tool, same server: nothing to say, the grant stays, and the
    // definitions the prompt cache depends on are identical.
    let defs = serde_json::to_string(&h.agent.tools.defs()).unwrap();
    shelf.put(&[("mcp__docs__find", "v1")]);
    h.agent.sync_connections(&tx, &cancel).await;
    assert_eq!(serde_json::to_string(&h.agent.tools.defs()).unwrap(), defs);
    assert!(said().is_empty());
    assert!(h.agent.policy.grants.contains(&grant));

    // Another server under the same name: it has to ask again.
    shelf.put(&[("mcp__docs__find", "v2")]);
    h.agent.sync_connections(&tx, &cancel).await;
    assert!(h.agent.policy.grants.is_empty());

    shelf.put(&[]);
    h.agent.sync_connections(&tx, &cancel).await;
    assert_eq!(said(), ["no longer available: mcp__docs__find"]);
    assert_eq!(h.agent.tools.names(), builtin);
}
