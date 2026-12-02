//! The self-improving loop, v0 (findings/00 §8).
//!
//! "HAL proposes improvements automatically, and promotes them only with
//! evidence plus human approval. Nothing auto-mutates shared state." The
//! nightly per-team dream reads the team's synced session outcomes and the
//! Commons, and writes *proposals* to the review queue, each with the
//! sessions it came from. A curator accepts or rejects them in the console.
//! The one automatic change is the playbook's own safety valve: a routing
//! switch rolls back when the local pass rate falls below 70%.
//!
//! v0 proposals are deterministic (no model call):
//! * **playbook lines**: a check command that confirmed the work in 3+
//!   sessions ("To verify a change, run `cargo test`.");
//! * **routing**: keep routine tasks local once local passes ≥80% over
//!   ≥30 routine tasks (and roll back under 70%);
//! * **Commons**: findings people reuse that expire within a week, to
//!   re-verify.

use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub const PLAYBOOK_MAX: usize = 200;
const CHECK_SESSIONS: usize = 3;
const ROUTING_MIN_TASKS: usize = 30;
const ROUTING_ON: f64 = 0.80;
const ROUTING_OFF: f64 = 0.70;

pub async fn playbook(db: &PgPool, team: Uuid) -> sqlx::Result<(i32, Vec<String>)> {
    let r = sqlx::query("SELECT version, lines FROM team_playbooks WHERE team_id = $1")
        .bind(team)
        .fetch_optional(db)
        .await?;
    Ok(match r {
        Some(r) => (
            r.get("version"),
            serde_json::from_value(r.get::<Value, _>("lines")).unwrap_or_default(),
        ),
        None => (0, vec![]),
    })
}

pub async fn routine_local(db: &PgPool, team: Uuid) -> sqlx::Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT routine_local FROM team_settings WHERE team_id = $1")
            .bind(team)
            .fetch_optional(db)
            .await?
            .unwrap_or(false),
    )
}

/// The team's outcome records from synced sessions, oldest first:
/// (session client id, outcome body).
async fn outcomes(db: &PgPool, team: Uuid) -> sqlx::Result<Vec<(String, Value)>> {
    let rows = sqlx::query(
        "SELECT s.client_id, e.body FROM session_events e JOIN sessions s ON s.id = e.session_id
          WHERE s.team_id = $1 AND e.kind = 'outcome' AND s.last_event_at > now() - interval '30 days'
          ORDER BY s.created_at, e.seq",
    )
    .bind(team)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| (r.get("client_id"), r.get("body")))
        .collect())
}

async fn propose(db: &PgPool, team: Uuid, key: &str, proposal: Value) -> sqlx::Result<bool> {
    let r = sqlx::query(
        "INSERT INTO review_queue (team_id, source, proposal, key) VALUES ($1, 'dream', $2, $3)
         ON CONFLICT (team_id, key) WHERE status = 'open' AND key IS NOT NULL DO NOTHING",
    )
    .bind(team)
    .bind(&proposal)
    .bind(key)
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

/// One dream pass for a team. Returns how many new proposals it opened.
pub async fn dream(db: &PgPool, team: Uuid) -> sqlx::Result<usize> {
    let outs = outcomes(db, team).await?;
    let (_, lines) = playbook(db, team).await?;
    let mut n = 0;

    // Playbook: checks that confirmed the work in several sessions.
    let mut checks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (sid, o) in &outs {
        let lc = &o["facts"]["last_check"];
        if o["reason"] == "Done"
            && lc["ok"] == true
            && let Some(cmd) = lc["command"]
                .as_str()
                .map(str::trim)
                .filter(|c| !c.is_empty() && c.len() <= 200)
        {
            checks
                .entry(cmd.to_string())
                .or_default()
                .insert(sid.clone());
        }
    }
    for (cmd, sessions) in checks {
        if sessions.len() < CHECK_SESSIONS || lines.iter().any(|l| l.contains(&format!("`{cmd}`")))
        {
            continue;
        }
        let line = format!(
            "To verify a change here, run `{cmd}` (it confirmed the work in {} sessions).",
            sessions.len()
        );
        let p = json!({"kind": "playbook_line", "title": format!("Add a playbook line: run `{cmd}` to verify"),
                       "line": line, "evidence": {"sessions": sessions}});
        n += propose(db, team, &format!("check:{cmd}"), p).await? as usize;
    }

    // Routing: the local lane's record on routine tasks.
    let routine: Vec<&(String, Value)> = outs
        .iter()
        .filter(|(_, o)| o["class"] == "routine" && o["lane"] == "local" && o["engine"] == "hal")
        .collect();
    let passed = routine
        .iter()
        .filter(|(_, o)| o["reason"] == "Done" && o["facts"]["unverified"] != true)
        .count();
    let rate = if routine.is_empty() {
        0.0
    } else {
        passed as f64 / routine.len() as f64
    };
    let on = routine_local(db, team).await?;
    let evidence: Vec<&String> = routine
        .iter()
        .map(|(s, _)| s)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !on && routine.len() >= ROUTING_MIN_TASKS && rate >= ROUTING_ON {
        let p = json!({"kind": "routing_local", "title": format!(
            "Keep routine tasks on the local model ({:.0}% passed over {} tasks)", rate * 100.0, routine.len()),
            "class": "routine", "rate": rate, "tasks": routine.len(), "evidence": {"sessions": evidence}});
        n += propose(db, team, "routing:routine", p).await? as usize;
    }
    if on && routine.len() >= 10 && rate < ROUTING_OFF {
        // The one automatic change: a safety rollback, recorded and visible.
        sqlx::query(
            "UPDATE team_settings SET routine_local = false, updated_at = now() WHERE team_id = $1",
        )
        .bind(team)
        .execute(db)
        .await?;
        sqlx::query(
            "INSERT INTO review_queue (team_id, source, proposal, status, decided_at, note)
             VALUES ($1, 'dream', $2, 'accepted', now(), 'automatic rollback')",
        )
        .bind(team)
        .bind(json!({"kind": "routing_rollback", "title": format!(
            "Routine tasks are back on Claude: the local pass rate fell to {:.0}% over {} tasks", rate * 100.0, routine.len()),
            "rate": rate, "tasks": routine.len()}))
        .execute(db)
        .await?;
    }

    // Commons: reused findings about to expire.
    let expiring = sqlx::query(
        "SELECT id, title, hits, expires_at FROM findings
          WHERE team_id = $1 AND status = 'active' AND hits > 0
            AND expires_at BETWEEN now() AND now() + interval '7 days'",
    )
    .bind(team)
    .fetch_all(db)
    .await?;
    for r in expiring {
        let id: Uuid = r.get("id");
        let p = json!({"kind": "reverify", "title": format!("Re-verify \"{}\" before it expires ({} reuses)",
                        r.get::<String, _>("title"), r.get::<i32, _>("hits")), "finding_id": id});
        n += propose(db, team, &format!("reverify:{id}"), p).await? as usize;
    }

    sqlx::query("INSERT INTO dream_runs (team_id, proposals) VALUES ($1, $2)")
        .bind(team)
        .bind(n as i32)
        .execute(db)
        .await?;
    Ok(n)
}

/// Dream for every team that hasn't in the last 20 hours (the nightly pass).
pub async fn dream_due(db: &PgPool) -> sqlx::Result<usize> {
    let teams: Vec<Uuid> = sqlx::query_scalar(
        "SELECT t.id FROM teams t
          WHERE NOT t.sealed AND NOT EXISTS (SELECT 1 FROM dream_runs d
                            WHERE d.team_id = t.id AND d.at > now() - interval '20 hours')",
    )
    .fetch_all(db)
    .await?;
    let mut n = 0;
    for t in teams {
        n += dream(db, t).await?;
    }
    Ok(n)
}

pub struct Decided {
    pub kind: String,
    pub applied: String,
}

/// Accept or reject an open proposal. Accepting applies it.
pub async fn decide(db: &PgPool, id: i64, accept: bool, by: Uuid) -> sqlx::Result<Option<Decided>> {
    let mut tx = db.begin().await?;
    let row = sqlx::query(
        "SELECT team_id, proposal FROM review_queue WHERE id = $1 AND status = 'open' FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else { return Ok(None) };
    let (team, p): (Uuid, Value) = (r.get("team_id"), r.get("proposal"));
    let kind = p["kind"].as_str().unwrap_or("").to_string();
    let mut applied = String::from("rejected");
    if accept {
        applied = match kind.as_str() {
            "playbook_line" => {
                let line = p["line"].as_str().unwrap_or("").to_string();
                let cur = sqlx::query(
                    "SELECT version, lines FROM team_playbooks WHERE team_id = $1 FOR UPDATE",
                )
                .bind(team)
                .fetch_optional(&mut *tx)
                .await?;
                let (v, mut lines): (i32, Vec<String>) = match cur {
                    Some(c) => (
                        c.get("version"),
                        serde_json::from_value(c.get::<Value, _>("lines")).unwrap_or_default(),
                    ),
                    None => (0, vec![]),
                };
                if lines.len() >= PLAYBOOK_MAX {
                    return Ok(Some(Decided {
                        kind,
                        applied: "not applied: the playbook is full (200 lines)".into(),
                    }));
                }
                if !lines.contains(&line) {
                    lines.push(line);
                }
                sqlx::query(
                    "INSERT INTO team_playbooks (team_id, version, lines, updated_at) VALUES ($1, $2, $3, now())
                     ON CONFLICT (team_id) DO UPDATE SET version = EXCLUDED.version, lines = EXCLUDED.lines, updated_at = now()",
                )
                .bind(team)
                .bind(v + 1)
                .bind(json!(lines))
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "INSERT INTO team_playbook_versions (team_id, version, lines, review_id, changed_by) VALUES ($1, $2, $3, $4, $5)",
                )
                .bind(team)
                .bind(v + 1)
                .bind(json!(lines))
                .bind(id)
                .bind(by)
                .execute(&mut *tx)
                .await?;
                format!(
                    "playbook v{} ({} lines); used from the team's next sessions",
                    v + 1,
                    lines.len()
                )
            }
            "routing_local" => {
                sqlx::query(
                    "INSERT INTO team_settings (team_id, routine_local) VALUES ($1, true)
                     ON CONFLICT (team_id) DO UPDATE SET routine_local = true, updated_at = now()",
                )
                .bind(team)
                .execute(&mut *tx)
                .await?;
                "routine tasks now start on the local model (rolled back automatically under 70%)"
                    .into()
            }
            _ => "noted".into(),
        };
    }
    sqlx::query("UPDATE review_queue SET status = $2, decided_by = $3, decided_at = now(), note = $4 WHERE id = $1")
        .bind(id)
        .bind(if accept { "accepted" } else { "rejected" })
        .bind(by)
        .bind(&applied)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(Decided { kind, applied }))
}
