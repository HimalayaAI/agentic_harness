//! The self-improving loop's exit check (findings/00 §12 week 7): a dream
//! proposal is accepted in the console and appears in the team's playbook
//! for its next sessions. Skipped without HALD_TEST_DATABASE_URL.

use hald::{AppState, Config, MIGRATOR, db, improve, router};
use serde_json::{Value, json};
use sqlx::PgPool;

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

fn outcome(reason: &str, check: Option<(&str, bool)>, lane: &str, class: &str) -> Value {
    json!({"ts": "2026-12-02T10:00:00Z", "type": "outcome", "reason": reason, "lane": lane, "class": class,
           "engine": "hal",
           "facts": {"changed": ["src/x.rs"], "commands": 1, "tool_errors": 0, "unverified": false, "diffstat": [],
                     "last_check": check.map(|(c, ok)| json!({"command": c, "ok": ok, "status": "[exit=0]"}))}})
}

#[tokio::test]
async fn dream_proposal_accepted_in_console_reaches_the_playbook() {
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
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let nlp = db::create_team(&pool, "nlp", None).await.unwrap();
    let sita = db::create_user(&pool, "sita@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&pool, sita, nlp, "member").await.unwrap();
    let sita_t = db::issue_token(&pool, sita, nlp, "", None)
        .await
        .unwrap()
        .secret;
    let admin = db::create_user(&pool, "root@lab", "", "admin")
        .await
        .unwrap();
    db::add_member(&pool, admin, nlp, "lead").await.unwrap();
    let admin_t = db::issue_token(&pool, admin, nlp, "", None)
        .await
        .unwrap()
        .secret;

    // Synced sessions: `cargo test` confirmed the work in three of them, and
    // the local lane passed 28 of 30 routine tasks.
    let sync = |id: String, records: Vec<Value>| {
        let http = http.clone();
        let (base, tok) = (base.clone(), sita_t.clone());
        async move {
            let mut lines = vec![
                json!({"ts": "2026-12-02T09:00:00Z", "type": "meta", "workspace": "/w/tok", "model": "m"}),
            ];
            lines.extend(records);
            let r = http
                .post(format!("{base}/v1/hal/sessions/{id}/events"))
                .header("x-api-key", tok)
                .json(&json!({"from": 0, "records": lines}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
        }
    };
    for i in 0..3 {
        sync(
            format!("s-check-{i}"),
            vec![outcome(
                "Done",
                Some(("cargo test", true)),
                "claude",
                "routine",
            )],
        )
        .await;
    }
    // A failing check is not evidence.
    sync(
        "s-fail".into(),
        vec![outcome(
            "Done",
            Some(("make lint", false)),
            "claude",
            "routine",
        )],
    )
    .await;
    let mut routing = vec![];
    for i in 0..30 {
        routing.push(outcome(
            if i < 28 { "Done" } else { "Error" },
            None,
            "local",
            "routine",
        ));
    }
    sync("s-routing".into(), routing).await;

    // ---- the dream: proposals with evidence, no duplicates on re-run.
    assert_eq!(improve::dream(&pool, nlp).await.unwrap(), 2);
    assert_eq!(
        improve::dream(&pool, nlp).await.unwrap(),
        0,
        "re-running doesn't duplicate"
    );
    let props: Vec<(i64, Value)> =
        sqlx::query_as("SELECT id, proposal FROM review_queue WHERE status = 'open' ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let check = props
        .iter()
        .find(|p| p.1["kind"] == "playbook_line")
        .unwrap();
    assert!(check.1["line"].as_str().unwrap().contains("`cargo test`"));
    assert_eq!(check.1["evidence"]["sessions"].as_array().unwrap().len(), 3);
    let route = props
        .iter()
        .find(|p| p.1["kind"] == "routing_local")
        .unwrap();
    assert_eq!(route.1["tasks"], 30);
    // Nothing changed before a person decided.
    let me: Value = http
        .get(format!("{base}/v1/hal/me"))
        .header("x-api-key", &sita_t)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["playbook"], json!([]));
    assert_eq!(me["routine_local"], false);

    // ---- an admin accepts both in the console.
    let r = http
        .post(format!("{base}/console/login"))
        .form(&[("token", admin_t.as_str())])
        .send()
        .await
        .unwrap();
    let cookie = r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let page = http
        .get(format!("{base}/console/review"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains("run `cargo test` to verify") && page.contains("3 sessions"),
        "{page}"
    );
    let i = page.find("x-csrf-token\": \"").unwrap() + "x-csrf-token\": \"".len();
    let csrf = page[i..i + 64].to_string();
    for id in [check.0, route.0] {
        let t = http
            .post(format!("{base}/console/review/{id}/accept"))
            .header("cookie", &cookie)
            .header("x-csrf-token", &csrf)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(t.contains("Accepted"), "{t}");
    }
    // A member can't decide (the console's admin pages send them away).
    let r = http
        .post(format!("{base}/console/login"))
        .form(&[("token", sita_t.as_str())])
        .send()
        .await
        .unwrap();
    let mcookie = r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let r = http
        .post(format!("{base}/console/review/1/reject"))
        .header("cookie", &mcookie)
        .header("x-csrf-token", &csrf)
        .send()
        .await
        .unwrap();
    assert_ne!(r.status(), 200);

    // ---- the team's next sessions get it.
    let me: Value = http
        .get(format!("{base}/v1/hal/me"))
        .header("x-api-key", &sita_t)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["playbook_version"], 1);
    assert!(
        me["playbook"][0].as_str().unwrap().contains("`cargo test`"),
        "{me}"
    );
    assert_eq!(me["routine_local"], true);
    let versions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM team_playbook_versions WHERE team_id = $1")
            .bind(nlp)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(versions, 1, "every playbook change is a version");
    // Already-accepted lines aren't proposed again.
    assert_eq!(improve::dream(&pool, nlp).await.unwrap(), 0);

    // ---- the safety valve: local quality drops under 70% → rolled back.
    let mut bad = vec![];
    for _ in 0..40 {
        bad.push(outcome("Error", None, "local", "routine"));
    }
    sync("s-worse".into(), bad).await;
    improve::dream(&pool, nlp).await.unwrap();
    let me: Value = http
        .get(format!("{base}/v1/hal/me"))
        .header("x-api-key", &sita_t)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["routine_local"], false);
    let rollback: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM review_queue WHERE proposal->>'kind' = 'routing_rollback' AND status = 'accepted'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(rollback, 1, "the rollback is recorded");
}
