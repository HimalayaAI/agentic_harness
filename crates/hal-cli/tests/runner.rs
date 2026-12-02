//! A job runs unattended end to end (findings/00 §12 week 6 exit check):
//! real hald on Postgres, a scripted Anthropic upstream, a real git repo,
//! and the real `hal runner --once` and `hal attach` binaries. Skipped
//! without HALD_TEST_DATABASE_URL or bubblewrap.

use axum::Router;
use axum::routing::post;
use hald::{AppState, Config, MIGRATOR, db, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::process::Command;
use std::sync::{Arc, Mutex};

async fn fresh_db() -> Option<PgPool> {
    let base = std::env::var("HALD_TEST_DATABASE_URL").ok()?;
    let admin = PgPool::connect(&base).await.ok()?;
    let name = format!("hald_test_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&admin)
        .await
        .ok()?;
    let url = format!("{}/{name}", base.rsplit_once('/')?.0);
    let pool = PgPool::connect(&url).await.ok()?;
    MIGRATOR.run(&pool).await.unwrap();
    Some(pool)
}

fn sse(events: &[Value]) -> String {
    events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect()
}

fn start(i: usize) -> Value {
    json!({"type":"message_start","message":{"id":format!("m{i}"),"type":"message","role":"assistant","content":[],
           "model":"claude-opus-5-5","usage":{"input_tokens":800,"output_tokens":1}}})
}

/// Turn 1 writes a file; every later turn says it's done.
async fn upstream(calls: Arc<Mutex<u32>>) -> String {
    let app = Router::new().route(
        "/v1/messages",
        post(move || {
            let calls = calls.clone();
            async move {
                let n = {
                    let mut c = calls.lock().unwrap();
                    *c += 1;
                    *c
                };
                let body = if n == 1 {
                    let input = json!({"path": "REPORT.md", "content": "eval: 8/10 passed\n"}).to_string();
                    sse(&[
                        start(1),
                        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"write_file","input":{}}}),
                        json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input}}),
                        json!({"type":"content_block_stop","index":0}),
                        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":40}}),
                        json!({"type":"message_stop"}),
                    ])
                } else {
                    sse(&[
                        start(n as usize),
                        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Eval finished: 8/10 passed. Report in REPORT.md."}}),
                        json!({"type":"content_block_stop","index":0}),
                        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":20}}),
                        json!({"type":"message_stop"}),
                    ])
                };
                ([("content-type", "text/event-stream")], body)
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

// Multi-threaded: the hal binaries run as blocking child processes while
// the in-process gateway keeps serving them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scheduled_job_runs_unattended_and_reports() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    if !hal_sandbox::available() {
        eprintln!("bubblewrap not available; skipping");
        return;
    }
    let calls = Arc::new(Mutex::new(0));
    let state = AppState::new(
        pool.clone(),
        Config {
            upstream: upstream(calls.clone()).await,
            upstream_key: Some("sk-org".into()),
        },
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });

    // A repo the job works on.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("evals");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("README.md"), "evals\n").unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "init"]);

    let nlp = db::create_team(&pool, "nlp", Some(10_000_000))
        .await
        .unwrap();
    let ops = db::create_team(&pool, "ops", None).await.unwrap();
    let sita = db::create_user(&pool, "sita@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&pool, sita, nlp, "member").await.unwrap();
    let sita_t = db::issue_token(&pool, sita, nlp, "", None)
        .await
        .unwrap()
        .secret;
    let runner = db::create_user(&pool, "runner-1@lab", "", "runner")
        .await
        .unwrap();
    db::add_member(&pool, runner, ops, "member").await.unwrap();
    let runner_t = db::issue_token(&pool, runner, ops, "", None)
        .await
        .unwrap()
        .secret;

    // An isolated home: nothing from the developer's own config leaks in.
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let hal = |tok: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_hal"))
            .args(args)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("HAL_GATEWAY_URL", &gw)
            .env("HAL_TOKEN", tok)
            .env_remove("ANTHROPIC_API_KEY")
            .output()
            .unwrap()
    };
    let repo_url = format!("file://{}", repo.display());
    let o = hal(
        &sita_t,
        &[
            "jobs",
            "add",
            "nightly-eval",
            "--prompt",
            "run the evals and write REPORT.md",
            "--repo",
            &repo_url,
            "--cron",
            "0 2 * * *",
            "--budget",
            "1",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    // The schedule fires (as hald's scheduler would at 02:00).
    let next: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT next_run_at FROM jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(hald::jobs::schedule_due(&pool, next).await.unwrap(), 1);
    let run: uuid::Uuid = sqlx::query_scalar("SELECT id FROM job_runs")
        .fetch_one(&pool)
        .await
        .unwrap();

    // A runner takes it and runs it with nobody watching.
    let o = hal(&runner_t, &["runner", "--once"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(err.contains(&format!("run {run}: done")), "{err}");

    let (status, outcome): (String, Value) =
        sqlx::query_as("SELECT status, outcome FROM job_runs WHERE id = $1")
            .bind(run)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "done", "{outcome}");
    assert_eq!(
        outcome["summary"],
        "Eval finished: 8/10 passed. Report in REPORT.md."
    );
    assert_eq!(outcome["facts"]["changed"], json!(["REPORT.md"]));
    assert!(outcome["cost_usd"].as_f64().unwrap() > 0.0);
    // Billed to the job owner's team through the gateway, then the token died.
    let billed: Vec<(uuid::Uuid, uuid::Uuid, String)> =
        sqlx::query_as("SELECT user_id, team_id, status FROM ledger")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(
        billed.len() >= 2
            && billed
                .iter()
                .all(|b| b.0 == sita && b.1 == nlp && b.2 == "settled"),
        "{billed:?}"
    );
    let live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tokens WHERE name LIKE 'job run %' AND revoked_at IS NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(live, 0);

    // Its output can be replayed, and the owner was told.
    let o = hal(&sita_t, &["attach", &run.to_string()]);
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(o.status.success(), "{err}");
    assert!(out.contains("8/10 passed"), "{out}");
    assert!(
        err.contains("REPORT.md") && err.contains("run done"),
        "{err}"
    );
    let o = hal(&sita_t, &["jobs", "inbox"]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("nightly-eval") && out.contains("done") && out.contains("8/10 passed"),
        "{out}"
    );
    // Nothing queued now.
    let o = hal(&runner_t, &["runner", "--once"]);
    assert!(String::from_utf8_lossy(&o.stderr).contains("nothing queued"));
}
