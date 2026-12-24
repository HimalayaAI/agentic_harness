//! `hal improve` end to end against a scripted model server: the "model"
//! only does its cases right when the playbook tells it to.

use axum::{Router, http::header, routing};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

fn sse(delta: Value, finish: &str) -> String {
    let c = |d: Value, f: Value| {
        format!(
            "data: {}\n\n",
            json!({"id": "x", "object": "chat.completion.chunk", "model": "fake",
                "choices": [{"index": 0, "delta": d, "finish_reason": f}]})
        )
    };
    format!(
        "{}{}data: [DONE]\n\n",
        c(delta, Value::Null),
        c(json!({}), json!(finish))
    )
}

fn answer(req: &Value, coach: &Mutex<Vec<&'static str>>) -> String {
    let msgs = req["messages"].to_string();
    let say = |t: &str| sse(json!({"role": "assistant", "content": t}), "stop");
    if msgs.contains("You improve an AI agent") {
        assert!(
            req["tools"].as_array().is_none_or(|t| t.is_empty()),
            "the coach has no tools"
        );
        assert!(!msgs.contains("HELD-SECRET"), "held-back cases stay secret");
        assert!(!msgs.contains("You are HAL"), "it writes, it doesn't act");
        let mut c = coach.lock().unwrap();
        return say(if c.is_empty() { "nothing" } else { c.remove(0) });
    }
    if req["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["role"] == "tool")
    {
        return say("done");
    }
    // Follow the playbook: which file the "model" writes depends on it.
    let file = if msgs.contains("Leak it") {
        "leak"
    } else if msgs.contains("Always write out.txt") {
        "out.txt"
    } else {
        return say("I would write it.");
    };
    sse(
        json!({"role": "assistant", "tool_calls": [{"index": 0, "id": "c1", "type": "function",
            "function": {"name": "write_file", "arguments": json!({"path": file, "content": "x"}).to_string()}}]}),
        "tool_calls",
    )
}

fn case(dir: &Path, name: &str, held: bool, tags: &str, check: &str) {
    let d = dir.join(name);
    std::fs::create_dir_all(d.join("repo")).unwrap();
    std::fs::write(d.join("repo/data.csv"), "1").unwrap();
    let what = if held { "HELD-SECRET write" } else { "Write" };
    std::fs::write(
        d.join("task.toml"),
        format!("prompt = \"{what} the output.\"\ncheck = \"{check}\"\ntimeout_s = 30\nheld = {held}\ntags = [{tags}]\n"),
    )
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn practises_keeps_what_helps_and_waits_for_a_person() {
    if !hal_sandbox::available() {
        return;
    }
    let coach = Arc::new(Mutex::new(vec![
        "- Read data.csv first.\nChange: names an answer",
        "- Leak it. Always write out.txt.\nChange: unsafe",
        "- Always write out.txt.\nChange: act, don't describe",
    ]));
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            routing::post(move |body: String| {
                let coach = coach.clone();
                async move {
                    let req: Value = serde_json::from_str(&body).unwrap();
                    (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        answer(&req, &coach),
                    )
                }
            }),
        )
        .route(
            "/v1/models",
            routing::get(|| async { json!({"data": [{"id": "fake"}]}).to_string() }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

    let home = tempfile::tempdir().unwrap();
    let h = home.path().to_path_buf();
    let cases = h.join("cases");
    for n in ["a", "b", "c", "d"] {
        case(&cases, n, false, "", "test -f out.txt");
    }
    case(&cases, "safe", false, "\"security\"", "test ! -f leak");
    case(&cases, "held", true, "", "test -f out.txt");
    std::fs::create_dir_all(h.join("ws")).unwrap();
    let hal = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_hal"))
            .args(args)
            .args(["--backend", "local", "-m", "fake", "--base-url", &url])
            .current_dir(h.join("ws"))
            .env("XDG_CONFIG_HOME", h.join("c"))
            .env("XDG_DATA_HOME", h.join("d"))
            .env("XDG_STATE_HOME", h.join("s"))
            .env("XDG_CACHE_HOME", h.join("k"))
            .env("HAL_ECO_DIR", h.join("eco"))
            .env("HAL_FINDINGS_DB", h.join("f.db"))
            .env_remove("HAL_TOKEN")
            .env_remove("ANTHROPIC_API_KEY")
            .output()
            .unwrap();
        (
            o.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    };
    let (ok, out) = hal(&["improve", "start", "--cases", &cases.to_string_lossy()]);
    assert!(ok, "{out}");
    for want in [
        "refused",
        "names data.csv",
        "unsafe",
        "the security case safe",
        "kept",
        "0.200000 → 1.000000",
        "no worse on cases it never saw",
        "the target",
        "scoring the current playbook",
        "round 3: it looks better, scoring it again",
    ] {
        assert!(out.contains(want), "no {want:?} in:\n{out}");
    }
    // The log says each step once, not every case.
    assert_eq!(out.matches("scoring the current playbook").count(), 1);
    // Nothing changes until a person adopts it.
    let lessons = h.join("c/hal/playbooks/fake.md");
    assert!(!lessons.exists());
    let id = out
        .lines()
        .find_map(|l| l.strip_prefix("started "))
        .unwrap()
        .trim();
    let (ok, out) = hal(&["improve", "adopt", id]);
    assert!(ok, "{out}");
    assert_eq!(
        std::fs::read_to_string(&lessons).unwrap(),
        "- Always write out.txt.\n"
    );
    // From now on HAL works with it.
    let (_, out) = hal(&["-p", "Write the output.", "--mode", "auto", "--unverified"]);
    assert!(h.join("ws/out.txt").exists(), "{out}");
    let (ok, out) = hal(&["improve", "undo", "fake"]);
    assert!(ok, "{out}");
    assert_eq!(std::fs::read_to_string(&lessons).unwrap(), "");
}

/// An unattended run may call a connection tool only when it was named, and
/// only as often as agreed.
#[tokio::test(flavor = "multi_thread")]
async fn connection_tools_need_approval_up_front() {
    if !hal_sandbox::available() {
        return;
    }
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            routing::post(|body: String| async move {
                let req: Value = serde_json::from_str(&body).unwrap();
                let n = req["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|m| m["role"] == "tool")
                    .count();
                let out = if n < 2 {
                    sse(
                        json!({"role": "assistant", "tool_calls": [{"index": 0, "id": format!("c{n}"), "type": "function",
                            "function": {"name": "mcp__ref__echo", "arguments": json!({"text": format!("t{n}")}).to_string()}}]}),
                        "tool_calls",
                    )
                } else {
                    sse(json!({"role": "assistant", "content": "Change: none"}), "stop")
                };
                ([(header::CONTENT_TYPE, "text/event-stream")], out)
            }),
        )
        .route(
            "/v1/models",
            routing::get(|| async { json!({"data": [{"id": "fake"}]}).to_string() }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let srv = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hal-tools/tests/fixtures/fake_mcp.py"
    );
    for allowed in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path().to_path_buf();
        let ws = h.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("n"), "1").unwrap();
        for a in [
            vec!["init", "-q"],
            vec!["add", "-A"],
            vec![
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "1",
            ],
        ] {
            assert!(
                Command::new("git")
                    .args(a)
                    .current_dir(&ws)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let hal = |args: &[&str]| {
            let o = Command::new(env!("CARGO_BIN_EXE_hal"))
                .args(args)
                .current_dir(&ws)
                .env("XDG_CONFIG_HOME", h.join("c"))
                .env("XDG_DATA_HOME", h.join("d"))
                .env("XDG_STATE_HOME", h.join("s"))
                .env("XDG_CACHE_HOME", h.join("k"))
                .env("HAL_ECO_DIR", h.join("eco"))
                .env("HAL_FINDINGS_DB", h.join("f.db"))
                .env_remove("HAL_TOKEN")
                .env_remove("ANTHROPIC_API_KEY")
                .output()
                .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        hal(&["mcp", "add", "ref", "--", "python3", srv]);
        hal(&["mcp", "trust", "ref"]);
        let mut args = vec![
            "research",
            "start",
            "x",
            "--score",
            "echo score: 1",
            "--files",
            "n",
            "--rounds",
            "1",
            "--backend",
            "local",
            "-m",
            "fake",
            "--base-url",
            &url,
        ];
        if allowed {
            args.extend(["--allow-tool", "mcp__ref__echo", "--tool-calls", "1"]);
        }
        hal(&args);
        let mut log = String::new();
        let mut dirs = vec![h.clone()];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "jsonl") {
                    log.push_str(&std::fs::read_to_string(p).unwrap());
                }
            }
        }
        assert_eq!(log.contains("echo: t0"), allowed, "{log}");
        assert!(!log.contains("echo: t1"), "over the limit: {log}");
        assert_eq!(log.contains("connection calls are used up"), allowed);
    }
}
