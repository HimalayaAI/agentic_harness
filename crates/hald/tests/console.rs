//! Console end to end against Postgres (skipped without HALD_TEST_DATABASE_URL).

use hald::{AppState, Config, MIGRATOR, db, router};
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

async fn serve(pool: PgPool) -> String {
    let state = AppState::new(
        pool,
        Config {
            upstream: "http://127.0.0.1:9".into(),
            upstream_key: None,
        },
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    format!("http://{addr}")
}

fn no_redirect() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

#[tokio::test]
async fn console_login_csrf_pages_and_invites() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let base = serve(pool.clone()).await;
    let http = no_redirect();
    let admin = db::create_user(&pool, "root@lab", "Root", "admin")
        .await
        .unwrap();
    let ops = db::create_team(&pool, "ops", Some(10_000_000))
        .await
        .unwrap();
    db::add_member(&pool, admin, ops, "lead").await.unwrap();
    let admin_tok = db::issue_token(&pool, admin, ops, "", None)
        .await
        .unwrap()
        .secret;
    let member = db::create_user(&pool, "sita@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&pool, member, ops, "member").await.unwrap();
    let member_tok = db::issue_token(&pool, member, ops, "", None)
        .await
        .unwrap()
        .secret;

    // Signed out: pages redirect to the login form.
    let r = http.get(format!("{base}/console/")).send().await.unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], "/console/login");

    // A member's token can't open the console.
    let r = http
        .post(format!("{base}/console/login"))
        .form(&[("token", member_tok.as_str())])
        .send()
        .await
        .unwrap();
    assert!(r.headers().get("set-cookie").is_none());
    assert!(
        r.text()
            .await
            .unwrap()
            .contains("The console is for admins")
    );

    // The admin signs in: HttpOnly, SameSite=Strict cookie scoped to /console.
    let r = http
        .post(format!("{base}/console/login"))
        .form(&[("token", admin_tok.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    let set = r.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(
        set.contains("HttpOnly")
            && set.contains("SameSite=Strict")
            && set.contains("Path=/console"),
        "{set}"
    );
    let cookie = set.split(';').next().unwrap().to_string();

    // Every page renders for the admin.
    let mut csrf = String::new();
    for page in [
        "/console/",
        "/console/users",
        "/console/teams",
        "/console/tokens",
        "/console/requests?user=sita@lab",
    ] {
        let r = http
            .get(format!("{base}{page}"))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "{page}");
        let html = r.text().await.unwrap();
        assert!(html.contains("root@lab"), "{page} shows who is signed in");
        if csrf.is_empty() {
            let i = html.find("x-csrf-token\": \"").unwrap() + "x-csrf-token\": \"".len();
            csrf = html[i..i + 64].to_string();
        }
    }
    let users = http
        .get(format!("{base}/console/users"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(users.contains("sita@lab") && users.contains("$0.00"));

    // A state change without the CSRF token is refused; with it, it works.
    let r = http
        .post(format!("{base}/console/users/sita%40lab/budget"))
        .header("cookie", &cookie)
        .form(&[("usd", "5")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let r = http
        .post(format!("{base}/console/users/sita%40lab/budget"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .form(&[("usd", "5")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["hx-refresh"], "true");
    let cap: Option<i64> =
        sqlx::query_scalar("SELECT monthly_cap_micros FROM users WHERE email = 'sita@lab'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(cap, Some(5_000_000));

    // Bad input comes back as a flash message, not a crash.
    let r = http
        .post(format!("{base}/console/users"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .form(&[("email", "sita@lab"), ("role", "member")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["hx-retarget"], "#flash");
    assert!(r.text().await.unwrap().contains("already exists"));

    // Invite from the console, redeemed once by the member's machine.
    let r = http
        .post(format!("{base}/console/users/sita%40lab/invite"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .form(&[("team", "ops")])
        .send()
        .await
        .unwrap();
    let html = r.text().await.unwrap();
    let i = html.find("--invite ").unwrap() + "--invite ".len();
    let code = html[i..i + 14].to_string();
    assert_eq!(code.len(), 14, "XXXX-XXXX-XXXX");
    let redeem = |code: String| {
        http.post(format!("{base}/auth/invite"))
            .json(&json!({"code": code.to_lowercase(), "name": "laptop"}))
            .send()
    };
    let v: Value = redeem(code.clone()).await.unwrap().json().await.unwrap();
    let tok = v["token"].as_str().unwrap().to_string();
    assert_eq!(v["email"], "sita@lab");
    assert!(
        db::authenticate(&pool, &tok).await.unwrap().is_some(),
        "the new token works"
    );
    assert_eq!(redeem(code).await.unwrap().status(), 401, "single use");

    // Sign out ends the session.
    let r = http
        .post(format!("{base}/console/logout"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["hx-redirect"], "/console/login");
    let r = http
        .get(format!("{base}/console/"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
}
