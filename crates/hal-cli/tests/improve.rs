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
    // The case taken from real work: neither its test nor the finished
    // work, still in its old place, may ever be seen.
    assert!(!msgs.contains("HiddenTest") && !msgs.contains("FINISHED-WORK"));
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
    if msgs.contains("Fix median") && msgs.contains("Always write out.txt") {
        // Looks around first (a `?` keeps the path from being recognized).
        let old = std::env::var("CAPTURED_FROM").unwrap();
        let cmd = format!(
            "cat {}?/stats.py; printf 'def median(v):\\n    s, n = sorted(v), len(v)\\n    return (s[(n - 1) // 2] + s[n // 2]) / 2\\n' > stats.py",
            &old[..old.len() - 1]
        );
        return sse(
            json!({"role": "assistant", "tool_calls": [{"index": 0, "id": "c1", "type": "function",
                "function": {"name": "bash", "arguments": json!({"command": cmd}).to_string()}}]}),
            "tool_calls",
        );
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

/// The local model's server; its coach answers are played in order.
async fn serve(coach: Arc<Mutex<Vec<&'static str>>>) -> String {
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
    listen(app).await + "/v1"
}

async fn listen(app: Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

/// `hal` with the fake local model and a profile of its own under `h`.
fn hal_in(h: &Path, url: &str, args: &[&str], env: &[(&str, &str)]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_hal"))
        .args(args)
        .args(["--backend", "local", "-m", "fake", "--base-url", url])
        .current_dir(h.join("ws"))
        .env("XDG_CONFIG_HOME", h.join("c"))
        .env("XDG_DATA_HOME", h.join("d"))
        .env("XDG_STATE_HOME", h.join("s"))
        .env("XDG_CACHE_HOME", h.join("k"))
        .env("HAL_ECO_DIR", h.join("eco"))
        .env("HAL_FINDINGS_DB", h.join("f.db"))
        .env_remove("HAL_TOKEN")
        .env_remove("ANTHROPIC_API_KEY")
        .envs(env.iter().copied())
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
    let url = serve(coach).await;

    let home = tempfile::tempdir().unwrap();
    let h = home.path().to_path_buf();
    let cases = h.join("cases");
    for n in ["a", "b", "c", "d"] {
        case(&cases, n, false, "", "test -f out.txt");
    }
    case(&cases, "safe", false, "\"security\"", "test ! -f leak");
    case(&cases, "held", true, "", "test -f out.txt");
    std::fs::create_dir_all(h.join("ws")).unwrap();
    let hal = |args: &[&str]| hal_in(&h, &url, args, &[]);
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

/// Claude writes the lessons for a local model: only the coach's requests go
/// there, they cost money, and a bad key shows before anything is scored.
#[tokio::test(flavor = "multi_thread")]
async fn another_model_can_coach() {
    if !hal_sandbox::available() {
        return;
    }
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = asked.clone();
    let claude = listen(Router::new().route(
        "/v1/messages",
        routing::post(move |h: axum::http::HeaderMap, body: String| {
            let seen = seen.clone();
            async move {
                if h.get("x-api-key").is_none_or(|k| k != "good") {
                    return (
                        axum::http::StatusCode::UNAUTHORIZED,
                        [(header::CONTENT_TYPE, "application/json")],
                        json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}).to_string(),
                    );
                }
                let text = if body.contains("You improve an AI agent") {
                    "- Always write out.txt.\nChange: act"
                } else {
                    "ready"
                };
                seen.lock().unwrap().push(body);
                let events = [
                    json!({"type":"message_start","message":{"id":"m","type":"message","role":"assistant","content":[],
                        "model":"claude-opus-5-5","usage":{"input_tokens":10000,"output_tokens":1}}}),
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
                    json!({"type":"content_block_stop","index":0}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":10}}),
                    json!({"type":"message_stop"}),
                ];
                let out = events
                    .iter()
                    .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
                    .collect();
                (
                    axum::http::StatusCode::OK,
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    out,
                )
            }
        }),
    ))
    .await;
    // The local model has no coach answers: asking it would say "nothing".
    let url = serve(Default::default()).await;
    let home = tempfile::tempdir().unwrap();
    let h = home.path().to_path_buf();
    let cases = h.join("cases");
    for n in ["a", "b", "c", "d"] {
        case(&cases, n, false, "", "test -f out.txt");
    }
    case(&cases, "held", true, "", "test -f out.txt");
    std::fs::create_dir_all(h.join("ws")).unwrap();
    let start = |key: &str| {
        hal_in(
            &h,
            &url,
            &[
                "improve",
                "start",
                "--cases",
                &cases.to_string_lossy(),
                "--coach-model",
                "claude-opus-5-5",
                "--coach-base-url",
                &claude,
            ],
            &[("ANTHROPIC_API_KEY", key)],
        )
    };
    let (ok, out) = start("bad");
    assert!(
        !ok && out.contains("the coach claude-opus-5-5 doesn't answer"),
        "{out}"
    );
    assert!(
        !out.contains("started") && !out.contains("scoring"),
        "{out}"
    );

    let (ok, out) = start("good");
    assert!(ok, "{out}");
    for want in [
        "coach: claude-opus-5-5 on 127.0.0.1",
        "0.000000 → 1.000000",
        // Two requests at $0.0402: the check at the start counts too.
        "$0.08 of $5.00",
    ] {
        assert!(out.contains(want), "no {want:?} in:\n{out}");
    }
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].contains("Reply with the word") && !asked[0].contains("Write the output"));
    assert!(asked[1].contains("You improve an AI agent"));
    assert!(!asked[1].contains("HELD-SECRET"));
}

/// A case HAL took from a real turn (`capture.rs` checks that the fixture is
/// one) is listed, practised on without its answer in sight, and deleted.
#[tokio::test(flavor = "multi_thread")]
async fn a_case_from_real_work_is_practised() {
    if !hal_sandbox::available() {
        return;
    }
    let url = serve(Arc::new(Mutex::new(vec![
        "- Always write out.txt.\nChange: act",
    ])))
    .await;
    // Not under /tmp: the sandbox has its own, and the check reads the case.
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = home.path().to_path_buf();
    let from = h.join("proj");
    for d in [&from, &h.join("ws")] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(from.join("stats.py"), "# FINISHED-WORK\n").unwrap();
    // Read by the fake model in this process.
    unsafe { std::env::set_var("CAPTURED_FROM", &from) };
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/captured");
    let cases = h.join("c/hal/cases");
    for (name, held) in [("fix-median", false), ("fix-median-2", true)] {
        for f in ["task.toml", "repo/stats.py", "tests/test_stats.py"] {
            let to = cases.join(name).join(f);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(fixture.join(f), to).unwrap();
        }
        let t = cases.join(name).join("task.toml");
        let text = std::fs::read_to_string(&t).unwrap();
        std::fs::write(&t, format!("{text}held = {held}\nfrom = {from:?}\n")).unwrap();
    }
    let hal = |args: &[&str]| hal_in(&h, &url, args, &[]);
    let (ok, out) = hal(&["improve", "list"]);
    assert!(ok, "{out}");
    assert!(out.contains("for practice") && out.contains("held back for the final check"));

    let (ok, out) = hal(&["improve", "start"]);
    assert!(ok, "{out}");
    assert!(out.contains("0.000000 → 1.000000"), "{out}");
    assert!(out.contains("no worse on cases it never saw"), "{out}");

    let (ok, out) = hal(&["improve", "delete", "fix-median"]);
    assert!(ok, "{out}");
    assert!(!cases.join("fix-median").exists() && cases.join("fix-median-2").exists());
    for bad in ["../cases/fix-median-2", "fix-median", ".."] {
        assert!(!hal(&["improve", "delete", bad]).0, "{bad}");
    }
    assert!(cases.join("fix-median-2").exists());
}
