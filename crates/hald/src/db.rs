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
    /// May use the lab's Claude through the gateway (guests: no, by default).
    pub claude_access: bool,
    /// When the account ends (always set for guests).
    pub account_expires_at: Option<DateTime<Utc>>,
}

/// Guest tokens last this long, with no refresh (findings/00 §9).
pub const GUEST_TOKEN_HOURS: i32 = 8;
/// Default guest account lifetime.
pub const GUEST_DAYS: i64 = 14;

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
        "SELECT t.id AS token_id, u.id AS user_id, u.email, u.role, tm.id AS team_id, tm.name AS team,
                u.claude_access, u.expires_at AS account_expires_at
           FROM tokens t
           JOIN users u ON u.id = t.user_id
           JOIN teams tm ON tm.id = t.team_id
           JOIN memberships m ON m.user_id = u.id AND m.team_id = tm.id
          WHERE t.hash = $1
            AND t.revoked_at IS NULL
            AND (t.expires_at IS NULL OR t.expires_at > now())
            AND (u.expires_at IS NULL OR u.expires_at > now())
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
        claude_access: r.get("claude_access"),
        account_expires_at: r.get("account_expires_at"),
    };
    // Best effort; never fail a request over bookkeeping.
    let _ = sqlx::query("UPDATE tokens SET last_used_at = now() WHERE id = $1")
        .bind(p.token_id)
        .execute(db)
        .await;
    Ok(Some(p))
}

pub async fn create_user(db: &PgPool, email: &str, name: &str, role: &str) -> sqlx::Result<Uuid> {
    create_user_until(db, email, name, role, None).await
}

/// Create a user; guests always get an end date (`days`, default 14) and no
/// lab Claude access until an admin grants it.
pub async fn create_user_until(
    db: &PgPool,
    email: &str,
    name: &str,
    role: &str,
    days: Option<i64>,
) -> sqlx::Result<Uuid> {
    let id = Uuid::new_v4();
    let guest = role == "guest";
    let expires = match (guest, days) {
        (true, d) => {
            Some(Utc::now() + chrono::Duration::days(d.unwrap_or(GUEST_DAYS).clamp(1, 365)))
        }
        (false, Some(d)) => Some(Utc::now() + chrono::Duration::days(d.clamp(1, 3650))),
        (false, None) => None,
    };
    sqlx::query(
        "INSERT INTO users (id, email, name, role, expires_at, claude_access)
         VALUES ($1, lower($2), $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(email)
    .bind(name)
    .bind(role)
    .bind(expires)
    .bind(!guest)
    .execute(db)
    .await?;
    Ok(id)
}

/// Let a user use (or stop using) the lab's Claude through the gateway.
pub async fn set_claude_access(db: &PgPool, email: &str, allow: bool) -> sqlx::Result<bool> {
    let r = sqlx::query("UPDATE users SET claude_access = $2 WHERE email = lower($1)")
        .bind(email)
        .bind(allow)
        .execute(db)
        .await?;
    Ok(r.rows_affected() == 1)
}

/// A user's role and account end, for token lifetimes.
async fn user_limits(db: &PgPool, user: Uuid) -> sqlx::Result<(String, Option<DateTime<Utc>>)> {
    let r = sqlx::query("SELECT role, expires_at FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(db)
        .await?;
    Ok((r.get("role"), r.get("expires_at")))
}

/// A token's end: what was asked, but never past the account's end, and at
/// most 8 hours for guests.
fn token_end(
    asked: Option<DateTime<Utc>>,
    role: &str,
    account: Option<DateTime<Utc>>,
) -> Option<DateTime<Utc>> {
    let mut end = asked;
    if role == "guest" {
        let cap = Utc::now() + chrono::Duration::hours(GUEST_TOKEN_HOURS as i64);
        end = Some(end.map_or(cap, |e| e.min(cap)));
    }
    match (end, account) {
        (Some(e), Some(a)) => Some(e.min(a)),
        (None, Some(a)) => Some(a),
        (e, None) => e,
    }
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
    let (role, account) = user_limits(db, user).await?;
    let expires_at = token_end(expires_at, &role, account);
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

// ------------------------------------------------------------------ invites

const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// `XXXX-XXXX-XXXX` from a 32-letter alphabet without look-alikes (60 bits).
fn invite_code() -> String {
    let mut raw = [0u8; 12];
    getrandom::fill(&mut raw).expect("OS randomness");
    let chars: Vec<char> = raw
        .iter()
        .map(|b| CODE_ALPHABET[(*b as usize) % CODE_ALPHABET.len()] as char)
        .collect();
    chars
        .chunks(4)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

fn code_hash(code: &str) -> Vec<u8> {
    let norm: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    tokens::hash(&norm)
}

pub async fn create_invite(
    db: &PgPool,
    user: Uuid,
    team: Uuid,
    by: Uuid,
    token_days: i32,
) -> sqlx::Result<(String, DateTime<Utc>)> {
    let code = invite_code();
    let (role, account) = user_limits(db, user).await?;
    let mut expires = Utc::now() + chrono::Duration::days(7);
    if let Some(a) = account {
        expires = expires.min(a);
    }
    // Guest invites become 8-hour tokens.
    let hours = (role == "guest").then_some(GUEST_TOKEN_HOURS);
    sqlx::query(
        "INSERT INTO invites (code_hash, user_id, team_id, created_by, expires_at, token_days, token_hours)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(code_hash(&code))
    .bind(user)
    .bind(team)
    .bind(by)
    .bind(expires)
    .bind(token_days.clamp(1, 3650))
    .bind(hours)
    .execute(db)
    .await?;
    Ok((code, expires))
}

pub struct Redeemed {
    pub token: tokens::NewToken,
    pub email: String,
    pub team: String,
    pub role: String,
    pub expires_at: DateTime<Utc>,
}

/// Exchange a valid, unused invite for a new token, atomically.
pub async fn redeem_invite(db: &PgPool, code: &str, name: &str) -> sqlx::Result<Option<Redeemed>> {
    let mut tx = db.begin().await?;
    let row = sqlx::query(
        "SELECT i.user_id, i.team_id, i.token_days, i.token_hours, u.email, u.role,
                u.expires_at AS account_expires_at, t.name AS team
           FROM invites i JOIN users u ON u.id = i.user_id JOIN teams t ON t.id = i.team_id
          WHERE i.code_hash = $1 AND i.used_at IS NULL AND i.expires_at > now() AND NOT u.disabled
            AND (u.expires_at IS NULL OR u.expires_at > now())
          FOR UPDATE OF i",
    )
    .bind(code_hash(code))
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else { return Ok(None) };
    let (user, team): (Uuid, Uuid) = (r.get("user_id"), r.get("team_id"));
    let days: i32 = r.get("token_days");
    let hours: Option<i32> = r.get("token_hours");
    let role: String = r.get("role");
    let asked = Utc::now()
        + match hours {
            Some(h) => chrono::Duration::hours(h as i64),
            None => chrono::Duration::days(days as i64),
        };
    let expires_at = token_end(Some(asked), &role, r.get("account_expires_at")).unwrap_or(asked);
    let t = tokens::generate();
    let token_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO tokens (id, user_id, team_id, hash, prefix, name, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(token_id)
    .bind(user)
    .bind(team)
    .bind(&t.hash)
    .bind(&t.handle)
    .bind(name)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE invites SET used_at = now(), token_id = $2 WHERE code_hash = $1")
        .bind(code_hash(code))
        .bind(token_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(Redeemed {
        token: t,
        email: r.get("email"),
        team: r.get("team"),
        role,
        expires_at,
    }))
}

// ----------------------------------------------------------- console sessions

#[derive(Debug, Clone)]
pub struct ConsoleUser {
    pub user_id: Uuid,
    pub email: String,
    pub role: String,
    pub csrf: String,
}

/// Returns (cookie secret, csrf token). The session lasts 12 hours.
pub async fn create_session(db: &PgPool, user: Uuid) -> sqlx::Result<(String, String)> {
    let secret = tokens::generate().secret;
    let csrf = tokens::generate().secret[tokens::PREFIX.len()..].to_string();
    sqlx::query(
        "INSERT INTO console_sessions (id_hash, user_id, csrf, expires_at)
         VALUES ($1, $2, $3, now() + interval '12 hours')",
    )
    .bind(tokens::hash(&secret))
    .bind(user)
    .bind(&csrf)
    .execute(db)
    .await?;
    // Opportunistic cleanup of expired sessions.
    let _ = sqlx::query("DELETE FROM console_sessions WHERE expires_at < now()")
        .execute(db)
        .await;
    Ok((secret, csrf))
}

pub async fn session_user(db: &PgPool, secret: &str) -> sqlx::Result<Option<ConsoleUser>> {
    let row = sqlx::query(
        "SELECT u.id, u.email, u.role, s.csrf FROM console_sessions s JOIN users u ON u.id = s.user_id
          WHERE s.id_hash = $1 AND s.expires_at > now() AND NOT u.disabled",
    )
    .bind(tokens::hash(secret))
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| ConsoleUser {
        user_id: r.get("id"),
        email: r.get("email"),
        role: r.get("role"),
        csrf: r.get("csrf"),
    }))
}

pub async fn delete_session(db: &PgPool, secret: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM console_sessions WHERE id_hash = $1")
        .bind(tokens::hash(secret))
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_disabled(db: &PgPool, user: Uuid, disabled: bool) -> sqlx::Result<()> {
    sqlx::query("UPDATE users SET disabled = $2 WHERE id = $1")
        .bind(user)
        .bind(disabled)
        .execute(db)
        .await?;
    if disabled {
        sqlx::query("DELETE FROM console_sessions WHERE user_id = $1")
            .bind(user)
            .execute(db)
            .await?;
    }
    Ok(())
}

// ------------------------------------------------------------------ reports

#[derive(Debug, Clone, Serialize)]
pub struct MonthTotals {
    pub cost_micros: i64,
    pub requests: i64,
    pub active_users: i64,
    pub failed: i64,
}

pub async fn month_totals(db: &PgPool) -> sqlx::Result<MonthTotals> {
    let r = sqlx::query(
        "SELECT COALESCE(SUM(cost_micros) FILTER (WHERE status = 'settled'), 0)::BIGINT AS cost,
                COUNT(*) FILTER (WHERE status = 'settled') AS requests,
                COUNT(DISTINCT user_id) FILTER (WHERE status = 'settled') AS users,
                COUNT(*) FILTER (WHERE status = 'failed') AS failed
           FROM ledger WHERE at >= date_trunc('month', now())",
    )
    .fetch_one(db)
    .await?;
    Ok(MonthTotals {
        cost_micros: r.get("cost"),
        requests: r.get("requests"),
        active_users: r.get("users"),
        failed: r.get("failed"),
    })
}

/// Settled spend per day for the last `days` days, oldest first, zero-filled.
pub async fn daily_spend(db: &PgPool, days: i32) -> sqlx::Result<Vec<(chrono::NaiveDate, i64)>> {
    let rows = sqlx::query(
        "SELECT d::date AS day, COALESCE(SUM(l.cost_micros), 0)::BIGINT AS cost
           FROM generate_series(current_date - ($1 - 1), current_date, interval '1 day') d
           LEFT JOIN ledger l ON l.at::date = d::date AND l.status = 'settled'
          GROUP BY d ORDER BY d",
    )
    .bind(days)
    .fetch_all(db)
    .await?;
    Ok(rows.iter().map(|r| (r.get("day"), r.get("cost"))).collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamSpend {
    pub team: String,
    pub cost_micros: i64,
    pub cap_micros: Option<i64>,
    pub members: i64,
}

pub async fn team_spend(db: &PgPool) -> sqlx::Result<Vec<TeamSpend>> {
    let rows = sqlx::query(
        "SELECT t.name, t.monthly_cap_micros,
                (SELECT COUNT(*) FROM memberships m WHERE m.team_id = t.id) AS members,
                COALESCE((SELECT SUM(cost_micros) FROM ledger l WHERE l.team_id = t.id
                           AND l.status = 'settled' AND l.at >= date_trunc('month', now())), 0)::BIGINT AS cost
           FROM teams t ORDER BY cost DESC, t.name",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| TeamSpend {
            team: r.get("name"),
            cost_micros: r.get("cost"),
            cap_micros: r.get("monthly_cap_micros"),
            members: r.get("members"),
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct UserRow {
    pub email: String,
    pub name: String,
    pub role: String,
    pub disabled: bool,
    pub cap_micros: Option<i64>,
    pub spent_micros: i64,
    pub teams: String,
}

pub async fn users_with_spend(db: &PgPool) -> sqlx::Result<Vec<UserRow>> {
    let rows = sqlx::query(
        "SELECT u.email, u.name, u.role, u.disabled, u.monthly_cap_micros,
                COALESCE((SELECT string_agg(t.name, ', ' ORDER BY t.name) FROM memberships m
                           JOIN teams t ON t.id = m.team_id WHERE m.user_id = u.id), '') AS teams,
                COALESCE((SELECT SUM(cost_micros) FROM ledger l WHERE l.user_id = u.id
                           AND l.status = 'settled' AND l.at >= date_trunc('month', now())), 0)::BIGINT AS spent
           FROM users u ORDER BY u.email",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| UserRow {
            email: r.get("email"),
            name: r.get("name"),
            role: r.get("role"),
            disabled: r.get("disabled"),
            cap_micros: r.get("monthly_cap_micros"),
            spent_micros: r.get("spent"),
            teams: r.get("teams"),
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct TokenRow {
    pub handle: String,
    pub email: String,
    pub team: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
}

pub async fn active_tokens(db: &PgPool) -> sqlx::Result<Vec<TokenRow>> {
    let rows = sqlx::query(
        "SELECT k.prefix, u.email, t.name AS team, k.name, k.created_at, k.last_used_at, k.expires_at
           FROM tokens k JOIN users u ON u.id = k.user_id JOIN teams t ON t.id = k.team_id
          WHERE k.revoked_at IS NULL AND (k.expires_at IS NULL OR k.expires_at > now())
          ORDER BY k.last_used_at DESC NULLS LAST, k.created_at DESC",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| TokenRow {
            handle: r.get("prefix"),
            email: r.get("email"),
            team: r.get("team"),
            name: r.get("name"),
            created_at: r.get("created_at"),
            last_used_at: r.get("last_used_at"),
            expires_at: r.get("expires_at"),
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestRow {
    pub at: DateTime<Utc>,
    pub email: String,
    pub team: String,
    pub model: String,
    pub status: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cost_micros: i64,
    pub upstream_status: Option<i32>,
}

/// Most recent gateway requests, optionally for one user or team.
pub async fn recent_requests(
    db: &PgPool,
    email: Option<&str>,
    team: Option<&str>,
    limit: i64,
) -> sqlx::Result<Vec<RequestRow>> {
    let rows = sqlx::query(
        "SELECT l.at, u.email, t.name AS team, l.model, l.status, l.input_tokens, l.output_tokens,
                l.cache_read_tokens, l.cost_micros, l.upstream_status
           FROM ledger l JOIN users u ON u.id = l.user_id JOIN teams t ON t.id = l.team_id
          WHERE ($1::TEXT IS NULL OR u.email = lower($1)) AND ($2::TEXT IS NULL OR t.name = $2)
          ORDER BY l.at DESC, l.id DESC LIMIT $3",
    )
    .bind(email)
    .bind(team)
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| RequestRow {
            at: r.get("at"),
            email: r.get("email"),
            team: r.get("team"),
            model: r.get("model"),
            status: r.get("status"),
            input_tokens: r.get("input_tokens"),
            output_tokens: r.get("output_tokens"),
            cache_read_tokens: r.get("cache_read_tokens"),
            cost_micros: r.get("cost_micros"),
            upstream_status: r.get("upstream_status"),
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct MyBudget {
    pub email: String,
    pub role: String,
    pub team: String,
    pub claude_access: bool,
    pub account_expires_at: Option<DateTime<Utc>>,
    pub user_spent_micros: i64,
    pub user_cap_micros: Option<i64>,
    pub team_spent_micros: i64,
    pub team_cap_micros: Option<i64>,
}

/// The caller's own spend and caps this month (what `reserve` checks).
pub async fn my_budget(db: &PgPool, p: &Principal) -> sqlx::Result<MyBudget> {
    let user_cap: Option<i64> =
        sqlx::query_scalar("SELECT monthly_cap_micros FROM users WHERE id = $1")
            .bind(p.user_id)
            .fetch_one(db)
            .await?;
    let team_cap: Option<i64> =
        sqlx::query_scalar("SELECT monthly_cap_micros FROM teams WHERE id = $1")
            .bind(p.team_id)
            .fetch_one(db)
            .await?;
    let user_spent: i64 = sqlx::query_scalar(spent_sql!("user_id"))
        .bind(p.user_id)
        .fetch_one(db)
        .await?;
    let team_spent: i64 = sqlx::query_scalar(spent_sql!("team_id"))
        .bind(p.team_id)
        .fetch_one(db)
        .await?;
    Ok(MyBudget {
        email: p.email.clone(),
        role: p.role.clone(),
        team: p.team.clone(),
        claude_access: p.claude_access,
        account_expires_at: p.account_expires_at,
        user_spent_micros: user_spent,
        user_cap_micros: user_cap,
        team_spent_micros: team_spent,
        team_cap_micros: team_cap,
    })
}
