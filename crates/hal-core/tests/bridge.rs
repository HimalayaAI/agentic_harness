//! The Claude Code bridge against a stand-in `claude` speaking stream-json
//! (skipped without python3).

use hal_core::bridge::{BridgeCfg, ClaudeBridge};
use hal_core::{AgentEvent, ApprovalAnswer, EndReason};
use hal_policy::{Mode, Policy};
use hal_sandbox::SandboxConfig;
use hal_tools::ToolCtx;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn hal_decides_claude_codes_permissions_and_mirrors_its_stream() {
    if std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("python3 not available; skipping");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let ws = d.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let ws = ws.canonicalize().unwrap();
    std::fs::write(ws.join("README.md"), "hi\n").unwrap();
    let ctx = ToolCtx::new(&ws, ws.join(".hal/out"), SandboxConfig::disabled(&ws));
    // A wrapper so the stand-in is "the claude executable".
    let bin = d.path().join("claude");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\nexec python3 {} \"$@\"\n",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake_claude.py")
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg_dir = d.path().join("cc-config");
    let mut bridge = ClaudeBridge::new(BridgeCfg {
        claude: bin,
        base_url: Some("http://gateway.lab:8787".into()),
        key_helper: Some("hal token".into()),
        model: "claude-opus-5-5".into(),
        max_turns: 30,
        config_dir: cfg_dir.clone(),
    });
    let mut policy = Policy::default();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    // The person declines the rm -rf.
    let watcher = tokio::spawn(async move {
        let mut seen = vec![];
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentEvent::ApprovalNeeded {
                    summary,
                    reason,
                    reply,
                    ..
                } => {
                    seen.push(format!("ask:{summary}:{reason}"));
                    let _ = reply.send(ApprovalAnswer::Deny {
                        note: Some("not now".into()),
                    });
                }
                AgentEvent::ToolStarted { summary, .. } => seen.push(format!("start:{summary}")),
                AgentEvent::ToolFinished { is_error, .. } => {
                    seen.push(format!("finish:{is_error}"))
                }
                AgentEvent::Delta(_) => seen.push("delta".into()),
                AgentEvent::TurnEnded { reason, .. } => {
                    seen.push(format!("end:{reason:?}"));
                    break;
                }
                _ => {}
            }
        }
        seen
    });
    let mut mirrored = vec![];
    let (reason, _, cost) = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        bridge.run_turn(
            "tidy the build dir",
            &ctx,
            &mut policy,
            Mode::Ask,
            Some(1.5),
            &tx,
            &CancellationToken::new(),
            &mut |v| mirrored.push(v.clone()),
        ),
    )
    .await
    .expect("the bridge must not hang");
    drop(tx);
    let seen = watcher.await.unwrap();
    assert_eq!(reason, EndReason::Done);
    assert!((cost - 0.0123).abs() < 1e-9);
    assert_eq!(
        bridge.session.as_deref(),
        Some("cc-123"),
        "resumed next turn"
    );
    // HAL's policy asked about the unsandboxed rm -rf; the read needed no prompt.
    assert!(
        seen.iter()
            .any(|s| s == "ask:bash: rm -rf build:runs outside the sandbox"),
        "{seen:?}"
    );
    assert_eq!(
        seen.iter().filter(|s| s.starts_with("ask:")).count(),
        1,
        "{seen:?}"
    );
    assert!(seen.contains(&"start:read README.md".to_string()));
    assert_eq!(
        seen.iter()
            .filter(|s| s.starts_with("finish:"))
            .cloned()
            .collect::<Vec<_>>(),
        vec!["finish:true", "finish:false"]
    );
    assert!(seen.contains(&"delta".to_string()));
    // Claude Code saw HAL's answers.
    let result = mirrored.iter().find(|v| v["type"] == "result").unwrap();
    assert_eq!(
        result["result"],
        "Done: bash denied, read ran. You said: tidy the build dir"
    );
    assert!(mirrored.iter().any(|v| v["type"] == "control_request"));
    // Isolation and routing flags.
    let a: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(cfg_dir.join("argv.json")).unwrap()).unwrap();
    let argv: Vec<&str> = a["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    for flag in [
        "-p",
        "--bare",
        "--strict-mcp-config",
        "--settings",
        "--mcp-config",
        "--verbose",
    ] {
        assert!(argv.contains(&flag), "{flag}: {argv:?}");
    }
    let at = |f: &str| argv[argv.iter().position(|x| *x == f).unwrap() + 1];
    assert_eq!(at("--max-budget-usd"), "1.50");
    assert_eq!(at("--max-turns"), "30");
    assert_eq!(at("--permission-prompt-tool"), "stdio");
    assert_eq!(a["base_url"], "http://gateway.lab:8787");
    assert_eq!(
        a["api_key_set"], false,
        "the key comes only from apiKeyHelper"
    );
    let settings: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(cfg_dir.join("hal-settings.json")).unwrap())
            .unwrap();
    assert_eq!(settings["apiKeyHelper"], "hal token");
}
