//! `hald`: HAL's control plane (findings/00 §2, §12 week 3).
//!
//! Slice 1: accounts and teams, virtual tokens, monthly budgets with
//! reserve/settle, a micro-dollar usage ledger, and an Anthropic gateway that
//! injects the org credential so members never hold a real API key.

// Handlers return `Result<_, Response>`: the error *is* the HTTP reply, built
// once per request, so boxing it would only add noise.
#![allow(clippy::result_large_err)]

pub mod admin;
pub mod authz;
pub mod commons;
pub mod console;
pub mod db;
pub mod gateway;
pub mod improve;
pub mod jobs;
pub mod passkeys;
pub mod roles;
pub mod tokens;

use axum::Router;
use axum::routing::{delete, get, post, put};
use sqlx::PgPool;
use std::sync::Arc;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

#[derive(Debug, Clone)]
pub struct Config {
    /// Anthropic API root, e.g. `https://api.anthropic.com`.
    pub upstream: String,
    /// The org's API key. Never sent to clients; injected per request.
    pub upstream_key: Option<String>,
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub http: reqwest::Client,
    pub cfg: Arc<Config>,
    /// Cedar policy decisions (HALD_POLICY or the built-in policy).
    pub authz: Arc<authz::Authz>,
    /// Embedding endpoint for the Commons (HALD_EMBED_URL), if any.
    pub embedder: Option<commons::Embedder>,
    /// Commons reranker (HALD_RERANK_URL), if any.
    pub reranker: Option<commons::judge::Reranker>,
    /// Commons equivalence judge (via the upstream key), if any.
    pub judge: Option<commons::judge::Judge>,
    /// The model-written nightly dream (via the upstream key), if any.
    pub dreamer: Option<improve::Dreamer>,
    /// The sealed teams' database (HALD_SEALED_DATABASE_URL): their Commons
    /// and sessions live only there (findings/06 §5.6).
    pub sealed: Option<PgPool>,
    /// Passkeys for the console (HALD_PUBLIC_URL), if configured.
    pub webauthn: Option<Arc<webauthn_rs::Webauthn>>,
}

impl AppState {
    pub fn new(db: PgPool, cfg: Config) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("http client");
        // A broken HALD_POLICY stops startup rather than failing open or shut.
        let authz = authz::Authz::from_env().unwrap_or_else(|e| panic!("{e}"));
        let judge = commons::judge::Judge::from_env(&cfg.upstream, cfg.upstream_key.as_deref());
        let dreamer = improve::Dreamer::from_env(&cfg.upstream, cfg.upstream_key.as_deref());
        Self {
            db,
            http,
            cfg: Arc::new(cfg),
            authz: Arc::new(authz),
            embedder: commons::Embedder::from_env(),
            reranker: commons::judge::Reranker::from_env(),
            judge,
            dreamer,
            sealed: None,
            webauthn: passkeys::from_env(),
        }
    }
}

/// An invite link (`https://<server>/join/<CODE>`) opened in a browser: how
/// to use it. The code is never checked here, so the page says nothing about
/// whether it is valid; only `hal` redeems it (POST /auth/invite).
async fn join_page(
    axum::extract::Path(code): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    use axum::response::{Html, IntoResponse};
    let ok = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b':')
    };
    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !ok(&code) || !ok(&host) || code.contains('.') || code.contains(':') {
        return (axum::http::StatusCode::NOT_FOUND, "not an invite link").into_response();
    }
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|h| h.to_str().ok())
        .filter(|p| *p == "http" || *p == "https")
        .unwrap_or("https");
    let link = format!("{proto}://{host}/join/{code}");
    Html(format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\">\
         <title>Join HAL</title><body style=\"font-family:system-ui;max-width:40rem;margin:4rem auto;padding:0 1rem\">\
         <h1>You're invited to HAL</h1>\
         <p>HAL runs on your own machine. Install it, then either pick <b>With my organization</b> at first boot \
         and paste this link, or run:</p>\
         <pre style=\"background:#0B1D3A;color:#DCE6F2;padding:1rem;border-radius:8px\">hal setup --invite {link}</pre>\
         <p>The invite works once, and the token it becomes is created on your machine.</p></body>"
    ))
    .into_response()
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/join/{code}", get(join_page))
        .route("/v1/messages", post(gateway::messages))
        .route("/v1/messages/count_tokens", post(gateway::count_tokens))
        .route("/v1/hal/me", get(gateway::me))
        .route("/v1/hal/sessions", get(gateway::list_sessions))
        .route("/v1/hal/jobs", get(jobs::list).post(jobs::create))
        .route("/v1/hal/jobs/{key}/run", post(jobs::run_now))
        .route("/v1/hal/jobs/{key}/disable", post(jobs::disable))
        .route("/v1/hal/runs/{id}", get(jobs::run_events))
        .route("/v1/hal/notifications", get(jobs::notifications))
        .route("/v1/hal/runner/claim", post(jobs::runner_claim))
        .route("/v1/hal/runner/runs/{id}/events", post(jobs::runner_events))
        .route("/v1/hal/runner/runs/{id}/finish", post(jobs::runner_finish))
        .route("/v1/hal/commons/search", post(commons::search))
        .route("/v1/hal/commons/findings", post(commons::save))
        .route("/v1/hal/commons/findings/{id}", get(commons::get))
        .route(
            "/v1/hal/commons/findings/{id}/confirm",
            post(commons::confirm),
        )
        .route(
            "/v1/hal/commons/findings/{id}/feedback",
            post(commons::feedback),
        )
        .route(
            "/v1/hal/commons/findings/{id}/verify",
            post(commons::verify),
        )
        .route("/v1/hal/sessions/{id}/events", post(gateway::sync_session))
        .route("/admin/whoami", get(admin::whoami))
        .route(
            "/admin/users",
            get(admin::list_users).post(admin::create_user),
        )
        .route(
            "/admin/teams",
            get(admin::list_teams).post(admin::create_team),
        )
        .route("/admin/teams/{team}/members", post(admin::add_member))
        .route("/admin/tokens", post(admin::issue_token))
        .route("/admin/tokens/{prefix}", delete(admin::revoke_token))
        .route("/admin/budgets", put(admin::set_budget))
        .route("/admin/usage", get(admin::usage))
        .route("/admin/invites", post(admin::create_invite))
        .route(
            "/admin/roles",
            get(roles::http_list).post(roles::http_create),
        )
        .route("/admin/roles/{name}", delete(roles::http_remove))
        .route("/admin/roles/{name}/grants", put(roles::http_set_grant))
        .route("/admin/users/role", put(roles::http_set_user_role))
        .route("/admin/users/claude", put(admin::set_claude_access))
        .route("/auth/invite", post(admin::redeem_invite))
        .route("/auth/device", post(admin::device_start))
        .route("/auth/device/token", post(admin::device_token))
        .merge(console::routes())
        .with_state(state)
}

/// An Anthropic-shaped error body, so clients parse gateway errors the same
/// way as API errors.
pub fn api_error(status: u16, kind: &str, msg: impl Into<String>) -> axum::response::Response {
    use axum::response::IntoResponse;
    let body = serde_json::json!({
        "type": "error",
        "error": {"type": kind, "message": msg.into()},
    });
    (
        axum::http::StatusCode::from_u16(status).unwrap_or(axum::http::StatusCode::BAD_GATEWAY),
        axum::Json(body),
    )
        .into_response()
}
