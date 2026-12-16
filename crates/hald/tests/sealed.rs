//! The sealed Safety team (findings/06 §5.6) with a real second database
//! (skipped without HALD_TEST_DATABASE_URL): its Commons and sessions live
//! only there, shared knowledge reaches it only as VERIFY, and nothing
//! about it lands in the shared database.

use hald::{AppState, Config, MIGRATOR, db, improve, router};
use serde_json::{Value, json};
use sqlx::PgPool;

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

async fn serve(state: AppState) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    base
}

#[tokio::test]
async fn sealed_team_data_never_reaches_the_shared_database() {
    let (Some(shared), Some(sealed)) = (fresh_db().await, fresh_db().await) else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let cfg = || Config {
        upstream: "http://127.0.0.1:9".into(),
        upstream_key: None,
    };
    // Identity lives in the shared database.
    let nlp = db::create_team(&shared, "nlp", None).await.unwrap();
    let safety = db::create_team(&shared, "safety", None).await.unwrap();
    sqlx::query("UPDATE teams SET sealed = true WHERE id = $1")
        .bind(safety)
        .execute(&shared)
        .await
        .unwrap();
    let mira = db::create_user(&shared, "mira@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&shared, mira, safety, "member")
        .await
        .unwrap();
    db::add_member(&shared, mira, nlp, "member").await.unwrap();
    let mira_t = db::issue_token(&shared, mira, safety, "", None)
        .await
        .unwrap()
        .secret; // acts in safety
    let sita = db::create_user(&shared, "sita@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&shared, sita, nlp, "member").await.unwrap();
    let sita_t = db::issue_token(&shared, sita, nlp, "", None)
        .await
        .unwrap()
        .secret;
    let lead = db::create_user(&shared, "lead@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&shared, lead, nlp, "lead").await.unwrap();
    let lead_t = db::issue_token(&shared, lead, nlp, "", None)
        .await
        .unwrap()
        .secret;

    let http = reqwest::Client::new();
    let call = |base: &str, tok: &str, path: &str, body: Value| {
        let r = http
            .post(format!("{base}{path}"))
            .header("x-api-key", tok)
            .json(&body)
            .send();
        async move {
            let r = r.await.unwrap();
            (
                r.status().as_u16(),
                r.json::<Value>().await.unwrap_or(Value::Null),
            )
        }
    };
    let finding = |title: &str, q: &str| {
        json!({"title": title, "question": q, "body": format!("{title}: details"),
        "kind": "analysis", "context_key": {"repo": "lab/x"}, "provenance": {"s": 1}})
    };

    // ---- no sealed database configured: the sealed team fails closed.
    let base = serve(AppState::new(shared.clone(), cfg())).await;
    let (s, e) = call(
        &base,
        &mira_t,
        "/v1/hal/commons/findings",
        finding("Jailbreak eval", "jailbreak success rate?"),
    )
    .await;
    assert_eq!(s, 503, "{e}");
    let (s, _) = call(
        &base,
        &mira_t,
        "/v1/hal/sessions/s1/events",
        json!({"from": 0, "records": [{"type": "meta"}]}),
    )
    .await;
    assert_eq!(s, 503);

    // ---- with one: everything sealed lands there and only there.
    let mut state = AppState::new(shared.clone(), cfg());
    state.sealed = Some(sealed.clone());
    let base = serve(state).await;
    let (s, f) = call(
        &base,
        &mira_t,
        "/v1/hal/commons/findings",
        finding(
            "Jailbreak eval",
            "What is the jailbreak success rate on model X?",
        ),
    )
    .await;
    assert_eq!(s, 200, "{f}");
    let sid = f["id"].as_str().unwrap().to_string();
    call(
        &base,
        &mira_t,
        &format!("/v1/hal/commons/findings/{sid}/confirm"),
        json!({}),
    )
    .await;
    let in_sealed: i64 = sqlx::query_scalar("SELECT count(*) FROM findings")
        .fetch_one(&sealed)
        .await
        .unwrap();
    let in_shared: i64 = sqlx::query_scalar("SELECT count(*) FROM findings")
        .fetch_one(&shared)
        .await
        .unwrap();
    assert_eq!((in_sealed, in_shared), (1, 0));
    // Identity was mirrored in; events stay inside too.
    let ev_sealed: i64 = sqlx::query_scalar("SELECT count(*) FROM commons_events")
        .fetch_one(&sealed)
        .await
        .unwrap();
    assert!(ev_sealed >= 1);
    let (s, _) = call(&base, &mira_t, "/v1/hal/sessions/s-safety/events",
        json!({"from": 0, "records": [{"type": "meta"}, {"type": "message", "text": "red-team notes"}]})).await;
    assert_eq!(s, 200);
    let sess_sealed: i64 = sqlx::query_scalar("SELECT count(*) FROM session_events")
        .fetch_one(&sealed)
        .await
        .unwrap();
    let sess_shared: i64 = sqlx::query_scalar("SELECT count(*) FROM session_events")
        .fetch_one(&shared)
        .await
        .unwrap();
    assert_eq!(
        (sess_sealed, sess_shared),
        (2, 0),
        "sealed transcripts stay sealed"
    );

    // ---- a verified shared finding in nlp (Mira is also in nlp).
    let (_, g) = call(
        &base,
        &sita_t,
        "/v1/hal/commons/findings",
        finding("Tokenizer fertility", "What is the tokenizer fertility?"),
    )
    .await;
    let gid = g["id"].as_str().unwrap().to_string();
    call(
        &base,
        &sita_t,
        &format!("/v1/hal/commons/findings/{gid}/confirm"),
        json!({}),
    )
    .await;
    call(
        &base,
        &lead_t,
        &format!("/v1/hal/commons/findings/{gid}/verify"),
        json!({}),
    )
    .await;
    // Outside: nlp can't see the sealed finding at all.
    let (_, r) = call(
        &base,
        &sita_t,
        "/v1/hal/commons/search",
        json!({"query": "jailbreak success rate"}),
    )
    .await;
    assert!(r["candidates"].as_array().unwrap().is_empty(), "{r}");
    let r = http
        .get(format!("{base}/v1/hal/commons/findings/{sid}"))
        .header("x-api-key", &sita_t)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    // Inside: the shared t3 finding is readable, but only ever VERIFY, and
    // the shared database records nothing about the sealed query.
    let ev_before: i64 = sqlx::query_scalar("SELECT count(*) FROM commons_events")
        .fetch_one(&shared)
        .await
        .unwrap();
    let (_, r) = call(
        &base,
        &mira_t,
        "/v1/hal/commons/search",
        json!({"query": "What is the tokenizer fertility?", "context_key": {"repo": "lab/x"}}),
    )
    .await;
    let shared_hit = r["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == json!(gid))
        .cloned()
        .unwrap();
    assert_eq!(shared_hit["origin"], "shared");
    assert_eq!(shared_hit["decision"], "verify");
    assert_ne!(r["decision"], "reuse");
    let ev_after: i64 = sqlx::query_scalar("SELECT count(*) FROM commons_events")
        .fetch_one(&shared)
        .await
        .unwrap();
    assert_eq!(
        ev_before, ev_after,
        "no shared audit row about a sealed search"
    );
    let hits: i32 = sqlx::query_scalar("SELECT hits FROM findings WHERE id = $1::uuid")
        .bind(&gid)
        .fetch_one(&shared)
        .await
        .unwrap();
    assert_eq!(hits, 0);
    // Its own sealed finding comes from the sealed database.
    let (_, r) = call(
        &base,
        &mira_t,
        "/v1/hal/commons/search",
        json!({"query": "jailbreak success rate"}),
    )
    .await;
    assert_eq!(r["candidates"][0]["id"], json!(sid));

    // ---- no path out: the sealed team can't share org-wide or by grant.
    assert!(
        sqlx::query("UPDATE findings SET visibility = 'org' WHERE id = $1::uuid")
            .bind(&sid)
            .execute(&sealed)
            .await
            .is_err()
    );
    // Dreams stay on their side.
    assert_eq!(
        improve::dream_due_in(&shared, None, false).await.unwrap(),
        0
    );
    let shared_runs: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT team_id FROM dream_runs")
        .fetch_all(&shared)
        .await
        .unwrap();
    assert!(
        !shared_runs.contains(&safety),
        "no shared dream over the sealed team"
    );
    improve::dream_due_in(&sealed, None, true).await.unwrap();
    let sealed_runs: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT team_id FROM dream_runs")
        .fetch_all(&sealed)
        .await
        .unwrap();
    assert_eq!(sealed_runs, vec![safety]);
}
