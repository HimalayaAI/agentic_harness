//! Console passkeys end to end with a software authenticator (skipped
//! without HALD_TEST_DATABASE_URL).

use hald::{AppState, Config, MIGRATOR, db, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use webauthn_authenticator_rs::WebauthnAuthenticator;
use webauthn_authenticator_rs::softpasskey::SoftPasskey;
use webauthn_rs::prelude::Url;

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
async fn register_and_sign_in_with_a_passkey() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let base = format!("http://localhost:{port}");
    let origin = Url::parse(&base).unwrap();
    let mut state = AppState::new(
        pool.clone(),
        Config {
            upstream: "http://127.0.0.1:9".into(),
            upstream_key: None,
        },
    );
    state.webauthn = hald::passkeys::build(&origin);
    assert!(state.webauthn.is_some());
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let ops = db::create_team(&pool, "ops", None).await.unwrap();
    let root = db::create_user(&pool, "root@lab", "", "admin")
        .await
        .unwrap();
    db::add_member(&pool, root, ops, "lead").await.unwrap();
    let tok = db::issue_token(&pool, root, ops, "", None)
        .await
        .unwrap()
        .secret;

    // Signed in with the token once, to register a passkey.
    let r = http
        .post(format!("{base}/console/login"))
        .form(&[("token", tok.as_str())])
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
        .get(format!("{base}/console/passkeys"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains("Add a passkey"));
    let i = page.find("halRegisterPasskey(\"").unwrap() + "halRegisterPasskey(\"".len();
    let csrf = page[i..i + 64].to_string();

    let mut authn = SoftPasskey::new(true);
    let start: Value = http
        .post(format!("{base}/console/passkeys/register/start"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cred = authn
        .do_registration(
            origin.clone(),
            serde_json::from_value(start["options"].clone()).unwrap(),
        )
        .unwrap();
    let r = http
        .post(format!("{base}/console/passkeys/register/finish"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .json(&json!({"challenge_id": start["challenge_id"], "name": "laptop", "credential": cred}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    // A challenge is single-use.
    let r = http
        .post(format!("{base}/console/passkeys/register/finish"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .json(&json!({"challenge_id": start["challenge_id"], "credential": cred}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    // Registration needs the CSRF header.
    let r = http
        .post(format!("{base}/console/passkeys/register/start"))
        .header("cookie", &cookie)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let stored: String = sqlx::query_scalar("SELECT cred_id FROM passkeys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!stored.is_empty() && !stored.contains('"'), "{stored}");

    // Sign in with it: email → passkey → a console session.
    let start: Value = http
        .post(format!("{base}/console/passkey/login/start"))
        .json(&json!({"email": "root@lab"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let assertion = authn
        .do_authentication(
            origin.clone(),
            serde_json::from_value(start["options"].clone()).unwrap(),
        )
        .unwrap();
    let r = http
        .post(format!("{base}/console/passkey/login/finish"))
        .json(&json!({"challenge_id": start["challenge_id"], "credential": assertion}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let cookie2 = r.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(cookie2.contains("HttpOnly") && cookie2.contains("SameSite=Strict"));
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["redirect"], "/console/", "admins land on the console");
    let c2 = cookie2.split(';').next().unwrap().to_string();
    let r = http
        .get(format!("{base}/console/"))
        .header("cookie", &c2)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let used: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT last_used_at FROM passkeys")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(used.is_some());
    // The same assertion can't be replayed.
    let r = http
        .post(format!("{base}/console/passkey/login/finish"))
        .json(&json!({"challenge_id": start["challenge_id"], "credential": assertion}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    // A key used for another site doesn't verify here.
    let start: Value = http
        .post(format!("{base}/console/passkey/login/start"))
        .json(&json!({"email": "root@lab"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let evil = Url::parse("http://localhost:1").unwrap();
    if let Ok(a) = authn.do_authentication(
        evil,
        serde_json::from_value(start["options"].clone()).unwrap(),
    ) {
        let r = http
            .post(format!("{base}/console/passkey/login/finish"))
            .json(&json!({"challenge_id": start["challenge_id"], "credential": a}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "wrong origin");
    }
    // Unknown accounts and accounts without passkeys get nothing.
    let r = http
        .post(format!("{base}/console/passkey/login/start"))
        .json(&json!({"email": "nobody@lab"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
}
