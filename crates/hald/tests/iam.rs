//! Org membership and access: invite links, roles and per-function
//! permissions. Needs HALD_TEST_DATABASE_URL; skipped otherwise.

use hald::{AppState, Config, MIGRATOR, router};
use sqlx::PgPool;

async fn fresh_db() -> Option<PgPool> {
    let base = std::env::var("HALD_TEST_DATABASE_URL").ok()?;
    let admin = PgPool::connect(&base).await.ok()?;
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
    let base = serve(AppState::new(
        pool,
        Config {
            upstream: "http://127.0.0.1:9".into(),
            upstream_key: None,
        },
    ))
    .await;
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
