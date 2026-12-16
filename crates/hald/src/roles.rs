//! Org roles: admins create and remove roles and set every function on / off
//! / hidden per role (hal_proto::functions). Used by `hal admin role …`, the
//! console's Roles page, and the client (`/v1/hal/me` returns the caller's
//! grants so `hal` can hide what their role can't see).
//!
//! Only an org's changes are stored (`role_functions`); defaults come from
//! code. Two guards keep an org from locking itself out: the built-in
//! `admin` role always keeps the `admin` function, and built-in roles can't
//! be removed. A role in use can't be removed either (move its people first).

use crate::admin::admin;
use crate::{AppState, api_error};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use hal_proto::functions::{self, BUILTIN_ROLES, FUNCTIONS, Grant};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Row};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize)]
pub struct RoleView {
    pub name: String,
    pub description: String,
    pub builtin: bool,
    pub users: i64,
    /// Effective grant per function id.
    pub grants: BTreeMap<String, Grant>,
}

#[derive(Debug)]
pub enum RoleError {
    Invalid(String),
    NotFound(String),
    Conflict(String),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for RoleError {
    fn from(e: sqlx::Error) -> Self {
        RoleError::Db(e)
    }
}

impl RoleError {
    pub fn into_response(self) -> Response {
        match self {
            RoleError::Invalid(m) => api_error(400, "invalid_request_error", m),
            RoleError::NotFound(m) => api_error(404, "not_found_error", m),
            RoleError::Conflict(m) => api_error(409, "invalid_request_error", m),
            RoleError::Db(e) => api_error(500, "api_error", format!("hald database: {e}")),
        }
    }
    pub fn message(&self) -> String {
        match self {
            RoleError::Invalid(m) | RoleError::NotFound(m) | RoleError::Conflict(m) => m.clone(),
            RoleError::Db(e) => format!("database: {e}"),
        }
    }
}

pub async fn list(db: &PgPool) -> sqlx::Result<Vec<RoleView>> {
    let rows = sqlx::query(
        "SELECT r.name, r.description, r.builtin,
                (SELECT count(*) FROM users u WHERE u.role = r.name AND NOT u.disabled) AS users,
                COALESCE((SELECT array_agg(rf.function || '=' || rf.state)
                            FROM role_functions rf WHERE rf.role = r.name), '{}') AS overrides
           FROM roles r
          ORDER BY r.builtin DESC, r.name",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let name: String = r.get("name");
            let overrides: Vec<String> = r.get("overrides");
            RoleView {
                grants: crate::db::grants_for(&name, &overrides),
                description: r.get("description"),
                builtin: r.get("builtin"),
                users: r.get("users"),
                name,
            }
        })
        .collect())
}

pub async fn get(db: &PgPool, name: &str) -> sqlx::Result<Option<RoleView>> {
    Ok(list(db).await?.into_iter().find(|r| r.name == name))
}

/// Create `name`; with `from`, start from that role's effective grants,
/// otherwise everything is hidden.
pub async fn create(
    db: &PgPool,
    name: &str,
    description: &str,
    from: Option<&str>,
) -> Result<RoleView, RoleError> {
    if !functions::valid_role_name(name) {
        return Err(RoleError::Invalid(
            "role names are lowercase letters, digits, - and _, starting with a letter (max 32)"
                .into(),
        ));
    }
    let base = match from {
        Some(f) => Some(
            get(db, f)
                .await?
                .ok_or_else(|| RoleError::NotFound(format!("no role {f}")))?,
        ),
        None => None,
    };
    let mut tx = db.begin().await?;
    let ins = sqlx::query("INSERT INTO roles (name, description) VALUES ($1, $2)")
        .bind(name)
        .bind(description)
        .execute(&mut *tx)
        .await;
    if let Err(sqlx::Error::Database(d)) = &ins
        && d.is_unique_violation()
    {
        return Err(RoleError::Conflict(format!("role {name} already exists")));
    }
    ins?;
    if let Some(b) = &base {
        for (f, g) in &b.grants {
            sqlx::query("INSERT INTO role_functions (role, function, state) VALUES ($1, $2, $3)")
                .bind(name)
                .bind(f)
                .bind(g.as_str())
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    get(db, name)
        .await?
        .ok_or_else(|| RoleError::NotFound(name.into()))
}

pub async fn remove(db: &PgPool, name: &str) -> Result<(), RoleError> {
    let Some(r) = get(db, name).await? else {
        return Err(RoleError::NotFound(format!("no role {name}")));
    };
    if r.builtin {
        return Err(RoleError::Conflict(format!(
            "{name} is built in; change what it can do instead"
        )));
    }
    let in_use: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE role = $1")
        .bind(name)
        .fetch_one(db)
        .await?;
    if in_use > 0 {
        return Err(RoleError::Conflict(format!(
            "{in_use} account(s) still have role {name}; give them another role first"
        )));
    }
    sqlx::query("DELETE FROM roles WHERE name = $1")
        .bind(name)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_grant(
    db: &PgPool,
    role: &str,
    function: &str,
    grant: Grant,
) -> Result<RoleView, RoleError> {
    if functions::get(function).is_none() {
        return Err(RoleError::Invalid(format!(
            "no function {function}; one of: {}",
            FUNCTIONS
                .iter()
                .map(|f| f.id)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    if role == "admin" && function == "admin" && grant != Grant::On {
        return Err(RoleError::Conflict(
            "the built-in admin role always keeps `admin`, so the org can't lock itself out".into(),
        ));
    }
    if get(db, role).await?.is_none() {
        return Err(RoleError::NotFound(format!("no role {role}")));
    }
    sqlx::query(
        "INSERT INTO role_functions (role, function, state) VALUES ($1, $2, $3)
         ON CONFLICT (role, function) DO UPDATE SET state = EXCLUDED.state, updated_at = now()",
    )
    .bind(role)
    .bind(function)
    .bind(grant.as_str())
    .execute(db)
    .await?;
    get(db, role)
        .await?
        .ok_or_else(|| RoleError::NotFound(role.into()))
}

/// Give `email` the role `role`. Becoming a guest starts the 14-day guest
/// clock; leaving guest ends it (the account no longer expires).
pub async fn set_user_role(db: &PgPool, email: &str, role: &str) -> Result<(), RoleError> {
    if get(db, role).await?.is_none() {
        return Err(RoleError::NotFound(format!("no role {role}")));
    }
    let r = sqlx::query(
        "UPDATE users SET role = $2,
                expires_at = CASE
                    WHEN $2 = 'guest' THEN COALESCE(expires_at, now() + make_interval(days => $3))
                    WHEN role = 'guest' THEN NULL
                    ELSE expires_at END
          WHERE email = lower($1)",
    )
    .bind(email)
    .bind(role)
    .bind(crate::db::GUEST_DAYS as i32)
    .execute(db)
    .await?;
    if r.rows_affected() == 0 {
        return Err(RoleError::NotFound(format!("no user {email}")));
    }
    Ok(())
}

pub async fn exists(db: &PgPool, role: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM roles WHERE name = $1)")
        .bind(role)
        .fetch_one(db)
        .await
}

// ------------------------------------------------------------------ HTTP

macro_rules! guard {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(r) => return r,
        }
    };
}

fn functions_json() -> serde_json::Value {
    json!(FUNCTIONS)
}

/// GET /admin/roles: the function list and every role with its grants.
pub async fn http_list(State(s): State<AppState>, h: HeaderMap) -> Response {
    guard!(admin(&s, &h).await);
    match list(&s.db).await {
        Ok(roles) => {
            Json(json!({"functions": functions_json(), "roles": roles, "builtin": BUILTIN_ROLES}))
                .into_response()
        }
        Err(e) => RoleError::Db(e).into_response(),
    }
}

#[derive(Deserialize)]
pub struct NewRole {
    name: String,
    #[serde(default)]
    description: String,
    from: Option<String>,
}

/// POST /admin/roles {name, description?, from?}
pub async fn http_create(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<NewRole>,
) -> Response {
    guard!(admin(&s, &h).await);
    match create(&s.db, &b.name, &b.description, b.from.as_deref()).await {
        Ok(r) => (axum::http::StatusCode::CREATED, Json(r)).into_response(),
        Err(e) => e.into_response(),
    }
}

/// DELETE /admin/roles/{name}
pub async fn http_remove(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    guard!(admin(&s, &h).await);
    match remove(&s.db, &name).await {
        Ok(()) => Json(json!({"removed": name})).into_response(),
        Err(e) => e.into_response(),
    }
}

#[derive(Deserialize)]
pub struct SetGrant {
    function: String,
    state: String,
}

/// PUT /admin/roles/{name}/grants {function, state: on|off|hidden}
pub async fn http_set_grant(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(name): Path<String>,
    Json(b): Json<SetGrant>,
) -> Response {
    guard!(admin(&s, &h).await);
    let Some(g) = Grant::parse(&b.state) else {
        return api_error(
            400,
            "invalid_request_error",
            "state must be on, off or hidden",
        );
    };
    match set_grant(&s.db, &name, &b.function, g).await {
        Ok(r) => Json(r).into_response(),
        Err(e) => e.into_response(),
    }
}

#[derive(Deserialize)]
pub struct UserRole {
    email: String,
    role: String,
}

/// PUT /admin/users/role {email, role}
pub async fn http_set_user_role(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<UserRole>,
) -> Response {
    guard!(admin(&s, &h).await);
    match set_user_role(&s.db, &b.email, &b.role).await {
        Ok(()) => Json(json!({"email": b.email.to_lowercase(), "role": b.role})).into_response(),
        Err(e) => e.into_response(),
    }
}
