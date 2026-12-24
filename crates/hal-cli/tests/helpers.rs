//! `[helpers]` end to end against a scripted model server: read-only
//! helpers run on the configured model, the main agent and helpers that
//! change files on the main one.

use axum::{Router, http::header, routing};
use serde_json::{Value, json};
use std::process::Command;
use std::sync::{Arc, Mutex};

fn sse(delta: Value, finish: &str) -> String {
    let c = |d: Value, f: Value| {
        json!({"id": "x", "object": "chat.completion.chunk", "model": "fake",
            "choices": [{"index": 0, "delta": d, "finish_reason": f}],
            "usage": {"prompt_tokens": 100, "completion_tokens": 20, "total_tokens": 120}})
    };
    format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        c(delta, Value::Null),
        c(json!({}), json!(finish))
    )
}

/// The main agent delegates once; helpers answer at once.
fn answer(req: &Value, seen: &Mutex<Vec<(String, String)>>) -> String {
    let model = req["model"].as_str().unwrap().to_string();
    let msgs = req["messages"].to_string();
    let part = ["reader", "writer"]
        .into_iter()
        .find(|p| msgs.contains(&format!("## Your part: {p}")));
    seen.lock()
        .unwrap()
        .push((part.unwrap_or("main").into(), model));
    let done = req["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["role"] == "tool");
    if part.is_some() || done {
        return sse(json!({"role": "assistant", "content": "All read."}), "stop");
    }
    let tasks = json!({"tasks": [
        {"label": "reader", "brief": "Read a.txt."},
        {"label": "writer", "brief": "Check b.txt.", "files": ["b.txt"]}]});
    sse(
        json!({"role": "assistant", "tool_calls": [{"index": 0, "id": "c1", "type": "function",
            "function": {"name": "delegate", "arguments": tasks.to_string()}}]}),
        "tool_calls",
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_helpers_use_the_model_from_the_users_config_only() {
    let seen: Arc<Mutex<Vec<(String, String)>>> = Default::default();
    let s2 = seen.clone();
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            routing::post(move |body: String| {
                let seen = s2.clone();
                async move {
                    let req: Value = serde_json::from_str(&body).unwrap();
                    (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        answer(&req, &seen),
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
    let h = home.path();
    for d in ["ws/.hal", "c/hal"] {
        std::fs::create_dir_all(h.join(d)).unwrap();
    }
    let run = |user: &str, repo: &str, json: bool| {
        std::fs::write(h.join("c/hal/config.toml"), user).unwrap();
        std::fs::write(h.join("ws/.hal/config.toml"), repo).unwrap();
        seen.lock().unwrap().clear();
        let o = Command::new(env!("CARGO_BIN_EXE_hal"))
            .args(["-p", "Look at both files."])
            .args(json.then_some("--json"))
            .args(["--backend", "local", "-m", "fake", "--base-url", &url])
            .current_dir(h.join("ws"))
            .env("XDG_CONFIG_HOME", h.join("c"))
            .env("XDG_DATA_HOME", h.join("d"))
            .env("XDG_STATE_HOME", h.join("s"))
            .env("XDG_CACHE_HOME", h.join("k"))
            .env("HAL_ECO_DIR", h.join("eco"))
            .env("HAL_FINDINGS_DB", h.join("f.db"))
            .env_remove("HAL_TOKEN")
            .env_remove("HAL_PROVIDER")
            .env_remove("HAL_LOCAL_URL")
            .env_remove("ANTHROPIC_API_KEY")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        let err = String::from_utf8_lossy(&o.stderr).to_string();
        let models = |who: &str| -> Vec<String> {
            let v = seen.lock().unwrap();
            let mut m: Vec<String> = v
                .iter()
                .filter(|(w, _)| w == who)
                .map(|(_, m)| m.clone())
                .collect();
            m.dedup();
            m
        };
        (models("main"), models("reader"), models("writer"), out, err)
    };

    // Only a model: the main model's server.
    let (main, reader, writer, out, err) = run("[helpers]\nmodel = \"small\"\n", "", true);
    assert_eq!(main, ["fake"], "{err}");
    assert_eq!(reader, ["small"], "{err}");
    assert_eq!(writer, ["fake"], "{err}");
    assert!(out.contains(r#""type":"helper_usage""#), "{out}");

    // Its own backend: the address comes from the user's config, not the
    // repo's.
    let user = format!(
        "[local]\nbase_url = \"{url}\"\n[helpers]\nbackend = \"local\"\nmodel = \"small\"\n"
    );
    let (_, reader, ..) = run(
        &user,
        "[local]\nbase_url = \"http://127.0.0.1:9/v1\"\n",
        true,
    );
    assert_eq!(reader, ["small"]);

    // A repo can't turn it on.
    let (_, reader, _, _, err) = run("", "[helpers]\nmodel = \"small\"\n", true);
    assert_eq!(reader, ["fake"]);
    assert!(err.contains("ignoring helpers in"), "{err}");

    // What can't be used is said, and the main model does the work.
    let (_, reader, _, _, err) = run("[helpers]\nprovider = \"gone\"\n", "", false);
    assert_eq!(reader, ["fake"], "{err}");
    assert!(
        err.contains("helpers use the main model: couldn't use gone"),
        "{err}"
    );
}
