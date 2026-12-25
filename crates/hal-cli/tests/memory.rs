//! A local model that doesn't fit in memory isn't loaded.

use axum::{Json, Router, routing};
use serde_json::{Value, json};
use std::process::Command;
use std::sync::{Arc, Mutex};

#[tokio::test(flavor = "multi_thread")]
async fn a_model_too_big_for_the_memory_is_refused_and_idle_ones_make_room() {
    let asked: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
    let log = |name: &'static str| {
        let asked = asked.clone();
        routing::post(move |Json(v): Json<Value>| async move {
            asked.lock().unwrap().push((name.into(), v));
            Json(
                json!({"model_info": {"general.architecture": "x", "x.context_length": 8192,
                "x.block_count": 10, "x.attention.head_count": 8, "x.embedding_length": 512},
                "capabilities": ["tools"]}),
            )
        })
    };
    let app = Router::new()
        .route(
            "/api/version",
            routing::get(|| async { Json(json!({"version": "1"})) }),
        )
        // A million gigabytes.
        .route(
            "/api/tags",
            routing::get(|| async {
                Json(json!({"models": [{"name": "huge", "size": 1_000_000_000_000_000u64}]}))
            }),
        )
        .route(
            "/api/ps",
            routing::get(|| async {
                Json(json!({"models": [{"name": "idle", "size": 1, "size_vram": 1}]}))
            }),
        )
        .route("/api/show", log("show"))
        .route("/api/generate", log("generate"))
        .route("/api/chat", log("chat"));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let run = |free: &str| {
        Command::new(env!("CARGO_BIN_EXE_hal"))
            .args([
                "-p",
                "hi",
                "--backend",
                "local",
                "-m",
                "huge",
                "--base-url",
                &url,
            ])
            .current_dir(h)
            .env("XDG_CONFIG_HOME", h.join("c"))
            .env("XDG_DATA_HOME", h.join("d"))
            .env("XDG_STATE_HOME", h.join("s"))
            .env("XDG_CACHE_HOME", h.join("k"))
            .env("HAL_ECO_DIR", h.join("eco"))
            .env("HAL_FINDINGS_DB", h.join("f.db"))
            .env("HAL_MEMORY_WAIT_SECS", "2")
            .env("HAL_MEMORY_FREE_MIB", free)
            .env_remove("HAL_TOKEN")
            .output()
            .unwrap()
    };
    let has = |name: &str| asked.lock().unwrap().iter().any(|(n, _)| n == name);
    let o = run("8000");
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    let all = format!("{err}{}", String::from_utf8_lossy(&o.stdout));
    assert!(
        !o.status.success() && all.contains("not enough memory for huge"),
        "{all}"
    );
    assert!(!has("chat"), "it was loaded anyway");
    let unload = json!({"model": "idle", "keep_alive": 0});
    assert!(
        asked
            .lock()
            .unwrap()
            .iter()
            .any(|(n, v)| n == "generate" && *v == unload)
    );
    // The user's word counts.
    std::fs::create_dir_all(h.join("c/hal")).unwrap();
    std::fs::write(
        h.join("c/hal/config.toml"),
        "[local]\nmemory_check = false\n",
    )
    .unwrap();
    run("8000");
    assert!(has("chat"));
}
