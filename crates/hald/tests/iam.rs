//! Org membership and access: invite links, roles and per-function
//! permissions. Needs HALD_TEST_DATABASE_URL; skipped otherwise.

use hald::{AppState, Config, MIGRATOR, db, router};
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
    let url = match base.rsplit_once('/') {
        Some((root, _)) => format!("{root}/{name}"),
        None => return None,
    };
    let pool = PgPool::connect(&url).await.ok()?;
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
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn invite_link_page_says_how_to_join_and_nothing_else() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let base = serve(state(pool)).await;
    let http = reqwest::Client::new();
    let r = http
        .get(format!("{base}/join/ABCD-EFGH"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let body = r.text().await.unwrap();
    let host = base.trim_start_matches("http://");
    assert!(body.contains(&format!("hal setup --invite https://{host}/join/ABCD-EFGH")));
    // Anything that isn't a code is refused, so nothing is echoed into HTML.
    let r = http
        .get(format!("{base}/join/%3Cscript%3E"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
}

fn state(pool: PgPool) -> AppState {
    AppState::new(
        pool,
        Config {
            upstream: "http://127.0.0.1:9".into(),
            upstream_key: None,
        },
    )
}

/// The whole roles story through the API: list, create from a built-in,
/// grant, assign, enforce, guard against lock-out, remove.
#[tokio::test]
async fn admins_manage_roles_and_the_server_enforces_them() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let base = serve(state(pool.clone())).await;
    let http = reqwest::Client::new();
    let admin = db::create_user(&pool, "root@example.org", "", "admin")
        .await
        .unwrap();
    let ops = db::create_team(&pool, "ops", None).await.unwrap();
    db::add_member(&pool, admin, ops, "lead").await.unwrap();
    let root = db::issue_token(&pool, admin, ops, "t", None)
        .await
        .unwrap()
        .secret;
    let call = |m: reqwest::Method, path: &str, tok: &str, body: Option<Value>| {
        let mut r = http
            .request(m, format!("{base}{path}"))
            .header("x-api-key", tok);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let st = r.status().as_u16();
            (st, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method as M;

    // Built-in roles and the function list.
    let (st, v) = call(M::GET, "/admin/roles", &root, None).await;
    assert_eq!(st, 200, "{v}");
    let names: Vec<&str> = v["roles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["admin", "guest", "member", "runner"]);
    assert!(
        v["functions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"] == "commons.write")
    );

    // An "intern" role copied from member, then narrowed.
    let (st, v) = call(
        M::POST,
        "/admin/roles",
        &root,
        Some(json!({"name":"intern","description":"Summer interns","from":"member"})),
    )
    .await;
    assert_eq!(st, 201, "{v}");
    assert_eq!(v["grants"]["jobs"], "on");
    let (st, _) = call(
        M::POST,
        "/admin/roles",
        &root,
        Some(json!({"name":"intern"})),
    )
    .await;
    assert_eq!(st, 409);
    let (st, _) = call(
        M::POST,
        "/admin/roles",
        &root,
        Some(json!({"name":"Bad Name"})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, v) = call(
        M::PUT,
        "/admin/roles/intern/grants",
        &root,
        Some(json!({"function":"jobs","state":"off"})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["grants"]["jobs"], "off");
    let (st, _) = call(
        M::PUT,
        "/admin/roles/intern/grants",
        &root,
        Some(json!({"function":"teleport","state":"on"})),
    )
    .await;
    assert_eq!(st, 400);

    // Someone with that role: /me reports the grants, the server enforces them.
    let (st, v) = call(
        M::POST,
        "/admin/users",
        &root,
        Some(json!({"email":"ira@example.org","role":"intern"})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    let (st, _) = call(
        M::POST,
        "/admin/users",
        &root,
        Some(json!({"email":"x@example.org","role":"ghost"})),
    )
    .await;
    assert_eq!(st, 400);
    let ira: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM users WHERE email = 'ira@example.org'")
            .fetch_one(&pool)
            .await
            .unwrap();
    db::add_member(&pool, ira, ops, "member").await.unwrap();
    let ira_t = db::issue_token(&pool, ira, ops, "t", None)
        .await
        .unwrap()
        .secret;
    let (st, me) = call(M::GET, "/v1/hal/me", &ira_t, None).await;
    assert_eq!(st, 200, "{me}");
    assert_eq!(me["role"], "intern");
    assert_eq!(me["grants"]["jobs"], "off");
    assert_eq!(me["grants"]["admin"], "hidden");
    assert_eq!(call(M::GET, "/v1/hal/jobs", &ira_t, None).await.0, 403);
    assert_eq!(call(M::GET, "/admin/roles", &ira_t, None).await.0, 403);
    // Turning it back on takes effect on the next request.
    call(
        M::PUT,
        "/admin/roles/intern/grants",
        &root,
        Some(json!({"function":"jobs","state":"on"})),
    )
    .await;
    assert_eq!(call(M::GET, "/v1/hal/jobs", &ira_t, None).await.0, 200);

    // A custom admin role administers.
    call(
        M::PUT,
        "/admin/roles/intern/grants",
        &root,
        Some(json!({"function":"admin","state":"on"})),
    )
    .await;
    assert_eq!(call(M::GET, "/admin/roles", &ira_t, None).await.0, 200);

    // Lock-out guards.
    let (st, _) = call(
        M::PUT,
        "/admin/roles/admin/grants",
        &root,
        Some(json!({"function":"admin","state":"off"})),
    )
    .await;
    assert_eq!(st, 409);
    assert_eq!(
        call(M::DELETE, "/admin/roles/member", &root, None).await.0,
        409
    );
    // A role in use can't be removed; move its people first.
    let (st, v) = call(M::DELETE, "/admin/roles/intern", &root, None).await;
    assert_eq!(st, 409, "{v}");
    let (st, _) = call(
        M::PUT,
        "/admin/users/role",
        &root,
        Some(json!({"email":"ira@example.org","role":"member"})),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(
        call(M::DELETE, "/admin/roles/intern", &root, None).await.0,
        200
    );

    // Becoming a guest starts the guest clock; leaving it ends it.
    call(
        M::PUT,
        "/admin/users/role",
        &root,
        Some(json!({"email":"ira@example.org","role":"guest"})),
    )
    .await;
    let exp: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT expires_at FROM users WHERE email = 'ira@example.org'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(exp.is_some());
    call(
        M::PUT,
        "/admin/users/role",
        &root,
        Some(json!({"email":"ira@example.org","role":"member"})),
    )
    .await;
    let exp: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT expires_at FROM users WHERE email = 'ira@example.org'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(exp.is_none());
}
