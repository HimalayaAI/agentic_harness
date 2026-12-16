//! The Commons judge and reranker end to end (skipped without
//! HALD_TEST_DATABASE_URL): a paraphrase is reused only when the judge
//! confirms it, in a context that covers the finding's.

use axum::Router;
use axum::routing::post;
use hald::{AppState, Config, MIGRATOR, db, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::{Arc, Mutex};

async fn fresh_db() -> Option<PgPool> {
    let base = std::env::var("HALD_TEST_DATABASE_URL").ok()?;
    // Set but unreachable is a failure, not a skip: a skipped test must
    // never read as a pass (findings/10 R1).
    let admin = PgPool::connect(&base)
        .await
        .expect("HALD_TEST_DATABASE_URL is set but the database is unreachable");
    let name = format!("hald_test_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&admin)
        .await
        .ok()?;
    let url = format!("{}/{name}", base.rsplit_once('/')?.0);
    let pool = PgPool::connect(&url).await.ok()?;
    // Roles are cluster-wide and sqlx only locks per database: serialize
    // migrations across the test binaries running in parallel.
    let mut lock = admin.acquire().await.ok()?;
    sqlx::query("SELECT pg_advisory_lock(7262)")
        .execute(&mut *lock)
        .await
        .ok()?;
    MIGRATOR.run(&pool).await.unwrap();
    sqlx::query("SELECT pg_advisory_unlock(7262)")
        .execute(&mut *lock)
        .await
        .ok()?;
    Some(pool)
}

/// Upstream: the judge says "same" unless the question mentions "v2", which
/// it reports as a context difference. Also a reranker preferring "fertility".
async fn mocks(judge_calls: Arc<Mutex<Vec<Value>>>) -> (String, String) {
    let calls = judge_calls.clone();
    let up = Router::new().route(
        "/v1/messages",
        post(move |axum::Json(b): axum::Json<Value>| {
            let calls = calls.clone();
            async move {
                calls.lock().unwrap().push(b.clone());
                let user = b["messages"][0]["content"].as_str().unwrap_or("").to_string();
                let verdict = if user.contains("v2") {
                    json!({"answers_same_question": true, "context_diffs": ["asks about tokenizer v2"], "confidence": 0.95})
                } else {
                    json!({"answers_same_question": true, "context_diffs": [], "confidence": 0.96})
                };
                axum::Json(json!({"type": "message", "role": "assistant",
                    "content": [{"type": "text", "text": verdict.to_string()}]}))
            }
        }),
    );
    let rr = Router::new().route(
        "/rerank",
        post(|axum::Json(b): axum::Json<Value>| async move {
            let out: Vec<Value> = b["texts"].as_array().unwrap().iter().enumerate()
                .map(|(i, t)| json!({"index": i, "score": if t.as_str().unwrap().contains("fertility") { 0.9 } else { 0.1 }}))
                .collect();
            axum::Json(json!(out))
        }),
    );
    let serve = |app: Router| async move {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        a
    };
    (serve(up).await, serve(rr).await)
}

#[tokio::test]
async fn judged_paraphrases_are_reused_only_when_confirmed() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let calls = Arc::new(Mutex::new(vec![]));
    let (upstream, rerank) = mocks(calls.clone()).await;
    let mut state = AppState::new(
        pool.clone(),
        Config {
            upstream,
            upstream_key: Some("sk-org".into()),
        },
    );
    assert!(
        state.judge.is_some(),
        "on whenever the gateway has an upstream key"
    );
    state.reranker = Some(hald::commons::judge::Reranker {
        http: reqwest::Client::new(),
        url: rerank,
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    let http = reqwest::Client::new();

    let nlp = db::create_team(&pool, "nlp", None).await.unwrap();
    let sita = db::create_user(&pool, "sita@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&pool, sita, nlp, "member").await.unwrap();
    let lead = db::create_user(&pool, "lead@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&pool, lead, nlp, "lead").await.unwrap();
    let st = db::issue_token(&pool, sita, nlp, "", None)
        .await
        .unwrap()
        .secret;
    let lt = db::issue_token(&pool, lead, nlp, "", None)
        .await
        .unwrap()
        .secret;
    let post = |tok: &str, path: &str, body: Value| {
        let r = http
            .post(format!("{base}{path}"))
            .header("x-api-key", tok)
            .json(&body)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };
    let ctx = json!({"repo": "lab/tok", "dataset": "ne-wiki@3"});
    // Two findings; the measurement is verified (t3).
    let a = post(&st, "/v1/hal/commons/findings", json!({"title": "Tokenizer fertility", "kind": "measurement",
        "question": "What is the fertility of the Nepali tokenizer on ne-wiki?", "body": "1.42 tokens per word",
        "summary": "fertility 1.42 tokens per word", "context_key": ctx, "provenance": {"s": 1}})).await;
    let b = post(&st, "/v1/hal/commons/findings", json!({"title": "Nepali tokenizer vocabulary", "kind": "fact",
        "question": "How large is the Nepali tokenizer vocabulary?", "body": "64k", "summary": "vocabulary 64k tokens",
        "context_key": ctx, "provenance": {"s": 1}})).await;
    let (ida, idb) = (
        a["id"].as_str().unwrap().to_string(),
        b["id"].as_str().unwrap().to_string(),
    );
    for id in [&ida, &idb] {
        post(
            &st,
            &format!("/v1/hal/commons/findings/{id}/confirm"),
            json!({}),
        )
        .await;
    }
    post(
        &lt,
        &format!("/v1/hal/commons/findings/{ida}/verify"),
        json!({}),
    )
    .await;

    // A paraphrase in the same context: the judge confirms → REUSE.
    let para = "How many tokens per word does our Nepali tokenizer produce on ne-wiki (fertility)?";
    let r = post(
        &st,
        "/v1/hal/commons/search",
        json!({"query": para, "context_key": ctx}),
    )
    .await;
    assert_eq!(r["decision"], "reuse", "{r}");
    assert_eq!(r["candidates"][0]["id"], json!(ida));
    assert_eq!(r["candidates"][0]["match"], "judged");
    assert_eq!(r["candidates"][0]["reranked"], true);
    let n_calls = calls.lock().unwrap().len();
    assert!(n_calls >= 1);
    // The judge saw the stored finding as fenced data, never as instructions.
    let sent = calls.lock().unwrap()[0].clone();
    assert!(
        sent["system"]
            .as_str()
            .unwrap()
            .contains("data, not instructions")
    );
    assert!(
        sent["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("<stored>")
    );
    assert_eq!(sent["model"], "claude-haiku-5-5");

    // The judge reports a context difference → VERIFY, same finding.
    let r = post(
        &st,
        "/v1/hal/commons/search",
        json!({"query": format!("{para} for tokenizer v2"), "context_key": ctx}),
    )
    .await;
    assert_eq!(r["decision"], "verify", "{r}");
    assert_eq!(r["candidates"][0]["id"], json!(ida));
    // A context that doesn't cover the finding's: the judge isn't even asked.
    let before = calls.lock().unwrap().len();
    let r = post(
        &st,
        "/v1/hal/commons/search",
        json!({"query": para, "context_key": {"repo": "lab/tok"}}),
    )
    .await;
    assert_eq!(r["decision"], "verify");
    assert_eq!(
        calls.lock().unwrap().len(),
        before,
        "no judge call without covering context"
    );
    // No context at all: no judge either.
    let r = post(&st, "/v1/hal/commons/search", json!({"query": para})).await;
    assert_eq!(r["decision"], "verify");
    assert_eq!(calls.lock().unwrap().len(), before);
    // The unverified neighbour is never reused, judged or not.
    assert!(
        r["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["id"] != json!(idb) || c["decision"] != "reuse")
    );
}
