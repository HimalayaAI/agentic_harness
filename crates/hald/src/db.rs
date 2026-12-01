//! Queries. Budgets are enforced here: `reserve` runs in a transaction that
//! locks the user and team rows, so concurrent requests can't both spend the
//! same remaining budget.

use crate::tokens;
use chrono::{DateTime, Utc};
use hal_proto::Usage;
use serde::Serialize;
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// Who a request acts for, resolved from a virtual token.
#[derive(Debug, Clone, Serialize)]
pub struct Principal {
    pub user_id: Uuid,
    pub email: String,
    pub role: String,
    pub team_id: Uuid,
    pub team: String,
    pub token_id: Uuid,
}

impl Principal {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

pub async fn authenticate(db: &PgPool, secret: &str) -> sqlx::Result<Option<Principal>> {
    if !tokens::looks_like_token(secret) {
        return Ok(None);
    }
    let row = sqlx::query(
        "SELECT t.id AS token_id, u.id AS user_id, u.email, u.role, tm.id AS team_id, tm.name AS team
           FROM tokens t
           JOIN users u ON u.id = t.user_id
           JOIN teams tm ON tm.id = t.team_id
           JOIN memberships m ON m.user_id = u.id AND m.team_id = tm.id
          WHERE t.hash = $1
            AND t.revoked_at IS NULL
            AND (t.expires_at IS NULL OR t.expires_at > now())
            AND NOT u.disabled",
    )
    .bind(tokens::hash(secret))
    .fetch_optional(db)
    .await?;
    let Some(r) = row else { return Ok(None) };
    let p = Principal {
        user_id: r.get("user_id"),
        email: r.get("email"),
        role: r.get("role"),
        team_id: r.get("team_id"),
        team: r.get("team"),
        token_id: r.get("token_id"),
    };
    // Best effort; never fail a request over bookkeeping.
    let _ = sqlx::query("UPDATE tokens SET last_used_at = now() WHERE id = $1")
        .bind(p.token_id)
        .execute(db)
        .await;
    Ok(Some(p))
}

pub async fn create_user(db: &PgPool, email: &str, name: &str, role: &str) -> sqlx::Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, email, name, role) VALUES ($1, lower($2), $3, $4)")
        .bind(id)
        .bind(email)
        .bind(name)
        .bind(role)
        .execute(db)
        .await?;
    Ok(id)
}

pub async fn user_id(db: &PgPool, email: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT id FROM users WHERE email = lower($1)")
        .bind(email)
        .fetch_optional(db)
        .await
}

pub async fn create_team(db: &PgPool, name: &str, cap: Option<i64>) -> sqlx::Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO teams (id, name, monthly_cap_micros) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(name)
        .bind(cap)
        .execute(db)
        .await?;
    Ok(id)
}

pub async fn team_id(db: &PgPool, name: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT id FROM teams WHERE name = $1")
        .bind(name)
        .fetch_optional(db)
        .await
}

pub async fn add_member(db: &PgPool, user: Uuid, team: Uuid, role: &str) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO memberships (user_id, team_id, role) VALUES ($1, $2, $3)
         ON CONFLICT (user_id, team_id) DO UPDATE SET role = EXCLUDED.role",
    )
    .bind(user)
    .bind(team)
    .bind(role)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn is_member(db: &PgPool, user: Uuid, team: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM memberships WHERE user_id = $1 AND team_id = $2)",
    )
    .bind(user)
    .bind(team)
    .fetch_one(db)
    .await
}

/// Issue a token; the secret is returned once and never stored.
pub async fn issue_token(
    db: &PgPool,
    user: Uuid,
    team: Uuid,
    name: &str,
    expires_at: Option<DateTime<Utc>>,
) -> sqlx::Result<tokens::NewToken> {
    let t = tokens::generate();
    sqlx::query(
        "INSERT INTO tokens (id, user_id, team_id, hash, prefix, name, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(Uuid::new_v4())
    .bind(user)
    .bind(team)
    .bind(&t.hash)
    .bind(&t.handle)
    .bind(name)
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok(t)
}

pub async fn revoke_token(db: &PgPool, handle: &str) -> sqlx::Result<bool> {
    let r = sqlx::query(
        "UPDATE tokens SET revoked_at = now() WHERE prefix = $1 AND revoked_at IS NULL",
    )
    .bind(handle)
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn set_user_cap(db: &PgPool, user: Uuid, cap: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("UPDATE users SET monthly_cap_micros = $2 WHERE id = $1")
        .bind(user)
        .bind(cap)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_team_cap(db: &PgPool, team: Uuid, cap: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("UPDATE teams SET monthly_cap_micros = $2 WHERE id = $1")
        .bind(team)
        .bind(cap)
        .execute(db)
        .await?;
    Ok(())
}

/// Spend this calendar month for one user or team: settled costs plus live
/// reservations (a reservation older than an hour is assumed abandoned).
/// A macro so the SQL stays a compile-time literal.
macro_rules! spent_sql {
    ($col:literal) => {
        concat!(
            "SELECT COALESCE(SUM(CASE
                WHEN status = 'settled' THEN cost_micros
                WHEN status = 'reserved' AND at > now() - interval '1 hour' THEN reserved_micros
                ELSE 0 END), 0)::BIGINT
               FROM ledger WHERE ",
            $col,
            " = $1 AND at >= date_trunc('month', now())"
        )
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetExceeded {
    pub scope: String,
    pub cap_micros: i64,
    pub spent_micros: i64,
}

#[derive(Debug)]
pub enum ReserveError {
    Budget(BudgetExceeded),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for ReserveError {
    fn from(e: sqlx::Error) -> Self {
        ReserveError::Db(e)
    }
}

pub struct Reservation {
    pub ledger_id: i64,
    pub reserved_micros: i64,
}

/// Reserve up to `estimate` against the user's and the team's monthly caps.
/// A request is refused only when a cap is already used up; otherwise it
/// reserves min(estimate, remaining), so the most a cap can be overshot by
/// is one request's estimation error.
pub async fn reserve(
    db: &PgPool,
    p: &Principal,
    model: &str,
    estimate: i64,
) -> Result<Reservation, ReserveError> {
    let mut tx = db.begin().await?;
    let user_cap: Option<i64> =
        sqlx::query_scalar("SELECT monthly_cap_micros FROM users WHERE id = $1 FOR UPDATE")
            .bind(p.user_id)
            .fetch_one(&mut *tx)
            .await?;
    let team_cap: Option<i64> =
        sqlx::query_scalar("SELECT monthly_cap_micros FROM teams WHERE id = $1 FOR UPDATE")
            .bind(p.team_id)
            .fetch_one(&mut *tx)
            .await?;
    let user_spent: i64 = sqlx::query_scalar(spent_sql!("user_id"))
        .bind(p.user_id)
        .fetch_one(&mut *tx)
        .await?;
    let team_spent: i64 = sqlx::query_scalar(spent_sql!("team_id"))
        .bind(p.team_id)
        .fetch_one(&mut *tx)
        .await?;
    let mut allowed = estimate.max(0);
    for (scope, cap, spent) in [
        (format!("user {}", p.email), user_cap, user_spent),
        (format!("team {}", p.team), team_cap, team_spent),
    ] {
        if let Some(cap) = cap {
            let remaining = cap - spent;
            if remaining <= 0 {
                return Err(ReserveError::Budget(BudgetExceeded {
                    scope,
                    cap_micros: cap,
                    spent_micros: spent,
                }));
            }
            allowed = allowed.min(remaining);
        }
    }
    let ledger_id: i64 = sqlx::query_scalar(
        "INSERT INTO ledger (user_id, team_id, token_id, model, status, reserved_micros)
         VALUES ($1, $2, $3, $4, 'reserved', $5) RETURNING id",
    )
    .bind(p.user_id)
    .bind(p.team_id)
    .bind(p.token_id)
    .bind(model)
    .bind(allowed)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Reservation {
        ledger_id,
        reserved_micros: allowed,
    })
}

pub struct Settlement {
    pub usage: Usage,
    pub cost_micros: i64,
    pub ok: bool,
    pub upstream_status: Option<u16>,
    pub request_id: Option<String>,
}

pub async fn settle(db: &PgPool, ledger_id: i64, s: &Settlement) -> sqlx::Result<()> {
    let u = &s.usage;
    sqlx::query(
        "UPDATE ledger SET status = $2, cost_micros = $3, input_tokens = $4, output_tokens = $5,
                cache_read_tokens = $6, cache_write_tokens = $7, upstream_status = $8,
                upstream_request_id = $9, settled_at = now()
          WHERE id = $1",
    )
    .bind(ledger_id)
    .bind(if s.ok { "settled" } else { "failed" })
    .bind(s.cost_micros)
    .bind(u.input_tokens as i64)
    .bind(u.output_tokens as i64)
    .bind(u.cache_read_input_tokens as i64)
    .bind(u.cache_creation_input_tokens as i64)
    .bind(s.upstream_status.map(i32::from))
    .bind(&s.request_id)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct UsageRow {
    pub email: String,
    pub team: String,
    pub requests: i64,
    pub cost_micros: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
}

/// This month's usage per user and team.
pub async fn usage_this_month(db: &PgPool) -> sqlx::Result<Vec<UsageRow>> {
    let rows = sqlx::query(
        "SELECT u.email, t.name AS team, COUNT(*) AS requests,
                COALESCE(SUM(l.cost_micros), 0)::BIGINT AS cost,
                COALESCE(SUM(l.input_tokens), 0)::BIGINT AS input,
                COALESCE(SUM(l.output_tokens), 0)::BIGINT AS output,
                COALESCE(SUM(l.cache_read_tokens), 0)::BIGINT AS cache_read
           FROM ledger l JOIN users u ON u.id = l.user_id JOIN teams t ON t.id = l.team_id
          WHERE l.at >= date_trunc('month', now()) AND l.status = 'settled'
          GROUP BY u.email, t.name ORDER BY cost DESC",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| UsageRow {
            email: r.get("email"),
            team: r.get("team"),
            requests: r.get("requests"),
            cost_micros: r.get("cost"),
            input_tokens: r.get("input"),
            output_tokens: r.get("output"),
            cache_read_tokens: r.get("cache_read"),
        })
        .collect())
}
