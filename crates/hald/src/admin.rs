//! Admin API, used by `hal admin …`. Every route needs a token whose user has
//! the `admin` role. Budgets are entered in USD and stored as micro-dollars.

use crate::db::{self, Principal};
use crate::gateway::principal;
use crate::{AppState, api_error};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use chrono::{Duration, Utc};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;

pub(crate) async fn admin(state: &AppState, headers: &HeaderMap) -> Result<Principal, Response> {
    let p = principal(state, headers).await?;
    if !state.authz.allows(&p, crate::authz::Action::Admin) {
        return Err(api_error(
            403,
            "permission_error",
            "this needs an admin token",
        ));
    }
    Ok(p)
}

fn db_err(e: sqlx::Error) -> Response {
    if let sqlx::Error::Database(d) = &e
        && d.is_unique_violation()
    {
        return api_error(409, "invalid_request_error", "already exists");
    }
    api_error(500, "api_error", format!("hald database: {e}"))
}

fn usd_to_micros(usd: Option<f64>) -> Result<Option<i64>, Response> {
    match usd {
        None => Ok(None),
        Some(v) if v.is_finite() && v >= 0.0 => Ok(Some((v * 1e6).round() as i64)),
        Some(_) => Err(api_error(
            400,
            "invalid_request_error",
            "budget must be ≥ 0",
        )),
    }
}

macro_rules! guard {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(r) => return r,
        }
    };
}

pub async fn whoami(State(s): State<AppState>, h: HeaderMap) -> Response {
    match principal(&s, &h).await {
        Ok(p) => Json(p).into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
pub struct NewUser {
    email: String,
    #[serde(default)]
    name: String,
    #[serde(default = "member")]
    role: String,
    /// Account lifetime in days (guests: default 14, always set).
    days: Option<i64>,
}
fn member() -> String {
    "member".into()
}

pub async fn create_user(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<NewUser>,
) -> Response {
    guard!(admin(&s, &h).await);
    match crate::roles::exists(&s.db, &b.role).await {
        Ok(true) => {}
        Ok(false) => {
            return api_error(
                400,
                "invalid_request_error",
                format!(
                    "no role {}: use a built-in role (admin, member, guest, runner) or create it with `hal admin role add`",
                    b.role
                ),
            );
        }
        Err(e) => return db_err(e),
    }
    match db::create_user_until(&s.db, &b.email, &b.name, &b.role, b.days).await {
        Ok(id) => {
            Json(json!({"id": id, "email": b.email.to_lowercase(), "role": b.role})).into_response()
        }
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct ClaudeAccess {
    email: String,
    allow: bool,
}

/// Allow or stop a user's use of the org's Claude (guests start without it).
pub async fn set_claude_access(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<ClaudeAccess>,
) -> Response {
    guard!(admin(&s, &h).await);
    match db::set_claude_access(&s.db, &b.email, b.allow).await {
        Ok(true) => {
            Json(json!({"email": b.email.to_lowercase(), "claude_access": b.allow})).into_response()
        }
        Ok(false) => api_error(404, "not_found_error", "no such user"),
        Err(e) => db_err(e),
    }
}

pub async fn list_users(State(s): State<AppState>, h: HeaderMap) -> Response {
    guard!(admin(&s, &h).await);
    let rows = sqlx::query(
        "SELECT u.email, u.name, u.role, u.disabled, u.monthly_cap_micros,
                COALESCE(string_agg(t.name, ',' ORDER BY t.name), '') AS teams
           FROM users u LEFT JOIN memberships m ON m.user_id = u.id LEFT JOIN teams t ON t.id = m.team_id
          GROUP BY u.id ORDER BY u.email",
    )
    .fetch_all(&s.db)
    .await;
    match rows {
        Ok(rows) => Json(
            rows.iter()
                .map(|r| {
                    json!({
                        "email": r.get::<String, _>("email"),
                        "name": r.get::<String, _>("name"),
                        "role": r.get::<String, _>("role"),
                        "disabled": r.get::<bool, _>("disabled"),
                        "monthly_cap_usd": r.get::<Option<i64>, _>("monthly_cap_micros").map(|m| m as f64 / 1e6),
                        "teams": r.get::<String, _>("teams"),
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct NewTeam {
    name: String,
    monthly_budget_usd: Option<f64>,
}

pub async fn create_team(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<NewTeam>,
) -> Response {
    guard!(admin(&s, &h).await);
    let cap = guard!(usd_to_micros(b.monthly_budget_usd));
    match db::create_team(&s.db, &b.name, cap).await {
        Ok(id) => Json(json!({"id": id, "name": b.name})).into_response(),
        Err(e) => db_err(e),
    }
}

pub async fn list_teams(State(s): State<AppState>, h: HeaderMap) -> Response {
    guard!(admin(&s, &h).await);
    let rows = sqlx::query(
        "SELECT t.name, t.monthly_cap_micros, COUNT(m.user_id) AS members
           FROM teams t LEFT JOIN memberships m ON m.team_id = t.id GROUP BY t.id ORDER BY t.name",
    )
    .fetch_all(&s.db)
    .await;
    match rows {
        Ok(rows) => Json(
            rows.iter()
                .map(|r| {
                    json!({
                        "name": r.get::<String, _>("name"),
                        "monthly_cap_usd": r.get::<Option<i64>, _>("monthly_cap_micros").map(|m| m as f64 / 1e6),
                        "members": r.get::<i64, _>("members"),
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct NewMember {
    email: String,
    #[serde(default = "member")]
    role: String,
}

pub async fn add_member(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(team): Path<String>,
    Json(b): Json<NewMember>,
) -> Response {
    guard!(admin(&s, &h).await);
    let (Ok(Some(u)), Ok(Some(t))) = (
        db::user_id(&s.db, &b.email).await,
        db::team_id(&s.db, &team).await,
    ) else {
        return api_error(404, "not_found_error", "no such user or team");
    };
    match db::add_member(&s.db, u, t, &b.role).await {
        Ok(()) => Json(json!({"team": team, "email": b.email, "role": b.role})).into_response(),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct NewToken {
    email: String,
    team: String,
    #[serde(default)]
    name: String,
    /// Days until expiry; default 90. Guests should get short-lived tokens.
    expires_days: Option<i64>,
}

pub async fn issue_token(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<NewToken>,
) -> Response {
    guard!(admin(&s, &h).await);
    let (Ok(Some(u)), Ok(Some(t))) = (
        db::user_id(&s.db, &b.email).await,
        db::team_id(&s.db, &b.team).await,
    ) else {
        return api_error(404, "not_found_error", "no such user or team");
    };
    if !db::is_member(&s.db, u, t).await.unwrap_or(false) {
        return api_error(
            400,
            "invalid_request_error",
            format!("{} is not in team {}", b.email, b.team),
        );
    }
    let expires = Utc::now() + Duration::days(b.expires_days.unwrap_or(90).clamp(1, 3650));
    match db::issue_token(&s.db, u, t, &b.name, Some(expires)).await {
        Ok(tok) => Json(json!({
            "token": tok.secret,
            "handle": tok.handle,
            "expires_at": expires,
            "note": "shown once; store it with `hal login`",
        }))
        .into_response(),
        Err(e) => db_err(e),
    }
}

pub async fn revoke_token(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(handle): Path<String>,
) -> Response {
    guard!(admin(&s, &h).await);
    match db::revoke_token(&s.db, &handle).await {
        Ok(true) => Json(json!({"revoked": handle})).into_response(),
        Ok(false) => api_error(404, "not_found_error", "no active token with that handle"),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct Budget {
    user: Option<String>,
    team: Option<String>,
    /// USD per calendar month; null removes the cap.
    monthly_usd: Option<f64>,
}

pub async fn set_budget(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Budget>,
) -> Response {
    guard!(admin(&s, &h).await);
    let cap = guard!(usd_to_micros(b.monthly_usd));
    let r = match (&b.user, &b.team) {
        (Some(email), None) => match db::user_id(&s.db, email).await {
            Ok(Some(u)) => db::set_user_cap(&s.db, u, cap).await,
            _ => return api_error(404, "not_found_error", "no such user"),
        },
        (None, Some(team)) => match db::team_id(&s.db, team).await {
            Ok(Some(t)) => db::set_team_cap(&s.db, t, cap).await,
            _ => return api_error(404, "not_found_error", "no such team"),
        },
        _ => {
            return api_error(
                400,
                "invalid_request_error",
                "give exactly one of user or team",
            );
        }
    };
    match r {
        Ok(()) => Json(json!({"user": b.user, "team": b.team, "monthly_usd": b.monthly_usd}))
            .into_response(),
        Err(e) => db_err(e),
    }
}

pub async fn usage(State(s): State<AppState>, h: HeaderMap) -> Response {
    guard!(admin(&s, &h).await);
    match db::usage_this_month(&s.db).await {
        Ok(rows) => Json(rows).into_response(),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct NewInvite {
    email: String,
    team: String,
    /// Lifetime of the token the invite turns into (default 90 days).
    token_days: Option<i32>,
}

pub async fn create_invite(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<NewInvite>,
) -> Response {
    let me = guard!(admin(&s, &h).await);
    let (Ok(Some(u)), Ok(Some(t))) = (
        db::user_id(&s.db, &b.email).await,
        db::team_id(&s.db, &b.team).await,
    ) else {
        return api_error(404, "not_found_error", "no such user or team");
    };
    if !db::is_member(&s.db, u, t).await.unwrap_or(false) {
        return api_error(
            400,
            "invalid_request_error",
            format!("{} is not in team {}", b.email, b.team),
        );
    }
    match db::create_invite(&s.db, u, t, me.user_id, b.token_days.unwrap_or(90)).await {
        Ok((code, expires)) => Json(json!({"code": code, "expires_at": expires})).into_response(),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct Redeem {
    code: String,
    #[serde(default)]
    name: String,
}

/// Public: exchange an invite code for a token. Codes are single-use and
/// carry ~60 bits, so guessing one is not practical.
pub async fn redeem_invite(State(s): State<AppState>, Json(b): Json<Redeem>) -> Response {
    let name = if b.name.is_empty() {
        "invite".to_string()
    } else {
        b.name.chars().take(64).collect()
    };
    match db::redeem_invite(&s.db, &b.code, &name).await {
        Ok(Some(r)) => Json(json!({
            "token": r.token.secret,
            "handle": r.token.handle,
            "email": r.email,
            "team": r.team,
            "role": r.role,
            "expires_at": r.expires_at,
        }))
        .into_response(),
        Ok(None) => api_error(
            401,
            "authentication_error",
            "invite code is invalid, already used or expired; ask your admin for a new one",
        ),
        Err(e) => db_err(e),
    }
}

// ------------------------------------------------- device codes (RFC 8628)

#[derive(Deserialize)]
pub struct DeviceStartReq {
    #[serde(default)]
    client_name: String,
}

/// Public: start a device login. The verification URL is built from the
/// request's own host, so it matches what the CLI was pointed at.
pub async fn device_start(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<DeviceStartReq>,
) -> Response {
    let host = h
        .get("x-forwarded-host")
        .or_else(|| h.get("host"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost");
    let scheme = h
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http");
    match db::create_device_code(&s.db, &b.client_name).await {
        Ok(d) => {
            let uri = format!("{scheme}://{host}/console/device");
            Json(json!({
                "device_code": d.device_code,
                "user_code": d.user_code,
                "verification_uri": uri,
                "verification_uri_complete": format!("{uri}?code={}", d.user_code),
                "expires_in": d.expires_in,
                "interval": d.interval,
            }))
            .into_response()
        }
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct DevicePollReq {
    device_code: String,
    #[serde(default)]
    client_name: String,
}

/// Public: the CLI's poll. Errors follow RFC 8628 §3.5 (400 with an OAuth
/// `error` code) so standard clients understand them.
pub async fn device_token(State(s): State<AppState>, Json(b): Json<DevicePollReq>) -> Response {
    let oauth = |code: &str, desc: &str| {
        (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error": code, "error_description": desc})),
        )
            .into_response()
    };
    let name = if b.client_name.is_empty() {
        "device login"
    } else {
        b.client_name.as_str()
    };
    match db::poll_device_code(&s.db, &b.device_code, name).await {
        Ok(db::DevicePoll::Pending) => oauth("authorization_pending", "waiting for approval"),
        Ok(db::DevicePoll::SlowDown) => oauth("slow_down", "polling too fast"),
        Ok(db::DevicePoll::Denied) => oauth("access_denied", "the request was denied"),
        Ok(db::DevicePoll::Expired) => oauth("expired_token", "the code expired or was used"),
        Ok(db::DevicePoll::Issued(r)) => Json(json!({
            "token": r.token.secret,
            "handle": r.token.handle,
            "email": r.email,
            "team": r.team,
            "role": r.role,
            "expires_at": r.expires_at,
        }))
        .into_response(),
        Err(e) => db_err(e),
    }
}
