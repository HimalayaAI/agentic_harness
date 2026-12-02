//! Jobs and schedules (findings/00 §12 week 6).
//!
//! * A job is a prompt + repo + budget (+ optional cron, UTC).
//! * The scheduler turns due crons into queued runs; one live run per job.
//! * Runners claim runs with `FOR UPDATE SKIP LOCKED`, so two runners never
//!   get the same run. A claim mints a short-lived token for the job's owner
//!   and team: the gateway's budgets and ledger apply to unattended work too.
//! * Runs stream events (idempotent, gap-refusing, like session sync) and
//!   finish into the owner's outbox. A runner that stops heart-beating loses
//!   the run, which is retried up to 3 attempts in total.

use crate::db::Principal;
use crate::{AppState, api_error, tokens};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::str::FromStr;
use uuid::Uuid;

/// Runs whose runner hasn't been heard from for this long are reaped.
pub const HEARTBEAT_TIMEOUT_SECS: i64 = 300;
/// Lifetime of the token a claim mints.
pub const RUN_TOKEN_HOURS: i64 = 3;
pub const MAX_ATTEMPTS: i32 = 3;

/// The next fire time strictly after `after` for a 5-field UTC cron.
pub fn next_after(cron: &str, after: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    let c = croner::Cron::from_str(cron).map_err(|e| format!("cron '{cron}': {e}"))?;
    c.find_next_occurrence(&after, false)
        .map_err(|e| format!("cron '{cron}': {e}"))
}

#[derive(Deserialize)]
pub struct NewJob {
    pub name: String,
    pub prompt: String,
    pub repo: String,
    #[serde(default)]
    pub r#ref: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    pub budget_usd: f64,
    #[serde(default)]
    pub cron: Option<String>,
}

pub async fn create_job(db: &PgPool, p: &Principal, j: &NewJob) -> Result<Uuid, String> {
    if !(j.budget_usd > 0.0 && j.budget_usd <= 100.0) {
        return Err("budget_usd must be between 0 and 100".into());
    }
    let repo = j.repo.trim();
    let ok_repo = ["https://", "ssh://", "git@", "file://"]
        .iter()
        .any(|s| repo.starts_with(s));
    if !ok_repo || repo.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("repo must be an https://, ssh://, git@ or file:// git URL".into());
    }
    let next = match &j.cron {
        Some(c) => Some(next_after(c, Utc::now())?),
        None => None,
    };
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO jobs (id, team_id, owner_id, name, prompt, repo, ref, model, budget_micros, cron, next_run_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(id)
    .bind(p.team_id)
    .bind(p.user_id)
    .bind(&j.name)
    .bind(&j.prompt)
    .bind(repo)
    .bind(j.r#ref.clone().unwrap_or_else(|| "HEAD".into()))
    .bind(j.model.clone().unwrap_or_else(|| "claude-opus-5-5".into()))
    .bind((j.budget_usd * 1e6).round() as i64)
    .bind(&j.cron)
    .bind(next)
    .execute(db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => format!("a job named {} already exists in your team", j.name),
        sqlx::Error::Database(d) if d.is_check_violation() => "invalid job (name: lowercase letters, digits, . _ -)".into(),
        _ => e.to_string(),
    })?;
    Ok(id)
}

/// Queue a run. If one is already queued or running, return that one.
pub async fn enqueue(db: &PgPool, job: Uuid, trigger: &str, attempt: i32) -> sqlx::Result<Uuid> {
    let id = Uuid::now_v7();
    let r = sqlx::query(
        "INSERT INTO job_runs (id, job_id, status, trigger, attempt) VALUES ($1, $2, 'queued', $3, $4)
         ON CONFLICT (job_id) WHERE status IN ('queued','running') DO NOTHING",
    )
    .bind(id)
    .bind(job)
    .bind(trigger)
    .bind(attempt)
    .execute(db)
    .await?;
    if r.rows_affected() == 1 {
        return Ok(id);
    }
    sqlx::query_scalar(
        "SELECT id FROM job_runs WHERE job_id = $1 AND status IN ('queued','running')",
    )
    .bind(job)
    .fetch_one(db)
    .await
}

/// Turn due schedules into queued runs and move each job's next time on.
/// Returns how many runs were queued.
pub async fn schedule_due(db: &PgPool, now: DateTime<Utc>) -> sqlx::Result<u64> {
    let mut tx = db.begin().await?;
    let due = sqlx::query(
        "SELECT id, cron FROM jobs WHERE enabled AND cron IS NOT NULL AND next_run_at <= $1
          FOR UPDATE SKIP LOCKED",
    )
    .bind(now)
    .fetch_all(&mut *tx)
    .await?;
    let mut n = 0;
    for r in due {
        let (id, cron): (Uuid, String) = (r.get("id"), r.get("cron"));
        let q = sqlx::query(
            "INSERT INTO job_runs (id, job_id, status, trigger) VALUES ($1, $2, 'queued', 'schedule')
             ON CONFLICT (job_id) WHERE status IN ('queued','running') DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        n += q.rows_affected();
        // Skip missed slots: the next time is after *now*, not after the
        // stale slot (a down scheduler doesn't replay a backlog).
        let next = next_after(&cron, now).ok();
        sqlx::query(
            "UPDATE jobs SET next_run_at = $2, enabled = enabled AND $2 IS NOT NULL WHERE id = $1",
        )
        .bind(id)
        .bind(next)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(n)
}

/// Runs whose runner went quiet: retry (new run, next attempt) or fail.
pub async fn reap_stale(db: &PgPool) -> sqlx::Result<u64> {
    let mut tx = db.begin().await?;
    let stale = sqlx::query(
        "SELECT id, job_id, attempt, token_id FROM job_runs
          WHERE status = 'running' AND heartbeat_at < now() - make_interval(secs => $1)
          FOR UPDATE SKIP LOCKED",
    )
    .bind(HEARTBEAT_TIMEOUT_SECS as f64)
    .fetch_all(&mut *tx)
    .await?;
    for r in &stale {
        let (id, job, attempt): (Uuid, Uuid, i32) =
            (r.get("id"), r.get("job_id"), r.get("attempt"));
        sqlx::query(
            "UPDATE job_runs SET status = 'failed', finished_at = now(),
                    outcome = '{\"reason\":\"Error\",\"detail\":\"runner stopped responding\"}'
              WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if let Some(t) = r.get::<Option<Uuid>, _>("token_id") {
            sqlx::query(
                "UPDATE tokens SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL",
            )
            .bind(t)
            .execute(&mut *tx)
            .await?;
        }
        if attempt < MAX_ATTEMPTS {
            sqlx::query(
                "INSERT INTO job_runs (id, job_id, status, trigger, attempt) VALUES ($1, $2, 'queued', 'retry', $3)
                 ON CONFLICT (job_id) WHERE status IN ('queued','running') DO NOTHING",
            )
            .bind(Uuid::now_v7())
            .bind(job)
            .bind(attempt + 1)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(stale.len() as u64)
}

pub struct Claim {
    pub run_id: Uuid,
    pub job_id: Uuid,
    pub name: String,
    pub prompt: String,
    pub repo: String,
    pub r#ref: String,
    pub model: String,
    pub budget_usd: f64,
    pub attempt: i32,
    /// For the job's owner and team; revoked when the run ends.
    pub token: String,
}

/// Take the oldest queued run. Concurrent claims skip each other's rows.
pub async fn claim(db: &PgPool, runner: Uuid) -> sqlx::Result<Option<Claim>> {
    let mut tx = db.begin().await?;
    let row = sqlx::query(
        "SELECT r.id, r.job_id, r.attempt, j.name, j.prompt, j.repo, j.ref, j.model, j.budget_micros,
                j.owner_id, j.team_id
           FROM job_runs r JOIN jobs j ON j.id = r.job_id
          WHERE r.status = 'queued'
          ORDER BY r.queued_at
          LIMIT 1
          FOR UPDATE OF r SKIP LOCKED",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        return Ok(None);
    };
    let run_id: Uuid = r.get("id");
    // Unattended work is billed and capped like the owner's own use.
    let t = tokens::generate();
    let token_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO tokens (id, user_id, team_id, hash, prefix, name, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(hours => $7))",
    )
    .bind(token_id)
    .bind(r.get::<Uuid, _>("owner_id"))
    .bind(r.get::<Uuid, _>("team_id"))
    .bind(&t.hash)
    .bind(&t.handle)
    .bind(format!("job run {run_id}"))
    .bind(RUN_TOKEN_HOURS as i32)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE job_runs SET status = 'running', started_at = now(), heartbeat_at = now(),
                runner_id = $2, token_id = $3 WHERE id = $1",
    )
    .bind(run_id)
    .bind(runner)
    .bind(token_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(Claim {
        run_id,
        job_id: r.get("job_id"),
        name: r.get("name"),
        prompt: r.get("prompt"),
        repo: r.get("repo"),
        r#ref: r.get("ref"),
        model: r.get("model"),
        budget_usd: r.get::<i64, _>("budget_micros") as f64 / 1e6,
        attempt: r.get("attempt"),
        token: t.secret,
    }))
}

/// Append run events; idempotent by sequence number, gaps refused.
/// Also counts as a heartbeat. Returns Ok(stored) or Err(stored) on a gap.
pub async fn append_events(
    db: &PgPool,
    run: Uuid,
    runner: Uuid,
    from: i64,
    events: &[Value],
) -> sqlx::Result<Option<Result<i64, i64>>> {
    let mut tx = db.begin().await?;
    let row = sqlx::query(
        "SELECT event_count FROM job_runs WHERE id = $1 AND runner_id = $2 AND status = 'running' FOR UPDATE",
    )
    .bind(run)
    .bind(runner)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let have: i64 = row.get("event_count");
    if from > have {
        return Ok(Some(Err(have)));
    }
    let mut n = have;
    for (i, e) in events.iter().enumerate() {
        let seq = from + i as i64;
        if seq < have {
            continue;
        }
        sqlx::query("INSERT INTO job_run_events (run_id, seq, body) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
            .bind(run)
            .bind(seq)
            .bind(e)
            .execute(&mut *tx)
            .await?;
        n = seq + 1;
    }
    sqlx::query("UPDATE job_runs SET event_count = $2, heartbeat_at = now() WHERE id = $1")
        .bind(run)
        .bind(n)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(Ok(n)))
}

/// End a run: record the outcome, revoke its token, notify the owner.
pub async fn finish(
    db: &PgPool,
    run: Uuid,
    runner: Uuid,
    status: &str,
    outcome: &Value,
) -> sqlx::Result<bool> {
    if !["done", "failed", "needs_input", "cancelled"].contains(&status) {
        return Ok(false);
    }
    let mut tx = db.begin().await?;
    let row = sqlx::query(
        "UPDATE job_runs SET status = $3, finished_at = now(), outcome = $4
          WHERE id = $1 AND runner_id = $2 AND status = 'running'
          RETURNING job_id, token_id",
    )
    .bind(run)
    .bind(runner)
    .bind(status)
    .bind(outcome)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        return Ok(false);
    };
    if let Some(t) = r.get::<Option<Uuid>, _>("token_id") {
        sqlx::query("UPDATE tokens SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
            .bind(t)
            .execute(&mut *tx)
            .await?;
    }
    let job: Uuid = r.get("job_id");
    sqlx::query(
        "INSERT INTO outbox (user_id, kind, body)
         SELECT owner_id, 'job_result', jsonb_build_object('job', name, 'job_id', id, 'run_id', $2::uuid,
                'status', $3::text, 'outcome', $4::jsonb)
           FROM jobs WHERE id = $1",
    )
    .bind(job)
    .bind(run)
    .bind(status)
    .bind(outcome)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

// ------------------------------------------------------------- handlers

fn db_err(e: sqlx::Error) -> Response {
    api_error(500, "api_error", format!("hald database: {e}"))
}

async fn member(state: &AppState, h: &HeaderMap) -> Result<Principal, Response> {
    let p = crate::gateway::principal(state, h).await?;
    if !state.authz.allows(&p, crate::authz::Action::UseJobs) {
        return Err(api_error(
            403,
            "permission_error",
            "this account can't use jobs",
        ));
    }
    Ok(p)
}

async fn runner(state: &AppState, h: &HeaderMap) -> Result<Principal, Response> {
    let p = crate::gateway::principal(state, h).await?;
    if !state.authz.allows(&p, crate::authz::Action::RunJobs) {
        return Err(api_error(
            403,
            "permission_error",
            "this needs a runner token",
        ));
    }
    Ok(p)
}

pub async fn create(State(s): State<AppState>, h: HeaderMap, Json(j): Json<NewJob>) -> Response {
    let p = match member(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match create_job(&s.db, &p, &j).await {
        Ok(id) => Json(json!({"id": id, "name": j.name})).into_response(),
        Err(e) => api_error(400, "invalid_request_error", e),
    }
}

/// The caller's team's jobs, each with its latest run.
pub async fn list(State(s): State<AppState>, h: HeaderMap) -> Response {
    let p = match member(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let rows = sqlx::query(
        "SELECT j.id, j.name, j.repo, j.cron, j.next_run_at, j.enabled, j.budget_micros,
                r.id AS run_id, r.status, r.queued_at, r.finished_at
           FROM jobs j
           LEFT JOIN LATERAL (SELECT * FROM job_runs WHERE job_id = j.id ORDER BY queued_at DESC LIMIT 1) r ON true
          WHERE j.team_id = $1 ORDER BY j.name",
    )
    .bind(p.team_id)
    .fetch_all(&s.db)
    .await;
    match rows {
        Ok(rows) => Json(
            rows.iter()
                .map(|r| {
                    json!({
                        "id": r.get::<Uuid, _>("id"), "name": r.get::<String, _>("name"),
                        "repo": r.get::<String, _>("repo"), "cron": r.get::<Option<String>, _>("cron"),
                        "next_run_at": r.get::<Option<DateTime<Utc>>, _>("next_run_at"),
                        "enabled": r.get::<bool, _>("enabled"),
                        "budget_usd": r.get::<i64, _>("budget_micros") as f64 / 1e6,
                        "last_run": r.get::<Option<Uuid>, _>("run_id").map(|id| json!({
                            "id": id, "status": r.get::<Option<String>, _>("status"),
                            "queued_at": r.get::<Option<DateTime<Utc>>, _>("queued_at"),
                            "finished_at": r.get::<Option<DateTime<Utc>>, _>("finished_at")})),
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => db_err(e),
    }
}

/// A job by id or name, in the caller's team.
async fn team_job(db: &PgPool, p: &Principal, key: &str) -> sqlx::Result<Option<Uuid>> {
    let by_id = Uuid::parse_str(key).ok();
    sqlx::query_scalar("SELECT id FROM jobs WHERE team_id = $1 AND (id = $2 OR name = $3)")
        .bind(p.team_id)
        .bind(by_id)
        .bind(key)
        .fetch_optional(db)
        .await
}

pub async fn run_now(State(s): State<AppState>, h: HeaderMap, Path(key): Path<String>) -> Response {
    let p = match member(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match team_job(&s.db, &p, &key).await {
        Ok(Some(job)) => match enqueue(&s.db, job, "manual", 1).await {
            Ok(run) => Json(json!({"run_id": run})).into_response(),
            Err(e) => db_err(e),
        },
        Ok(None) => api_error(404, "not_found_error", "no such job in your team"),
        Err(e) => db_err(e),
    }
}

pub async fn disable(State(s): State<AppState>, h: HeaderMap, Path(key): Path<String>) -> Response {
    let p = match member(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match team_job(&s.db, &p, &key).await {
        Ok(Some(job)) => {
            let _ = sqlx::query("UPDATE jobs SET enabled = false WHERE id = $1")
                .bind(job)
                .execute(&s.db)
                .await;
            Json(json!({"id": job, "enabled": false})).into_response()
        }
        Ok(None) => api_error(404, "not_found_error", "no such job in your team"),
        Err(e) => db_err(e),
    }
}

/// A run the caller may see: their team's, or any for admins.
async fn visible_run(db: &PgPool, p: &Principal, run: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM job_runs r JOIN jobs j ON j.id = r.job_id
                         WHERE r.id = $1 AND (j.team_id = $2 OR $3))",
    )
    .bind(run)
    .bind(p.team_id)
    .bind(p.is_admin())
    .fetch_one(db)
    .await
}

#[derive(Deserialize)]
pub struct After {
    #[serde(default)]
    after: i64,
}

/// For `hal attach`: the run's state and its events after `after`.
pub async fn run_events(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(run): Path<Uuid>,
    Query(q): Query<After>,
) -> Response {
    let p = match member(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match visible_run(&s.db, &p, run).await {
        Ok(true) => {}
        Ok(false) => return api_error(404, "not_found_error", "no such run"),
        Err(e) => return db_err(e),
    }
    let st = sqlx::query("SELECT status, outcome, event_count FROM job_runs WHERE id = $1")
        .bind(run)
        .fetch_one(&s.db)
        .await;
    let ev: sqlx::Result<Vec<(i64, Value)>> =
        sqlx::query_as("SELECT seq, body FROM job_run_events WHERE run_id = $1 AND seq >= $2 ORDER BY seq LIMIT 500")
            .bind(run)
            .bind(q.after.max(0))
            .fetch_all(&s.db)
            .await;
    match (st, ev) {
        (Ok(st), Ok(ev)) => Json(json!({
            "status": st.get::<String, _>("status"),
            "outcome": st.get::<Option<Value>, _>("outcome"),
            "event_count": st.get::<i64, _>("event_count"),
            "events": ev.iter().map(|(seq, b)| json!({"seq": seq, "event": b})).collect::<Vec<_>>(),
        }))
        .into_response(),
        (Err(e), _) | (_, Err(e)) => db_err(e),
    }
}

/// Unread notifications; marks them read.
pub async fn notifications(State(s): State<AppState>, h: HeaderMap) -> Response {
    let p = match crate::gateway::principal(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    type Note = (i64, String, Value, DateTime<Utc>);
    let rows: sqlx::Result<Vec<Note>> = sqlx::query_as(
        "UPDATE outbox SET read_at = now() WHERE user_id = $1 AND read_at IS NULL
         RETURNING id, kind, body, created_at",
    )
    .bind(p.user_id)
    .fetch_all(&s.db)
    .await;
    match rows {
        Ok(mut rows) => {
            rows.sort_by_key(|r| r.0);
            Json(
                rows.iter()
                    .map(|r| json!({"id": r.0, "kind": r.1, "body": r.2, "at": r.3}))
                    .collect::<Vec<_>>(),
            )
            .into_response()
        }
        Err(e) => db_err(e),
    }
}

// ----------------------------------------------------------- runner API

pub async fn runner_claim(State(s): State<AppState>, h: HeaderMap) -> Response {
    let p = match runner(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match claim(&s.db, p.user_id).await {
        Ok(Some(c)) => Json(json!({
            "run_id": c.run_id, "job_id": c.job_id, "name": c.name, "prompt": c.prompt,
            "repo": c.repo, "ref": c.r#ref, "model": c.model, "budget_usd": c.budget_usd,
            "attempt": c.attempt, "token": c.token,
        }))
        .into_response(),
        Ok(None) => axum::http::StatusCode::NO_CONTENT.into_response(),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct EventsIn {
    from: i64,
    events: Vec<Value>,
}

pub async fn runner_events(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(run): Path<Uuid>,
    Json(b): Json<EventsIn>,
) -> Response {
    let p = match runner(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if b.from < 0 || b.events.len() > 1000 {
        return api_error(400, "invalid_request_error", "bad offset or batch size");
    }
    match append_events(&s.db, run, p.user_id, b.from, &b.events).await {
        Ok(Some(Ok(n))) => Json(json!({"stored": n})).into_response(),
        Ok(Some(Err(n))) => (
            axum::http::StatusCode::CONFLICT,
            Json(json!({"stored": n, "error": {"type": "gap", "message": format!("resend from {n}")}})),
        )
            .into_response(),
        Ok(None) => api_error(409, "invalid_request_error", "this run isn't running on this runner (it may have been reaped)"),
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct FinishIn {
    status: String,
    outcome: Value,
}

pub async fn runner_finish(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(run): Path<Uuid>,
    Json(b): Json<FinishIn>,
) -> Response {
    let p = match runner(&s, &h).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match finish(&s.db, run, p.user_id, &b.status, &b.outcome).await {
        Ok(true) => Json(json!({"run_id": run, "status": b.status})).into_response(),
        Ok(false) => api_error(
            409,
            "invalid_request_error",
            "this run isn't running on this runner, or the status is invalid",
        ),
        Err(e) => db_err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_next_times_are_utc_and_strictly_after() {
        let t: DateTime<Utc> = "2026-12-02T01:59:30Z".parse().unwrap();
        assert_eq!(
            next_after("0 2 * * *", t).unwrap().to_rfc3339(),
            "2026-12-02T02:00:00+00:00"
        );
        let at_two: DateTime<Utc> = "2026-12-02T02:00:00Z".parse().unwrap();
        assert_eq!(
            next_after("0 2 * * *", at_two).unwrap().to_rfc3339(),
            "2026-12-03T02:00:00+00:00"
        );
        assert!(next_after("not a cron", t).is_err());
    }
}
