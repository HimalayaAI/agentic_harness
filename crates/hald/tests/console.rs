//! Console end to end against Postgres (skipped without HALD_TEST_DATABASE_URL).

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

    // A member's token signs in only to the device page: every admin page
    // sends them there.
    let r = http
        .post(format!("{base}/console/login"))
        .form(&[("token", member_tok.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], "/console/device");
    let member_cookie = r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    for page in [
        "/console/",
        "/console/users",
        "/console/tokens",
        "/console/requests",
    ] {
        let r = http
            .get(format!("{base}{page}"))
            .header("cookie", &member_cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 303, "{page}");
        assert_eq!(r.headers()["location"], "/console/device", "{page}");
    }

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

/// Sign in to the console with a token; returns (cookie, csrf).
async fn console_session(http: &reqwest::Client, base: &str, token: &str) -> (String, String) {
    let r = http
        .post(format!("{base}/console/login"))
        .form(&[("token", token)])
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
    let html = http
        .get(format!("{base}/console/device"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let i = html.find("x-csrf-token\": \"").unwrap() + "x-csrf-token\": \"".len();
    (cookie, html[i..i + 64].to_string())
}

#[tokio::test]
async fn device_login_rfc8628() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let base = serve(pool.clone()).await;
    let http = no_redirect();
    let ops = db::create_team(&pool, "ops", None).await.unwrap();
    let nlp = db::create_team(&pool, "nlp", None).await.unwrap();
    let sita = db::create_user(&pool, "sita@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&pool, sita, nlp, "member").await.unwrap();
    let sita_tok = db::issue_token(&pool, sita, nlp, "laptop", None)
        .await
        .unwrap()
        .secret;
    let ram = db::create_user(&pool, "ram@lab", "", "member")
        .await
        .unwrap();
    db::add_member(&pool, ram, ops, "member").await.unwrap();

    // The CLI starts a login.
    let start: Value = http
        .post(format!("{base}/auth/device"))
        .json(&json!({"client_name": "hal on gpu-01"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let device = start["device_code"].as_str().unwrap().to_string();
    let code = start["user_code"].as_str().unwrap().to_string();
    assert!(
        code.len() == 9 && code.chars().nth(4) == Some('-'),
        "{code}"
    );
    assert!(
        code.chars()
            .filter(|c| *c != '-')
            .all(|c| "BCDFGHJKLMNPQRSTVWXZ".contains(c)),
        "no vowels or look-alikes: {code}"
    );
    assert!(
        start["verification_uri"]
            .as_str()
            .unwrap()
            .ends_with("/console/device")
    );
    assert_eq!(start["interval"], 5);
    // Only the hash of the device code is stored.
    let clear: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM device_codes WHERE encode(device_hash, 'escape') LIKE '%' || $1 || '%'",
    )
    .bind(&device)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(clear, 0);

    let poll = || {
        http.post(format!("{base}/auth/device/token"))
            .json(&json!({"device_code": device, "client_name": "hal on gpu-01"}))
            .send()
    };
    let err = |v: Value| v["error"].as_str().unwrap_or("").to_string();
    // Not approved yet, then too fast.
    let r = poll().await.unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(err(r.json().await.unwrap()), "authorization_pending");
    assert_eq!(
        err(poll().await.unwrap().json().await.unwrap()),
        "slow_down"
    );

    // Sita signs in to the console with her laptop token and sees the request.
    let (cookie, csrf) = console_session(&http, &base, &sita_tok).await;
    let page = http
        .get(format!(
            "{base}/console/device?code={}",
            code.to_lowercase().replace('-', "")
        ))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains("hal on gpu-01"), "typed codes are normalized");
    // She can't approve it for someone else, or for a team she isn't in.
    let approve = |email: &str, team: &str| {
        http.post(format!("{base}/console/device/approve"))
            .header("cookie", &cookie)
            .header("x-csrf-token", &csrf)
            .form(&[("code", code.as_str()), ("email", email), ("team", team)])
            .send()
    };
    let t = approve("ram@lab", "ops")
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        t.contains("only approve logins for your own account"),
        "{t}"
    );
    let t = approve("sita@lab", "ops")
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(t.contains("Not approved"), "{t}");
    // Without the CSRF header nothing happens.
    let r = http
        .post(format!("{base}/console/device/approve"))
        .header("cookie", &cookie)
        .form(&[
            ("code", code.as_str()),
            ("email", "sita@lab"),
            ("team", "nlp"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let t = approve("sita@lab", "nlp")
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(t.contains("Approved"), "{t}");

    // The next poll (after the interval) mints the token, once.
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    let r = poll().await.unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["email"], "sita@lab");
    assert_eq!(v["team"], "nlp");
    let tok = v["token"].as_str().unwrap().to_string();
    let p = db::authenticate(&pool, &tok).await.unwrap().unwrap();
    assert_eq!(p.email, "sita@lab");
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    assert_eq!(
        err(poll().await.unwrap().json().await.unwrap()),
        "expired_token"
    );

    // A denied code says so.
    let start: Value = http
        .post(format!("{base}/auth/device"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let r = http
        .post(format!("{base}/console/device/deny"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .form(&[("code", start["user_code"].as_str().unwrap())])
        .send()
        .await
        .unwrap();
    assert!(r.text().await.unwrap().contains("Denied"));
    let r = http
        .post(format!("{base}/auth/device/token"))
        .json(&json!({"device_code": start["device_code"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(err(r.json().await.unwrap()), "access_denied");
}

#[tokio::test]
async fn console_roles_page_edits_grants_and_user_roles() {
    let Some(pool) = fresh_db().await else {
        eprintln!("HALD_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let base = serve(pool.clone()).await;
    let http = no_redirect();
    let ops = db::create_team(&pool, "ops", None).await.unwrap();
    let admin = db::create_user(&pool, "root@lab", "", "admin")
        .await
        .unwrap();
    db::add_member(&pool, admin, ops, "lead").await.unwrap();
    let tok = db::issue_token(&pool, admin, ops, "", None)
        .await
        .unwrap()
        .secret;
    db::create_user(&pool, "sita@lab", "", "member")
        .await
        .unwrap();
    let (cookie, csrf) = console_session(&http, &base, &tok).await;
    let post = |path: &str, form: &[(&str, &str)]| {
        http.post(format!("{base}{path}"))
            .header("cookie", &cookie)
            .header("x-csrf-token", &csrf)
            .form(form)
            .send()
    };
    let page = |path: &'static str| {
        let (http, base, cookie) = (&http, &base, &cookie);
        async move {
            http.get(format!("{base}{path}"))
                .header("cookie", cookie)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        }
    };

    // The grid shows every role and function.
    let html = page("/console/roles").await;
    for s in ["Shell commands", "member", "runner", "built in"] {
        assert!(html.contains(s), "{s}");
    }
    // Create a role from member, turn shell off, give it to sita.
    let r = post(
        "/console/roles",
        &[("name", "researcher"), ("from", "member")],
    )
    .await
    .unwrap();
    assert_eq!(r.headers()["hx-refresh"], "true");
    let r = post(
        "/console/roles/researcher/grants",
        &[("function", "tools.shell"), ("state", "off")],
    )
    .await
    .unwrap();
    assert!(r.text().await.unwrap().contains("tools.shell is off"));
    let r = post("/console/users/sita%40lab/role", &[("role", "researcher")])
        .await
        .unwrap();
    assert!(r.text().await.unwrap().contains("now researcher"));
    let role: String = sqlx::query_scalar("SELECT role FROM users WHERE email = 'sita@lab'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "researcher");
    assert!(page("/console/users").await.contains("researcher"));

    // Guards: admin keeps admin, nobody changes their own role, runner isn't
    // for people, a role in use stays.
    for (path, form, msg) in [
        (
            "/console/roles/admin/grants",
            &[("function", "admin"), ("state", "off")][..],
            "lock itself out",
        ),
        (
            "/console/users/root%40lab/role",
            &[("role", "member")][..],
            "own role",
        ),
        (
            "/console/users/sita%40lab/role",
            &[("role", "runner")][..],
            "job machines",
        ),
    ] {
        let r = post(path, form).await.unwrap();
        assert_eq!(r.headers()["hx-retarget"], "#flash", "{path}");
        assert!(r.text().await.unwrap().contains(msg), "{path}");
    }
    let r = http
        .delete(format!("{base}/console/roles/researcher"))
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .send()
        .await
        .unwrap();
    assert!(r.text().await.unwrap().contains("still have role"));
}
