//! Gateway end to end against Postgres and a mock Anthropic upstream.
//! Needs HALD_TEST_DATABASE_URL (a server where the user may CREATE DATABASE);
//! skipped otherwise.

use axum::Router;
use axum::http::HeaderMap;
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
    let url = match base.rsplit_once('/') {
        Some((root, _)) => format!("{root}/{name}"),
        None => return None,
    };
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

/// Mock upstream: records the headers it saw, answers with a short SSE
/// stream reporting 1000 input and 500 output tokens.
async fn mock_upstream(seen: Arc<Mutex<Vec<HeaderMap>>>) -> String {
    let app = Router::new().route(
        "/v1/messages",
        post(move |h: HeaderMap| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push(h);
                let body = [
                    json!({"type":"message_start","message":{"id":"m1","type":"message","role":"assistant","content":[],"model":"claude-opus-5-5","usage":{"input_tokens":1000,"output_tokens":1}}}),
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}),
                    json!({"type":"content_block_stop","index":0}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":500}}),
                    json!({"type":"message_stop"}),
                ]
                .iter()
                .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
                .collect::<String>();
                (
                    [("content-type", "text/event-stream"), ("request-id", "req_mock")],
                    body,
                )
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

async fn serve(state: AppState) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    format!("http://{addr}")
}

fn req() -> Value {
    json!({"model":"claude-opus-5-5","max_tokens":1024,"stream":true,
           "messages":[{"role":"user","content":"hello"}]})
}

async fn settled(pool: &PgPool) -> Vec<(String, i64)> {
    for _ in 0..50 {
        let rows: Vec<(String, i64)> =
            sqlx::query_as("SELECT status, cost_micros FROM ledger ORDER BY id")
                .fetch_all(pool)
                .await
                .unwrap();
        if rows.iter().all(|r| r.0 != "reserved") {
            return rows;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("ledger rows never settled");
}

#[tokio::test]
async fn gateway_meters_budgets_and_hides_the_org_key() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let upstream = mock_upstream(seen.clone()).await;
    let state = AppState::new(
        pool.clone(),
        Config {
            upstream,
            upstream_key: Some("sk-org-secret".into()),
        },
    );
    let base = serve(state).await;
    let http = reqwest::Client::new();

    // An admin, and a member in a team.
    let admin = db::create_user(&pool, "root@lab", "", "admin")
        .await
        .unwrap();
    let ops = db::create_team(&pool, "ops", None).await.unwrap();
    db::add_member(&pool, admin, ops, "lead").await.unwrap();
    let admin_tok = db::issue_token(&pool, admin, ops, "t", None)
        .await
        .unwrap()
        .secret;
    let post = |path: &str, tok: &str, body: Value| {
        http.post(format!("{base}{path}"))
            .header("x-api-key", tok)
            .json(&body)
            .send()
    };
    assert!(
        post(
            "/admin/users",
            &admin_tok,
            json!({"email":"Sita@Lab","role":"member"})
        )
        .await
        .unwrap()
        .status()
        .is_success()
    );
    assert!(
        post(
            "/admin/teams",
            &admin_tok,
            json!({"name":"nlp","monthly_budget_usd":5.0})
        )
        .await
        .unwrap()
        .status()
        .is_success()
    );
    assert!(
        post(
            "/admin/teams/nlp/members",
            &admin_tok,
            json!({"email":"sita@lab"})
        )
        .await
        .unwrap()
        .status()
        .is_success()
    );
    let issued: Value = post(
        "/admin/tokens",
        &admin_tok,
        json!({"email":"sita@lab","team":"nlp"}),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    let tok = issued["token"].as_str().unwrap().to_string();

    // A member can't use admin routes.
    let r = post("/admin/users", &tok, json!({"email":"x@lab"}))
        .await
        .unwrap();
    assert_eq!(r.status(), 403);

    // The stream passes through; upstream sees the org key, never the member's token.
    let r = http
        .post(format!("{base}/v1/messages"))
        .header("x-api-key", &tok)
        .header("authorization", format!("Bearer {tok}"))
        .header("anthropic-beta", "compact-2026-09-04")
        .json(&req())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["request-id"], "req_mock");
    let text = r.text().await.unwrap();
    assert!(
        text.contains("\"text\":\"hi\"") && text.contains("message_stop"),
        "{text}"
    );
    {
        let seen = seen.lock().unwrap();
        let h = &seen[0];
        assert_eq!(h["x-api-key"], "sk-org-secret");
        assert!(
            h.get("authorization").is_none(),
            "client credentials must not be forwarded"
        );
        assert_eq!(h["anthropic-beta"], "compact-2026-09-04");
        assert_eq!(h["anthropic-version"], "2023-06-01");
    }
    // Opus 5.5: 1000 in × $4 + 500 out × $20 per Mtok = 14_000 micro-dollars.
    assert_eq!(settled(&pool).await, vec![("settled".to_string(), 14_000)]);

    // Cap below what's been spent → a graceful spend_limit stop, not a retry.
    let r = http
        .put(format!("{base}/admin/budgets"))
        .header("x-api-key", &admin_tok)
        .json(&json!({"user":"sita@lab","monthly_usd":0.01}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let r = post("/v1/messages", &tok, req()).await.unwrap();
    assert_eq!(r.status(), 400);
    let body: Value = r.json().await.unwrap();
    let msg = body["error"]["message"].as_str().unwrap();
    assert!(
        msg.contains("spend_limit") && msg.contains("user sita@lab"),
        "{msg}"
    );
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "a refused request never reaches upstream"
    );

    // The member sees their own budget.
    let me: Value = http
        .get(format!("{base}/v1/hal/me"))
        .header("x-api-key", &tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["user_spent_micros"], 14_000);
    assert_eq!(me["user_cap_micros"], 10_000);
    assert_eq!(me["team_cap_micros"], 5_000_000);

    // Usage report, then revocation.
    let usage: Value = http
        .get(format!("{base}/admin/usage"))
        .header("x-api-key", &admin_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(usage[0]["email"], "sita@lab");
    assert_eq!(usage[0]["cost_micros"], 14_000);
    let handle = issued["handle"].as_str().unwrap();
    let r = http
        .delete(format!("{base}/admin/tokens/{handle}"))
        .header("x-api-key", &admin_tok)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let r = post("/v1/messages", &tok, req()).await.unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn concurrent_requests_cannot_overspend_a_cap() {
    let Some(pool) = fresh_db().await else {
        return;
    };
    let u = db::create_user(&pool, "a@lab", "", "member").await.unwrap();
    let t = db::create_team(&pool, "t", Some(50_000)).await.unwrap();
    db::add_member(&pool, u, t, "member").await.unwrap();
    let tok = db::issue_token(&pool, u, t, "", None).await.unwrap().secret;
    let p = db::authenticate(&pool, &tok).await.unwrap().unwrap();
    // 10 concurrent reservations of 20_000 against a 50_000 cap: the cap is
    // never over-reserved, and later ones are refused.
    let mut handles = Vec::new();
    for _ in 0..10 {
        let (pool, p) = (pool.clone(), p.clone());
        handles.push(tokio::spawn(async move {
            db::reserve(&pool, &p, "claude-opus-5-5", 20_000)
                .await
                .ok()
                .map(|r| r.reserved_micros)
        }));
    }
    let mut total = 0;
    let mut granted = 0;
    for h in handles {
        if let Some(r) = h.await.unwrap() {
            total += r;
            granted += 1;
        }
    }
    assert_eq!(total, 50_000, "reservations fill the cap exactly");
    assert_eq!(granted, 3, "20k + 20k + the last 10k; the rest refused");
}

#[tokio::test]
async fn hal_client_works_through_the_gateway() {
    use hal_providers::anthropic::{Anthropic, Auth};
    use hal_providers::{ErrorKind, ModelRequest, Provider};
    let Some(pool) = fresh_db().await else {
        return;
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let upstream = mock_upstream(seen.clone()).await;
    let base = serve(AppState::new(
        pool.clone(),
        Config {
            upstream,
            upstream_key: Some("sk-org-secret".into()),
        },
    ))
    .await;
    let u = db::create_user(&pool, "ram@lab", "", "member")
        .await
        .unwrap();
    let t = db::create_team(&pool, "vision", None).await.unwrap();
    db::add_member(&pool, u, t, "member").await.unwrap();
    let tok = db::issue_token(&pool, u, t, "", None).await.unwrap().secret;

    // HAL's client sends the virtual token as Bearer, exactly as `hal login` sets it up.
    let client = Anthropic::new(&base, Auth::Bearer(tok));
    let mut req = ModelRequest::new("claude-opus-5-5");
    req.max_tokens = 1024;
    req.messages = vec![hal_proto::Message::user_text("hello")];
    let sink = |_d: hal_proto::StreamDelta| {};
    let turn = client.send(&req, &sink).await.expect("gateway call");
    assert_eq!(turn.message.text(), "hi");
    assert_eq!(
        (turn.usage.input_tokens, turn.usage.output_tokens),
        (1000, 500)
    );

    // Exhausted budget → the client classifies it as SpendLimit (no retry).
    db::set_user_cap(&pool, u, Some(1)).await.unwrap();
    let _ = settled(&pool).await;
    let err = client.send(&req, &sink).await.unwrap_err();
    assert_eq!(err.kind, ErrorKind::SpendLimit, "{}", err.message);
}

#[tokio::test]
async fn guests_expire_get_short_tokens_and_no_lab_claude() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let upstream = mock_upstream(seen.clone()).await;
    let state = AppState::new(
        pool.clone(),
        Config {
            upstream,
            upstream_key: Some("sk-org-secret".into()),
        },
    );
    let base = serve(state).await;
    let http = reqwest::Client::new();
    let admin = db::create_user(&pool, "root@lab", "", "admin")
        .await
        .unwrap();
    let ops = db::create_team(&pool, "ops", None).await.unwrap();
    db::add_member(&pool, admin, ops, "lead").await.unwrap();
    let admin_tok = db::issue_token(&pool, admin, ops, "t", None)
        .await
        .unwrap()
        .secret;

    // A guest account always ends, even when created without a date.
    let guest = db::create_user(&pool, "visitor@uni.edu", "", "guest")
        .await
        .unwrap();
    db::add_member(&pool, guest, ops, "member").await.unwrap();
    let end: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT expires_at FROM users WHERE id = $1")
            .bind(guest)
            .fetch_one(&pool)
            .await
            .unwrap();
    let days = (end.unwrap() - chrono::Utc::now()).num_days();
    assert!((13..=14).contains(&days), "{days}");
    // The schema refuses a guest without an end date.
    assert!(
        sqlx::query("UPDATE users SET expires_at = NULL WHERE id = $1")
            .bind(guest)
            .execute(&pool)
            .await
            .is_err()
    );

    // Invites become 8-hour tokens; asking for 90 days doesn't help.
    let (code, _) = db::create_invite(&pool, guest, ops, admin, 90)
        .await
        .unwrap();
    let r: Value = http
        .post(format!("{base}/auth/invite"))
        .json(&json!({"code": code}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["role"], "guest");
    let tok = r["token"].as_str().unwrap().to_string();
    let exp: chrono::DateTime<chrono::Utc> = r["expires_at"].as_str().unwrap().parse().unwrap();
    let hours = (exp - chrono::Utc::now()).num_minutes() as f64 / 60.0;
    assert!(hours > 7.9 && hours <= 8.0, "{hours}");
    // Admin-issued guest tokens are capped the same way.
    let t = db::issue_token(&pool, guest, ops, "x", None).await.unwrap();
    let e: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT expires_at FROM tokens WHERE prefix = $1")
            .bind(&t.handle)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!((e.unwrap() - chrono::Utc::now()).num_hours() < 8);

    // /v1/hal/me tells the client it's a guest without lab Claude.
    let me: Value = http
        .get(format!("{base}/v1/hal/me"))
        .header("x-api-key", &tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["role"], "guest");
    assert_eq!(me["claude_access"], false);
    assert!(me["account_expires_at"].is_string());

    // No lab Claude for guests: refused before any upstream call or ledger row.
    let resp = http
        .post(format!("{base}/v1/messages"))
        .header("x-api-key", &tok)
        .json(&req())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["type"], "permission_error");
    assert!(seen.lock().unwrap().is_empty());
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);

    // An admin can allow it.
    let ok = http
        .put(format!("{base}/admin/users/claude"))
        .header("x-api-key", &admin_tok)
        .json(&json!({"email":"visitor@uni.edu","allow":true}))
        .send()
        .await
        .unwrap();
    assert!(ok.status().is_success());
    let resp = http
        .post(format!("{base}/v1/messages"))
        .header("x-api-key", &tok)
        .json(&req())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let _ = resp.text().await;

    // When the account ends, its tokens stop working.
    sqlx::query("UPDATE users SET expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(guest)
        .execute(&pool)
        .await
        .unwrap();
    let resp = http
        .get(format!("{base}/v1/hal/me"))
        .header("x-api-key", &tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

#[tokio::test]
async fn session_sync_is_idempotent_gapless_and_team_scoped() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let state = AppState::new(
        pool.clone(),
        Config {
            upstream: "http://127.0.0.1:9".into(),
            upstream_key: None,
        },
    );
    let base = serve(state).await;
    let http = reqwest::Client::new();
    let nlp = db::create_team(&pool, "nlp", None).await.unwrap();
    let ops = db::create_team(&pool, "ops", None).await.unwrap();
    let mk = |email: &'static str, role: &'static str| {
        let pool = pool.clone();
        async move { db::create_user(&pool, email, "", role).await.unwrap() }
    };
    let sita = mk("sita@lab", "member").await;
    let lead = mk("lead@lab", "member").await;
    let ram = mk("ram@lab", "member").await;
    let guest = mk("visitor@uni", "guest").await;
    db::add_member(&pool, sita, nlp, "member").await.unwrap();
    db::add_member(&pool, lead, nlp, "lead").await.unwrap();
    db::add_member(&pool, ram, ops, "member").await.unwrap();
    db::add_member(&pool, guest, nlp, "member").await.unwrap();
    let tok = |u, t| {
        let pool = pool.clone();
        async move { db::issue_token(&pool, u, t, "", None).await.unwrap().secret }
    };
    let (sita_t, lead_t, ram_t, guest_t) = (
        tok(sita, nlp).await,
        tok(lead, nlp).await,
        tok(ram, ops).await,
        tok(guest, nlp).await,
    );
    let line = |i: i64| {
        json!({"ts": "2026-12-02T10:00:00Z", "type": if i == 0 { "meta" } else { "message" }, "n": i,
               "message": {"role": "user", "content": [{"type": "text", "text": format!("line {i} नमस्ते")}]}})
    };
    let send = |t: String, id: &'static str, from: i64, n: i64| {
        let http = http.clone();
        let url = format!("{base}/v1/hal/sessions/{id}/events");
        async move {
            let records: Vec<Value> = (from..from + n).map(line).collect();
            http.post(url)
                .header("x-api-key", t)
                .json(&json!({"from": from, "records": records, "workspace": "agentic_harness", "model": "qwen3:8b"}))
                .send()
                .await
                .unwrap()
        }
    };
    let stored = |r: reqwest::Response| async move {
        let s = r.status().as_u16();
        let v: Value = r.json().await.unwrap();
        (s, v["stored"].as_i64().unwrap_or(-1))
    };
    let id = "20261202-101500-a1b2c3";
    assert_eq!(stored(send(sita_t.clone(), id, 0, 3).await).await, (200, 3));
    // A retry of the same batch, and an overlapping one, store nothing twice.
    assert_eq!(stored(send(sita_t.clone(), id, 0, 3).await).await, (200, 3));
    assert_eq!(stored(send(sita_t.clone(), id, 2, 3).await).await, (200, 5));
    // A batch past the end is refused with where to resend from.
    assert_eq!(stored(send(sita_t.clone(), id, 9, 1).await).await, (409, 5));
    let rows: Vec<(i64, String, Value)> = sqlx::query_as(
        "SELECT e.seq, e.kind, e.body FROM session_events e JOIN sessions s ON s.id = e.session_id
          WHERE s.client_id = $1 ORDER BY e.seq",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 5);
    for (i, (seq, kind, body)) in rows.iter().enumerate() {
        assert_eq!(*seq, i as i64, "lines are stored at their own numbers");
        assert_eq!(body, &line(i as i64), "bodies round-trip exactly");
        assert_eq!(kind, if i == 0 { "meta" } else { "message" });
    }
    // The same client id from another user is a different session.
    assert_eq!(stored(send(ram_t.clone(), id, 0, 1).await).await, (200, 1));
    // Guests don't sync; bad ids are refused.
    assert_eq!(send(guest_t.clone(), "g1", 0, 1).await.status(), 403);
    assert_eq!(
        send(sita_t.clone(), "../etc", 0, 1).await.status().as_u16() / 100,
        4
    );

    let list = |t: String| {
        let http = http.clone();
        let url = format!("{base}/v1/hal/sessions");
        async move {
            let v: Vec<Value> = http
                .get(url)
                .header("x-api-key", t)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let mut e: Vec<String> = v
                .iter()
                .map(|r| r["email"].as_str().unwrap().to_string())
                .collect();
            e.sort();
            e
        }
    };
    assert_eq!(list(sita_t).await, vec!["sita@lab"], "own sessions");
    assert_eq!(
        list(lead_t).await,
        vec!["sita@lab"],
        "a lead sees their team's"
    );
    assert_eq!(list(ram_t).await, vec!["ram@lab"], "not another team's");

    // Retention drops sessions idle for more than 30 days.
    sqlx::query(
        "UPDATE sessions SET last_event_at = now() - interval '31 days' WHERE user_id = $1",
    )
    .bind(ram)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(db::purge_old_sessions(&pool).await.unwrap(), 1);
}
