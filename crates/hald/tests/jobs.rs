//! Jobs, schedules and runners against Postgres (skipped without
//! HALD_TEST_DATABASE_URL).

use hald::{AppState, Config, MIGRATOR, db, jobs, router};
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

#[tokio::test]
async fn schedules_claims_tokens_events_and_reaping() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let state = AppState::new(
        pool.clone(),
        Config {
            upstream: "http://127.0.0.1:9".into(),
            upstream_key: Some("sk-org".into()),
        },
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    let http = reqwest::Client::new();
    let call = |m: reqwest::Method, path: &str, tok: &str, body: Option<Value>| {
        let mut r = http
            .request(m, format!("{base}{path}"))
            .header("x-api-key", tok);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let s = r.status().as_u16();
            (s, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method as M;

    let nlp = db::create_team(&pool, "nlp", None).await.unwrap();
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

    // ---- create: cron validated, next time set; bad input refused.
    let (s, j) = call(M::POST, "/v1/hal/jobs", &sita_t, Some(json!({
        "name": "nightly-eval", "prompt": "run the eval suite and report", "repo": "file:///srv/repos/tok.git",
        "budget_usd": 2.0, "cron": "0 2 * * *"}))).await;
    assert_eq!(s, 200, "{j}");
    let job: uuid::Uuid = j["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(job.get_version_num(), 7);
    for bad in [
        json!({"name": "x", "prompt": "p", "repo": "file:///r", "budget_usd": 1.0, "cron": "nope"}),
        json!({"name": "x", "prompt": "p", "repo": "/etc", "budget_usd": 1.0}),
        json!({"name": "x", "prompt": "p", "repo": "file:///r", "budget_usd": 500.0}),
        json!({"name": "Bad Name", "prompt": "p", "repo": "file:///r", "budget_usd": 1.0}),
    ] {
        assert_eq!(
            call(M::POST, "/v1/hal/jobs", &sita_t, Some(bad.clone()))
                .await
                .0,
            400,
            "{bad}"
        );
    }
    assert_eq!(
        call(
            M::POST,
            "/v1/hal/jobs",
            &sita_t,
            Some(json!({
        "name": "nightly-eval", "prompt": "p", "repo": "file:///r", "budget_usd": 1.0}))
        )
        .await
        .0,
        400,
        "names are unique per team"
    );

    // ---- schedule: due once, one live run, next time moves on.
    let next: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT next_run_at FROM jobs WHERE id = $1")
            .bind(job)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        jobs::schedule_due(&pool, next - chrono::Duration::seconds(1))
            .await
            .unwrap(),
        0
    );
    assert_eq!(jobs::schedule_due(&pool, next).await.unwrap(), 1);
    let after: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT next_run_at FROM jobs WHERE id = $1")
            .bind(job)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(after - next, chrono::Duration::days(1));
    // The next slot while a run is still queued doesn't pile up a second.
    assert_eq!(jobs::schedule_due(&pool, after).await.unwrap(), 0);
    let live: i64 = sqlx::query_scalar("SELECT count(*) FROM job_runs WHERE job_id = $1")
        .bind(job)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(live, 1);
    // A manual run while one is queued returns that same run.
    let queued: uuid::Uuid = sqlx::query_scalar("SELECT id FROM job_runs WHERE job_id = $1")
        .bind(job)
        .fetch_one(&pool)
        .await
        .unwrap();
    let (_, r) = call(M::POST, "/v1/hal/jobs/nightly-eval/run", &sita_t, None).await;
    assert_eq!(r["run_id"], json!(queued));

    // ---- claim: concurrent runners never get the same run.
    let (a, b) = tokio::join!(jobs::claim(&pool, runner), jobs::claim(&pool, runner));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(a.is_some() ^ b.is_some(), "exactly one claimant wins");
    let c = a.or(b).unwrap();
    assert_eq!(c.run_id, queued);
    assert_eq!(c.budget_usd, 2.0);
    // The run's token acts as the job's owner in the job's team.
    let p = db::authenticate(&pool, &c.token).await.unwrap().unwrap();
    assert_eq!((p.email.as_str(), p.team.as_str()), ("sita@lab", "nlp"));
    // Nothing else is queued now.
    let (s, _) = call(M::POST, "/v1/hal/runner/claim", &runner_t, None).await;
    assert_eq!(s, 204);

    // ---- events: idempotent, gapless, runner-bound; attach reads them.
    let ev = |from: i64, n: i64| json!({"from": from, "events": (from..from + n).map(|i| json!({"type": "delta", "i": i})).collect::<Vec<_>>()});
    let path = format!("/v1/hal/runner/runs/{}/events", c.run_id);
    assert_eq!(
        call(M::POST, &path, &runner_t, Some(ev(0, 3))).await,
        (200, json!({"stored": 3}))
    );
    assert_eq!(
        call(M::POST, &path, &runner_t, Some(ev(1, 3))).await,
        (200, json!({"stored": 4}))
    );
    assert_eq!(call(M::POST, &path, &runner_t, Some(ev(9, 1))).await.0, 409);
    let (s, a) = call(
        M::GET,
        &format!("/v1/hal/runs/{}?after=2", c.run_id),
        &sita_t,
        None,
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(a["status"], "running");
    assert_eq!(
        a["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["seq"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![2, 3]
    );
    // Another team can't follow it.
    let ram = db::create_user(&pool, "ram@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&pool, ram, ops, "member").await.unwrap();
    let ram_t = db::issue_token(&pool, ram, ops, "", None)
        .await
        .unwrap()
        .secret;
    assert_eq!(
        call(M::GET, &format!("/v1/hal/runs/{}", c.run_id), &ram_t, None)
            .await
            .0,
        404
    );

    // ---- finish: outcome stored, token revoked, owner notified once.
    let (s, _) = call(M::POST, &format!("/v1/hal/runner/runs/{}/finish", c.run_id), &runner_t,
        Some(json!({"status": "done", "outcome": {"reason": "Done", "cost_usd": 0.42, "summary": "8/10 passed"}}))).await;
    assert_eq!(s, 200);
    assert!(
        db::authenticate(&pool, &c.token).await.unwrap().is_none(),
        "run token revoked"
    );
    let (_, n) = call(M::GET, "/v1/hal/notifications", &sita_t, None).await;
    assert_eq!(n.as_array().unwrap().len(), 1);
    assert_eq!(n[0]["body"]["status"], "done");
    assert_eq!(n[0]["body"]["outcome"]["summary"], "8/10 passed");
    assert_eq!(
        call(M::GET, "/v1/hal/notifications", &sita_t, None).await.1,
        json!([])
    );
    // A finished run can't be finished or fed again.
    assert_eq!(call(M::POST, &path, &runner_t, Some(ev(4, 1))).await.0, 409);

    // ---- reaping: a silent runner loses the run; retried to 3 attempts.
    for attempt in 1..=3 {
        let run = if attempt == 1 {
            jobs::enqueue(&pool, job, "manual", 1).await.unwrap()
        } else {
            sqlx::query_scalar("SELECT id FROM job_runs WHERE job_id = $1 AND status = 'queued'")
                .bind(job)
                .fetch_one(&pool)
                .await
                .unwrap()
        };
        let c = jobs::claim(&pool, runner).await.unwrap().unwrap();
        assert_eq!((c.run_id, c.attempt), (run, attempt));
        sqlx::query(
            "UPDATE job_runs SET heartbeat_at = now() - interval '10 minutes' WHERE id = $1",
        )
        .bind(run)
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(jobs::reap_stale(&pool).await.unwrap(), 1);
        assert!(db::authenticate(&pool, &c.token).await.unwrap().is_none());
    }
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM job_runs WHERE job_id = $1 AND status = 'queued'")
            .bind(job)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(left, 0, "no fourth attempt");

    // ---- roles: runners only run; members never claim.
    assert_eq!(
        call(M::POST, "/v1/hal/runner/claim", &sita_t, None).await.0,
        403
    );
    assert_eq!(call(M::GET, "/v1/hal/jobs", &runner_t, None).await.0, 403);
    assert_eq!(
        call(
            M::POST,
            "/v1/messages",
            &runner_t,
            Some(json!({"model": "claude-opus-5-5", "max_tokens": 1, "messages": []}))
        )
        .await
        .0,
        403
    );
    let (s, l) = call(M::GET, "/v1/hal/jobs", &sita_t, None).await;
    assert_eq!(s, 200);
    assert_eq!(l[0]["name"], "nightly-eval");
    assert_eq!(l[0]["last_run"]["status"], "failed");
}
