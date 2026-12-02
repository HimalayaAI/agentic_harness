//! Commons v0 (findings/00 §7, findings/06 §5): save, get, search, confirm,
//! feedback and verify for team findings.
//!
//! Every read runs in a transaction that has switched to the `hal_app` role
//! with the caller's id set (`as_user`), so Postgres row-level security
//! decides what is visible; handlers add explicit filters on top, never
//! instead. Writes that change another team's rows (feedback counters, hit
//! counts) are made by hald itself, only after an RLS read proved the caller
//! may see the finding.

pub mod ident;
pub mod judge;
pub mod rules;

use crate::db::Principal;
use crate::{AppState, api_error};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use ident::{content_sha256, context_hash, hex};
use rules::{Candidate, Decision};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::collections::HashMap;
use uuid::Uuid;

/// Saves per user per day (findings/06 §5.6 rate limits).
pub const DAILY_SAVES: i64 = 50;
/// Reciprocal-rank-fusion constant (findings/06 §5.3).
const RRF_K: f64 = 60.0;
/// Bodies returned inline with search results (the rest via GET).
const BODIES_INLINE: usize = 3;
const TRUST: [&str; 4] = [
    "t0_unverified",
    "t1_agent_checked",
    "t2_test_or_rubric",
    "t3_human_verified",
];

// ------------------------------------------------------------- embeddings

/// A text-embeddings-inference (TEI) endpoint: `POST {url}/embed`.
#[derive(Clone)]
pub struct Embedder {
    pub http: reqwest::Client,
    pub url: String,
    /// Stored with every vector, e.g. "bge-m3".
    pub model: String,
    /// Vector candidates farther than this cosine distance are dropped:
    /// nearest-neighbour search always returns *something*, and an unrelated
    /// neighbour must be a MISS, not a VERIFY. Default 0.4 (similarity 0.6).
    pub max_distance: f64,
}

impl Embedder {
    pub fn from_env() -> Option<Self> {
        let url = std::env::var("HALD_EMBED_URL").ok()?;
        Some(Self {
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .ok()?,
            url: url.trim_end_matches('/').to_string(),
            model: std::env::var("HALD_EMBED_MODEL").unwrap_or_else(|_| "bge-m3".into()),
            max_distance: std::env::var("HALD_EMBED_MAX_DISTANCE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.4),
        })
    }

    pub async fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        let v: Vec<Vec<f32>> = self
            .http
            .post(format!("{}/embed", self.url))
            .json(&json!({"inputs": texts, "normalize": true}))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        if v.len() != texts.len() || v.iter().any(|x| x.is_empty() || x.len() > 4096) {
            return Err("embedding server returned the wrong shape".into());
        }
        Ok(v)
    }
}

fn vec_literal(v: &[f32]) -> String {
    let parts: Vec<String> = v.iter().map(|x| format!("{x}")).collect();
    format!("[{}]", parts.join(","))
}

// ------------------------------------------------------------- plumbing

/// A transaction in which RLS applies to this principal.
pub async fn as_user(db: &PgPool, p: &Principal) -> sqlx::Result<Transaction<'static, Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SET LOCAL ROLE hal_app")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT set_config('app.user_id', $1, true), set_config('app.guest', $2, true)")
        .bind(p.user_id.to_string())
        .bind(if p.role == "guest" { "true" } else { "false" })
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Append to the hash-chained audit log (findings/06 §5.6). Serialized by an
/// advisory lock so the chain never forks.
pub async fn append_event(
    tx: &mut Transaction<'static, Postgres>,
    actor: Uuid,
    session_id: Option<&str>,
    action: &str,
    finding: Option<Uuid>,
    details: &Value,
) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(4242001)")
        .execute(&mut **tx)
        .await?;
    let prev: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT hash FROM commons_events ORDER BY id DESC LIMIT 1")
            .fetch_optional(&mut **tx)
            .await?;
    let prev = prev.unwrap_or_else(|| vec![0u8; 32]);
    let hash = event_hash(&prev, actor, session_id, action, finding, details);
    sqlx::query(
        "INSERT INTO commons_events (actor, session_id, action, finding_id, details, prev_hash, hash)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(actor)
    .bind(session_id)
    .bind(action)
    .bind(finding)
    .bind(details)
    .bind(&prev)
    .bind(hash.to_vec())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn event_hash(
    prev: &[u8],
    actor: Uuid,
    session_id: Option<&str>,
    action: &str,
    finding: Option<Uuid>,
    details: &Value,
) -> [u8; 32] {
    let body = json!({
        "actor": actor.to_string(),
        "session_id": session_id,
        "action": action,
        "finding_id": finding.map(|f| f.to_string()),
        "details": details,
    });
    let mut h = Sha256::new();
    h.update(prev);
    h.update(ident::canonical_json(&body).as_bytes());
    h.finalize().into()
}

/// Recompute the whole chain (as the owner). Returns the first broken id.
pub async fn verify_chain(db: &PgPool) -> sqlx::Result<Option<i64>> {
    let rows = sqlx::query(
        "SELECT id, actor, session_id, action, finding_id, details, prev_hash, hash
           FROM commons_events ORDER BY id",
    )
    .fetch_all(db)
    .await?;
    let mut prev = vec![0u8; 32];
    for r in rows {
        let stored_prev: Vec<u8> = r.get("prev_hash");
        let want = event_hash(
            &prev,
            r.get("actor"),
            r.get::<Option<String>, _>("session_id").as_deref(),
            r.get::<String, _>("action").as_str(),
            r.get("finding_id"),
            &r.get::<Value, _>("details"),
        );
        let hash: Vec<u8> = r.get("hash");
        if stored_prev != prev || hash != want {
            return Ok(Some(r.get("id")));
        }
        prev = hash;
    }
    Ok(None)
}

fn bad(msg: impl Into<String>) -> Response {
    api_error(400, "invalid_request_error", msg)
}

fn db_err(e: sqlx::Error) -> Response {
    api_error(500, "api_error", format!("hald database: {e}"))
}

/// Where this caller's Commons lives: the sealed database for sealed teams
/// (with their identity mirrored there), the shared one otherwise. A sealed
/// team without a sealed database gets nothing: fail closed.
pub async fn pool_for<'a>(state: &'a AppState, p: &Principal) -> Result<&'a PgPool, Response> {
    if !p.team_sealed {
        return Ok(&state.db);
    }
    let Some(sealed) = &state.sealed else {
        return Err(api_error(
            503,
            "api_error",
            "this team is sealed and hald has no sealed database (HALD_SEALED_DATABASE_URL); its data can't go to the shared one",
        ));
    };
    mirror_identity(sealed, p).await.map_err(db_err)?;
    Ok(sealed)
}

/// Copy the caller's user, team and membership into the sealed database
/// (identity flows in; nothing flows back out).
pub async fn mirror_identity(sealed: &PgPool, p: &Principal) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO users (id, email, name, role, expires_at, claude_access)
         VALUES ($1, $2, '', $3, $4, $5) ON CONFLICT (id) DO NOTHING",
    )
    .bind(p.user_id)
    .bind(&p.email)
    .bind(&p.role)
    .bind(p.account_expires_at)
    .bind(p.claude_access)
    .execute(sealed)
    .await?;
    sqlx::query(
        "INSERT INTO teams (id, name, sealed) VALUES ($1, $2, true) ON CONFLICT (id) DO NOTHING",
    )
    .bind(p.team_id)
    .bind(&p.team)
    .execute(sealed)
    .await?;
    sqlx::query(
        "INSERT INTO memberships (user_id, team_id, role) VALUES ($1, $2, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(p.user_id)
    .bind(p.team_id)
    .execute(sealed)
    .await?;
    Ok(())
}

async fn caller(state: &AppState, h: &HeaderMap) -> Result<Principal, Response> {
    let p = crate::gateway::principal(state, h).await?;
    if !state.authz.allows(&p, crate::authz::Action::CommonsRead) {
        return Err(api_error(
            403,
            "permission_error",
            "this account can't use the Commons",
        ));
    }
    Ok(p)
}

// ------------------------------------------------------------------ save

#[derive(Deserialize)]
pub struct SourceIn {
    pub kind: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub pinned: String,
    #[serde(default)]
    pub untrusted: bool,
}

#[derive(Deserialize)]
pub struct SaveReq {
    pub title: String,
    pub question: String,
    pub body: String,
    #[serde(default)]
    pub summary: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default = "empty_obj")]
    pub context_key: Value,
    #[serde(default)]
    pub sources: Vec<SourceIn>,
    pub provenance: Value,
    #[serde(default)]
    pub fresh: Option<String>,
    #[serde(default)]
    pub tainted: bool,
    #[serde(default)]
    pub cost_tokens_original: Option<i32>,
    #[serde(default)]
    pub session_id: Option<String>,
}

fn empty_obj() -> Value {
    json!({})
}

fn validate(r: &SaveReq) -> Result<(), String> {
    for (name, v, max) in [
        ("title", &r.title, 300),
        ("question", &r.question, 2000),
        ("body", &r.body, 65536),
    ] {
        if v.trim().is_empty() {
            return Err(format!("{name} is empty"));
        }
        if v.chars().count() > max {
            return Err(format!("{name} is longer than {max} characters"));
        }
        // Postgres text can't hold NUL; refuse rather than alter the body.
        if v.contains('\0') {
            return Err(format!("{name} contains a NUL character"));
        }
    }
    if let Some(s) = &r.summary
        && (s.trim().is_empty() || s.chars().count() > 1200 || s.contains('\0'))
    {
        return Err("summary must be 1–1200 characters".into());
    }
    if ![
        "fact",
        "analysis",
        "measurement",
        "decision",
        "code",
        "procedure_draft",
    ]
    .contains(&r.kind.as_str())
    {
        return Err(
            "kind must be fact, analysis, measurement, decision, code or procedure_draft".into(),
        );
    }
    if let Some(f) = &r.fresh
        && !["volatile", "fast", "slow", "static"].contains(&f.as_str())
    {
        return Err("fresh must be volatile, fast, slow or static".into());
    }
    if let Some(l) = &r.lang
        && !["en", "ne", "mixed"].contains(&l.as_str())
    {
        return Err("lang must be en, ne or mixed".into());
    }
    if !r.context_key.is_object() || !r.provenance.is_object() {
        return Err("context_key and provenance must be JSON objects".into());
    }
    if r.tags.len() > 20 || r.tags.iter().any(|t| t.is_empty() || t.len() > 64) {
        return Err("up to 20 tags of 1–64 characters".into());
    }
    for s in &r.sources {
        if !["url", "git_blob", "dataset", "model", "package", "finding"].contains(&s.kind.as_str())
        {
            return Err(format!("source kind '{}' is not known", s.kind));
        }
        if s.reference.is_empty()
            || s.pinned.is_empty()
            || s.reference.len() > 1000
            || s.pinned.len() > 200
        {
            return Err("each source needs a ref (≤1000) and a pinned value (≤200)".into());
        }
    }
    Ok(())
}

/// A summary when none is given: the body's first 300 characters.
fn default_summary(body: &str) -> String {
    let s: String = body.chars().take(300).collect();
    if body.chars().count() > 300 {
        format!("{}…", s.trim_end())
    } else {
        s
    }
}

pub async fn save(State(state): State<AppState>, h: HeaderMap, Json(r): Json<SaveReq>) -> Response {
    let p = match caller(&state, &h).await {
        Ok(p) => p,
        Err(e) => return e,
    };
    let db = match pool_for(&state, &p).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    if !state.authz.allows(&p, crate::authz::Action::CommonsWrite) {
        return api_error(
            403,
            "permission_error",
            "this account can't save to the Commons",
        );
    }
    if let Err(e) = validate(&r) {
        return bad(e);
    }
    let summary = r
        .summary
        .clone()
        .unwrap_or_else(|| default_summary(&r.body));
    let all = format!("{}\n{}\n{}\n{}", r.title, r.question, summary, r.body);
    let scan = rules::scan(&all);
    if !scan.secrets.is_empty() {
        return bad(format!(
            "refused: this looks like it contains a secret ({}). Secrets never go in the Commons; remove it and save again.",
            scan.secrets.join(", ")
        ));
    }
    let ch = context_hash(&r.question, &r.context_key);
    let body_hash = content_sha256(&r.body);
    let now = Utc::now();
    let fresh = r.fresh.clone().unwrap_or_else(|| "slow".into());
    let (expires, review) = rules::expiry(&fresh, now);
    let quarantined = !scan.suspicious.is_empty();

    let mut tx = match as_user(db, &p).await {
        Ok(t) => t,
        Err(e) => return db_err(e),
    };
    // Idempotent: the same body in the same team is the same finding.
    let existing = sqlx::query(
        "SELECT id, status FROM findings
          WHERE team_id = $1 AND content_sha256 = $2 AND status IN ('draft','active')",
    )
    .bind(p.team_id)
    .bind(body_hash.to_vec())
    .fetch_optional(&mut *tx)
    .await;
    match existing {
        Ok(Some(row)) => {
            let id: Uuid = row.get("id");
            return Json(json!({
                "id": id,
                "created": false,
                "status": row.get::<String, _>("status"),
                "content_sha256": hex(&body_hash),
                "context_hash": hex(&ch),
            }))
            .into_response();
        }
        Ok(None) => {}
        Err(e) => return db_err(e),
    }
    let today: i64 = match sqlx::query_scalar(
        "SELECT count(*) FROM findings WHERE author_id = app_user() AND recorded_at > now() - interval '1 day'",
    )
    .fetch_one(&mut *tx)
    .await
    {
        Ok(n) => n,
        Err(e) => return db_err(e),
    };
    if today >= DAILY_SAVES {
        return api_error(
            429,
            "rate_limit_error",
            format!("at most {DAILY_SAVES} Commons saves per day"),
        );
    }
    let id = Uuid::now_v7();
    let status = if quarantined { "quarantined" } else { "draft" };
    let ins = sqlx::query(
        "INSERT INTO findings (id, team_id, author_id, title, question, body, summary, kind, tags, lang,
                               status, tainted, context_key, context_hash, content_sha256, fresh,
                               expires_at, review_at, provenance, cost_tokens_original)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20)",
    )
    .bind(id)
    .bind(p.team_id)
    .bind(p.user_id)
    .bind(&r.title)
    .bind(&r.question)
    .bind(&r.body)
    .bind(&summary)
    .bind(&r.kind)
    .bind(&r.tags)
    .bind(r.lang.clone().unwrap_or_else(|| "en".into()))
    .bind(status)
    .bind(r.tainted)
    .bind(&r.context_key)
    .bind(ch.to_vec())
    .bind(body_hash.to_vec())
    .bind(&fresh)
    .bind(expires)
    .bind(review)
    .bind(&r.provenance)
    .bind(r.cost_tokens_original)
    .execute(&mut *tx)
    .await;
    if let Err(e) = ins {
        if let sqlx::Error::Database(d) = &e
            && d.is_unique_violation()
        {
            return api_error(
                409,
                "invalid_request_error",
                "an identical finding is already in your team (a draft by someone else); ask them to confirm it",
            );
        }
        return db_err(e);
    }
    let steps = async {
        sqlx::query(
            "INSERT INTO finding_versions (finding_id, version, body, summary, content_sha256, op, actor, session_id)
             VALUES ($1, 1, $2, $3, $4, 'created', $5, $6)",
        )
        .bind(id)
        .bind(&r.body)
        .bind(&summary)
        .bind(body_hash.to_vec())
        .bind(p.user_id)
        .bind(&r.session_id)
        .execute(&mut *tx)
        .await?;
        for s in &r.sources {
            sqlx::query(
                "INSERT INTO finding_sources (finding_id, kind, ref, pinned, untrusted) VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (finding_id, kind, ref) DO UPDATE SET pinned = EXCLUDED.pinned",
            )
            .bind(id)
            .bind(&s.kind)
            .bind(&s.reference)
            .bind(&s.pinned)
            .bind(s.untrusted)
            .execute(&mut *tx)
            .await?;
        }
        if quarantined {
            sqlx::query(
                "INSERT INTO review_queue (team_id, source, finding_id, proposal) VALUES ($1, 'scan', $2, $3)",
            )
            .bind(p.team_id)
            .bind(id)
            .bind(json!({"reason": scan.suspicious}))
            .execute(&mut *tx)
            .await?;
        }
        append_event(
            &mut tx,
            p.user_id,
            r.session_id.as_deref(),
            if quarantined { "quarantine" } else { "save" },
            Some(id),
            &json!({"content_sha256": hex(&body_hash), "context_hash": hex(&ch), "kind": r.kind}),
        )
        .await?;
        Ok::<(), sqlx::Error>(())
    };
    if let Err(e) = steps.await {
        return db_err(e);
    }
    // Embeddings are best effort: a finding without them is still found by
    // its exact context, full-text and trigram matches.
    let mut embedded = false;
    // Sealed findings are never sent to the (shared, external) embedder.
    if let Some(em) = state.embedder.as_ref().filter(|_| !p.team_sealed)
        && let Ok(v) = em
            .embed(&[&format!("{}\n{}", r.title, r.question), &summary])
            .await
    {
        // A savepoint, so a rejected vector can't abort the save itself.
        let _ = sqlx::query("SAVEPOINT emb").execute(&mut *tx).await;
        let mut ok = true;
        for (field, e) in [("question", &v[0]), ("summary", &v[1])] {
            ok &= sqlx::query(
                "INSERT INTO finding_embeddings (finding_id, field, model, dim, emb)
                 VALUES ($1, $2, $3, $4, $5::vector)",
            )
            .bind(id)
            .bind(field)
            .bind(&em.model)
            .bind(e.len() as i32)
            .bind(vec_literal(e))
            .execute(&mut *tx)
            .await
            .is_ok();
        }
        let undo = if ok {
            "RELEASE SAVEPOINT emb"
        } else {
            "ROLLBACK TO SAVEPOINT emb"
        };
        let _ = sqlx::query(undo).execute(&mut *tx).await;
        embedded = ok;
    }
    if let Err(e) = tx.commit().await {
        return db_err(e);
    }
    // Similar findings in scope, so the user can merge or supersede (§5.5).
    let similar = match search_inner(
        &state,
        db,
        !p.team_sealed,
        &p,
        &r.question,
        None,
        &HashMap::new(),
        false,
        5,
        None,
    )
    .await
    {
        Ok(s) => s
            .candidates
            .into_iter()
            .filter(|c| c["id"] != json!(id))
            .map(|c| json!({"id": c["id"], "title": c["title"], "decision": c["decision"]}))
            .collect::<Vec<_>>(),
        Err(_) => vec![],
    };
    Json(json!({
        "id": id,
        "created": true,
        "status": status,
        "content_sha256": hex(&body_hash),
        "context_hash": hex(&ch),
        "embedded": embedded,
        "quarantined_because": scan.suspicious,
        "similar": similar,
    }))
    .into_response()
}

// ------------------------------------------------------------------- get

fn finding_json(r: &sqlx::postgres::PgRow, with_body: bool) -> Value {
    let trust: i16 = r.get("trust");
    let mut v = json!({
        "id": r.get::<Uuid, _>("id"),
        "team": r.get::<String, _>("team"),
        "title": r.get::<String, _>("title"),
        "question": r.get::<String, _>("question"),
        "summary": r.get::<String, _>("summary"),
        "kind": r.get::<String, _>("kind"),
        "tags": r.get::<Vec<String>, _>("tags"),
        "lang": r.get::<String, _>("lang"),
        "visibility": r.get::<String, _>("visibility"),
        "status": r.get::<String, _>("status"),
        "trust": trust,
        "trust_label": TRUST[trust.clamp(0, 3) as usize],
        "tainted": r.get::<bool, _>("tainted"),
        "fresh": r.get::<String, _>("fresh"),
        "context_key": r.get::<Value, _>("context_key"),
        "context_hash": hex(&r.get::<Vec<u8>, _>("context_hash")),
        "content_sha256": hex(&r.get::<Vec<u8>, _>("content_sha256")),
        "recorded_at": r.get::<DateTime<Utc>, _>("recorded_at"),
        "expires_at": r.get::<Option<DateTime<Utc>>, _>("expires_at"),
        "last_verified_at": r.get::<Option<DateTime<Utc>>, _>("last_verified_at"),
        "verify_method": r.get::<Option<String>, _>("verify_method"),
        "provenance": r.get::<Value, _>("provenance"),
        "hits": r.get::<i32, _>("hits"),
    });
    if with_body {
        v["body"] = json!(r.get::<String, _>("body"));
    }
    v
}

const FINDING_COLS: &str = "f.id, t.name AS team, f.team_id, f.title, f.question, f.body, f.summary, f.kind,
    f.tags, f.lang, f.visibility, f.status, f.trust, f.tainted, f.fresh, f.context_key, f.context_hash,
    f.content_sha256, f.recorded_at, f.expires_at, f.last_verified_at, f.verify_method, f.provenance,
    f.hits, f.neg_feedback, f.invalidated_at";

pub async fn get(State(state): State<AppState>, h: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let p = match caller(&state, &h).await {
        Ok(p) => p,
        Err(e) => return e,
    };
    let db = match pool_for(&state, &p).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let mut tx = match as_user(db, &p).await {
        Ok(t) => t,
        Err(e) => return db_err(e),
    };
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {FINDING_COLS} FROM findings f JOIN teams t ON t.id = f.team_id WHERE f.id = $1"
    )))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await;
    let row = match row {
        Ok(Some(r)) => r,
        // Not found and not visible look the same: no existence oracle.
        Ok(None) => return api_error(404, "not_found_error", "no such finding"),
        Err(e) => return db_err(e),
    };
    let sources = sqlx::query("SELECT kind, ref, pinned, untrusted FROM finding_sources WHERE finding_id = $1 ORDER BY kind, ref")
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .unwrap_or_default();
    let versions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM finding_versions WHERE finding_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap_or(0);
    let mut v = finding_json(&row, true);
    v["sources"] = json!(sources
        .iter()
        .map(|s| json!({"kind": s.get::<String, _>("kind"), "ref": s.get::<String, _>("ref"),
                        "pinned": s.get::<String, _>("pinned"), "untrusted": s.get::<bool, _>("untrusted")}))
        .collect::<Vec<_>>());
    v["versions"] = json!(versions);
    let _ = tx.commit().await;
    Json(v).into_response()
}

// ---------------------------------------------------------------- search

#[derive(Deserialize)]
pub struct SearchReq {
    pub query: String,
    #[serde(default)]
    pub context_key: Option<Value>,
    /// Current values of dependencies (ref → pinned), e.g. git blob SHAs
    /// at HEAD, for the "dependencies still valid" rule.
    #[serde(default)]
    pub deps: HashMap<String, String>,
    #[serde(default)]
    pub fresh: bool,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub session_id: Option<String>,
}

pub struct SearchOut {
    pub decision: Decision,
    pub candidates: Vec<Value>,
}

/// The retrieval pipeline (findings/06 §5.3): exact context tier, then
/// full-text (English + Nepali + simple), trigram and vector lists fused
/// with RRF (k = 60), then the REUSE/VERIFY/MISS rules per candidate.
#[allow(clippy::too_many_arguments)]
pub async fn search_inner(
    state: &AppState,
    db: &PgPool,
    // false for sealed searches: no embedder, reranker or judge (they're
    // outside the sealed boundary).
    external: bool,
    p: &Principal,
    query: &str,
    context_key: Option<&Value>,
    deps: &HashMap<String, String>,
    fresh: bool,
    limit: usize,
    session_id: Option<&str>,
) -> sqlx::Result<SearchOut> {
    let q = query.trim();
    let mut tx = as_user(db, p).await?;
    let embedder = state.embedder.as_ref().filter(|_| external);
    let reranker = state.reranker.as_ref().filter(|_| external);
    let judge_ = state.judge.as_ref().filter(|_| external);
    let live = "f.status IN ('active','stale') AND f.invalidated_at IS NULL";
    // 1. Exact tier.
    let mut exact: Vec<Uuid> = vec![];
    if let Some(ck) = context_key {
        let h = context_hash(q, ck);
        exact = sqlx::query_scalar(
            "SELECT f.id FROM findings f WHERE f.context_hash = $1 AND f.status = 'active' AND f.invalidated_at IS NULL",
        )
        .bind(h.to_vec())
        .fetch_all(&mut *tx)
        .await?;
    }
    // 2. Full text, trigram, vector.
    let fts: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT f.id FROM findings f,
                (SELECT websearch_to_tsquery('english', $1) || websearch_to_tsquery('nepali', $1)
                        || websearch_to_tsquery('simple', $1) AS q) s
          WHERE {live} AND f.tsv @@ s.q
          ORDER BY ts_rank_cd(f.tsv, s.q) DESC, f.id LIMIT 50"
    )))
    .bind(q)
    .fetch_all(&mut *tx)
    .await?;
    let trgm: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT f.id FROM findings f WHERE {live} AND similarity(f.question, $1) > 0.15
          ORDER BY similarity(f.question, $1) DESC, f.id LIMIT 20"
    )))
    .bind(q)
    .fetch_all(&mut *tx)
    .await?;
    let mut vecs: Vec<Uuid> = vec![];
    if let Some(em) = embedder
        && let Ok(v) = em.embed(&[q]).await
    {
        vecs = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT f.id FROM finding_embeddings e JOIN findings f ON f.id = e.finding_id
              WHERE {live} AND e.model = $1 AND e.field = 'question' AND e.dim = $3
                AND (e.emb <=> $2::vector) < $4
              ORDER BY e.emb <=> $2::vector, f.id LIMIT 50"
        )))
        .bind(&em.model)
        .bind(vec_literal(&v[0]))
        .bind(v[0].len() as i32)
        .bind(em.max_distance)
        .fetch_all(&mut *tx)
        .await?;
    }
    // 3. Fuse. Exact matches always lead.
    let mut score: HashMap<Uuid, f64> = HashMap::new();
    for list in [&fts, &trgm, &vecs] {
        for (rank, id) in list.iter().enumerate() {
            *score.entry(*id).or_default() += 1.0 / (RRF_K + rank as f64 + 1.0);
        }
    }
    for id in &exact {
        *score.entry(*id).or_default() += 1.0;
    }
    let mut ranked: Vec<(Uuid, f64)> = score.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    // The reranker sees the top 20; exact matches stay first either way.
    ranked.truncate(if reranker.is_some() {
        20
    } else {
        limit.clamp(1, 20)
    });
    let ids: Vec<Uuid> = ranked.iter().map(|r| r.0).collect();
    // 4. Load, then decide per candidate.
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {FINDING_COLS},
                (f.team_id = ANY (app_teams())) AS in_team,
                EXISTS (SELECT 1 FROM finding_grants g WHERE g.finding_id = f.id
                         AND g.grantee_team = ANY (app_teams()) AND g.expires_at > now()) AS granted,
                EXISTS (SELECT 1 FROM review_queue q WHERE q.finding_id = f.id AND q.status = 'open') AS open_review
           FROM findings f JOIN teams t ON t.id = f.team_id
          WHERE f.id = ANY ($1) AND {live}"
    )))
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    let sources: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        "SELECT finding_id, kind, ref, pinned FROM finding_sources WHERE finding_id = ANY ($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    let by_id: HashMap<Uuid, &sqlx::postgres::PgRow> =
        rows.iter().map(|r| (r.get::<Uuid, _>("id"), r)).collect();
    // 5. Rerank (findings/06 §5.3 step 5).
    let mut reranked = false;
    if let Some(rr) = reranker {
        let present: Vec<(Uuid, f64)> = ranked
            .iter()
            .filter(|r| by_id.contains_key(&r.0))
            .cloned()
            .collect();
        let texts: Vec<String> = present
            .iter()
            .map(|(id, _)| {
                let r = by_id[id];
                format!(
                    "{}\n{}\n{}",
                    r.get::<String, _>("title"),
                    r.get::<String, _>("question"),
                    r.get::<String, _>("summary")
                )
            })
            .collect();
        if let Some(sc) = rr.scores(q, &texts).await {
            // (id, exact first, rerank score)
            let mut order: Vec<(Uuid, f64, f64)> = present
                .iter()
                .zip(sc)
                .map(|((id, _), s)| (*id, if exact.contains(id) { 1.0 } else { 0.0 }, s))
                .collect();
            order.sort_by(|a, b| {
                b.1.total_cmp(&a.1)
                    .then(b.2.total_cmp(&a.2))
                    .then(a.0.cmp(&b.0))
            });
            ranked = order.into_iter().map(|(id, _, s)| (id, s)).collect();
            reranked = true;
        }
    }
    ranked.truncate(limit.clamp(1, 20));
    let now = Utc::now();
    let mut out = vec![];
    let mut best = Decision::Miss;
    let mut reuse_ids = vec![];
    for (i, (id, sc)) in ranked.iter().enumerate() {
        let Some(r) = by_id.get(id) else { continue };
        let path = if r.get::<bool, _>("in_team") {
            rules::Path::Team
        } else if r.get::<bool, _>("granted") {
            rules::Path::Grant
        } else {
            rules::Path::Org
        };
        let mut c = Candidate {
            exact: exact.contains(id),
            judged: false,
            status: r.get("status"),
            invalidated: r
                .get::<Option<DateTime<Utc>>, _>("invalidated_at")
                .is_some(),
            expires_at: r.get("expires_at"),
            fresh: r.get("fresh"),
            trust: r.get("trust"),
            tainted: r.get("tainted"),
            neg_feedback: r.get("neg_feedback"),
            open_review: r.get("open_review"),
            kind: r.get("kind"),
            path,
            sources: sources
                .iter()
                .filter(|s| s.0 == *id)
                .map(|s| (s.1.clone(), s.2.clone(), s.3.clone()))
                .collect(),
        };
        let (mut d, mut why) = rules::decide(&c, now, deps, fresh);
        // 6. The judge, on the top three near matches that only rule 1
        // blocks, and only when the request's context covers the finding's.
        if d == Decision::Verify
            && i < 3
            && why.is_some_and(|w| w.starts_with("near match"))
            && let (Some(j), Some(ctx)) = (judge_, context_key)
            && judge::context_covers(&r.get::<Value, _>("context_key"), ctx)
        {
            let f = json!({"question": r.get::<String, _>("question"),
                           "summary": r.get::<String, _>("summary"),
                           "context_key": r.get::<Value, _>("context_key")});
            if let Some(v) = j.judge(q, ctx, &f).await
                && v.passes()
            {
                c.judged = true;
                (d, why) = rules::decide(&c, now, deps, fresh);
            }
        }
        if d == Decision::Reuse {
            reuse_ids.push(*id);
        }
        if (d == Decision::Reuse) || (d == Decision::Verify && best == Decision::Miss) {
            best = d;
        }
        let mut v = finding_json(r, i < BODIES_INLINE);
        v["match"] = json!(if c.exact {
            "exact"
        } else if c.judged {
            "judged"
        } else {
            "hybrid"
        });
        if reranked {
            v["reranked"] = json!(true);
        }
        v["score"] = json!((sc * 10_000.0).round() / 10_000.0);
        v["decision"] = json!(d);
        v["reason"] = json!(why);
        v["sources"] = json!(
            c.sources
                .iter()
                .map(|s| json!({"kind": s.0, "ref": s.1, "pinned": s.2}))
                .collect::<Vec<_>>()
        );
        out.push(v);
    }
    // 5. Audit: the query's hash, never its text.
    let action = match best {
        Decision::Reuse => "hit_reuse",
        Decision::Verify => "hit_verify",
        Decision::Miss => "miss",
    };
    append_event(
        &mut tx,
        p.user_id,
        session_id,
        action,
        out.first()
            .and_then(|c| c["id"].as_str())
            .and_then(|s| s.parse().ok()),
        &json!({"query_sha256": hex(&ident::content_sha256(q)), "results": out.len(),
                "exact": exact.len(), "fts": fts.len(), "trgm": trgm.len(), "vec": vecs.len()}),
    )
    .await?;
    tx.commit().await?;
    // Hit counts on reuse, written by hald after the RLS read above.
    if !reuse_ids.is_empty() {
        let _ = sqlx::query("UPDATE findings SET hits = hits + 1 WHERE id = ANY ($1)")
            .bind(&reuse_ids)
            .execute(db)
            .await;
    }
    Ok(SearchOut {
        decision: best,
        candidates: out,
    })
}

pub async fn search(
    State(state): State<AppState>,
    h: HeaderMap,
    Json(r): Json<SearchReq>,
) -> Response {
    let p = match caller(&state, &h).await {
        Ok(p) => p,
        Err(e) => return e,
    };
    if r.query.trim().is_empty() || r.query.len() > 4000 {
        return bad("query must be 1–4000 characters");
    }
    if r.context_key.as_ref().is_some_and(|c| !c.is_object()) {
        return bad("context_key must be a JSON object");
    }
    let db = match pool_for(&state, &p).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let mut out = match search_inner(
        &state,
        db,
        !p.team_sealed,
        &p,
        &r.query,
        r.context_key.as_ref(),
        &r.deps,
        r.fresh,
        r.limit.unwrap_or(5),
        r.session_id.as_deref(),
    )
    .await
    {
        Ok(s) => s,
        Err(e) => return db_err(e),
    };
    // A sealed session may *read* the shared Commons (findings/06 §5.6
    // default), but only as VERIFY: nothing shared is reused inside, and the
    // shared side is told nothing (no event, no hit count, no external call).
    if p.team_sealed
        && let Ok(shared) = search_shared_readonly(&state, &p, &r.query, r.limit.unwrap_or(5)).await
    {
        for mut c in shared {
            c["decision"] = json!("verify");
            c["reason"] = json!("from the shared Commons: sealed sessions verify, never reuse");
            c["origin"] = json!("shared");
            if out.decision == Decision::Miss {
                out.decision = Decision::Verify;
            }
            out.candidates.push(c);
        }
    }
    Json(json!({"decision": out.decision, "candidates": out.candidates})).into_response()
}

/// Full-text and trigram matches from the shared Commons for a sealed
/// caller, read under RLS as that user, without audit events or counters
/// (so nothing about the sealed query lands in the shared database).
async fn search_shared_readonly(
    state: &AppState,
    p: &Principal,
    query: &str,
    limit: usize,
) -> sqlx::Result<Vec<Value>> {
    let mut tx = as_user(&state.db, p).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {FINDING_COLS} FROM findings f JOIN teams t ON t.id = f.team_id,
                (SELECT websearch_to_tsquery('english', $1) || websearch_to_tsquery('nepali', $1)
                        || websearch_to_tsquery('simple', $1) AS q) s
          WHERE f.status IN ('active','stale') AND f.invalidated_at IS NULL
            AND (f.tsv @@ s.q OR similarity(f.question, $1) > 0.15)
          ORDER BY ts_rank_cd(f.tsv, s.q) DESC, similarity(f.question, $1) DESC, f.id LIMIT $2"
    )))
    .bind(query.trim())
    .bind(limit.clamp(1, 20) as i64)
    .fetch_all(&mut *tx)
    .await?;
    tx.rollback().await?;
    Ok(rows.iter().map(|r| finding_json(r, false)).collect())
}

// ------------------------------------------------- confirm, feedback, verify

#[derive(Deserialize)]
pub struct ConfirmReq {
    #[serde(default = "team_vis")]
    pub visibility: String,
    #[serde(default)]
    pub session_id: Option<String>,
}

fn team_vis() -> String {
    "team".into()
}

/// The author confirms a draft after seeing its full body (§5.6 write gate).
pub async fn confirm(
    State(state): State<AppState>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(r): Json<ConfirmReq>,
) -> Response {
    let p = match caller(&state, &h).await {
        Ok(p) => p,
        Err(e) => return e,
    };
    let db = match pool_for(&state, &p).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    if !["team", "private"].contains(&r.visibility.as_str()) {
        return bad("visibility must be team or private (sharing wider needs a curator)");
    }
    let mut tx = match as_user(db, &p).await {
        Ok(t) => t,
        Err(e) => return db_err(e),
    };
    let n = sqlx::query(
        "UPDATE findings SET status = 'active', visibility = $2
          WHERE id = $1 AND author_id = app_user() AND status = 'draft'",
    )
    .bind(id)
    .bind(&r.visibility)
    .execute(&mut *tx)
    .await;
    match n {
        Ok(n) if n.rows_affected() == 1 => {}
        Ok(_) => return api_error(404, "not_found_error", "no draft of yours with that id"),
        Err(e) => return db_err(e),
    }
    if let Err(e) = append_event(
        &mut tx,
        p.user_id,
        r.session_id.as_deref(),
        "update",
        Some(id),
        &json!({"status": "active", "visibility": r.visibility}),
    )
    .await
    {
        return db_err(e);
    }
    match tx.commit().await {
        Ok(()) => {
            Json(json!({"id": id, "status": "active", "visibility": r.visibility})).into_response()
        }
        Err(e) => db_err(e),
    }
}

#[derive(Deserialize)]
pub struct FeedbackReq {
    pub verdict: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub session_id: Option<String>,
}

/// Feedback (§5.5): one wrong or unsafe verdict quarantines a finding for
/// curator review; two stale verdicts mark it stale.
pub async fn feedback(
    State(state): State<AppState>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(r): Json<FeedbackReq>,
) -> Response {
    let p = match caller(&state, &h).await {
        Ok(p) => p,
        Err(e) => return e,
    };
    let db = match pool_for(&state, &p).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    if !["correct", "wrong", "stale", "unsafe"].contains(&r.verdict.as_str()) || r.note.len() > 2000
    {
        return bad("verdict must be correct, wrong, stale or unsafe");
    }
    let mut tx = match as_user(db, &p).await {
        Ok(t) => t,
        Err(e) => return db_err(e),
    };
    let team: Option<Uuid> = match sqlx::query_scalar("SELECT team_id FROM findings WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
    {
        Ok(t) => t,
        Err(e) => return db_err(e),
    };
    let Some(team) = team else {
        return api_error(404, "not_found_error", "no such finding");
    };
    let steps = async {
        sqlx::query("INSERT INTO finding_feedback (finding_id, user_id, session_id, verdict, note) VALUES ($1, $2, $3, $4, $5)")
            .bind(id)
            .bind(p.user_id)
            .bind(&r.session_id)
            .bind(&r.verdict)
            .bind(&r.note)
            .execute(&mut *tx)
            .await?;
        append_event(
            &mut tx,
            p.user_id,
            r.session_id.as_deref(),
            "feedback",
            Some(id),
            &json!({"verdict": r.verdict}),
        )
        .await?;
        Ok::<(), sqlx::Error>(())
    };
    if let Err(e) = steps.await {
        return db_err(e);
    }
    if let Err(e) = tx.commit().await {
        return db_err(e);
    }
    // The caller may see the finding (proved above); the owner team's state
    // changes are made by hald.
    let effect = async {
        let mut t = db.begin().await?;
        let status = match r.verdict.as_str() {
            "wrong" | "unsafe" => {
                sqlx::query("UPDATE findings SET status = 'quarantined', neg_feedback = neg_feedback + 1 WHERE id = $1 AND status IN ('active','stale')")
                    .bind(id).execute(&mut *t).await?;
                sqlx::query("INSERT INTO review_queue (team_id, source, finding_id, proposal) VALUES ($1, 'flag', $2, $3)")
                    .bind(team).bind(id).bind(json!({"verdict": r.verdict, "note": r.note})).execute(&mut *t).await?;
                "quarantined"
            }
            "stale" => {
                sqlx::query("UPDATE findings SET neg_feedback = neg_feedback + 1 WHERE id = $1")
                    .bind(id)
                    .execute(&mut *t)
                    .await?;
                let n: i64 = sqlx::query_scalar("SELECT count(*) FROM finding_feedback WHERE finding_id = $1 AND verdict = 'stale'")
                    .bind(id).fetch_one(&mut *t).await?;
                if n >= 2 {
                    sqlx::query(
                        "UPDATE findings SET status = 'stale' WHERE id = $1 AND status = 'active'",
                    )
                    .bind(id)
                    .execute(&mut *t)
                    .await?;
                    "stale"
                } else {
                    "unchanged"
                }
            }
            _ => "unchanged",
        };
        t.commit().await?;
        Ok::<&str, sqlx::Error>(status)
    };
    match effect.await {
        Ok(s) => Json(json!({"id": id, "verdict": r.verdict, "status": s})).into_response(),
        Err(e) => db_err(e),
    }
}

/// Human verification to t3 (§5.4 rule 3): a lead of the finding's team or
/// an admin, never the author.
pub async fn verify(State(state): State<AppState>, h: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let p = match caller(&state, &h).await {
        Ok(p) => p,
        Err(e) => return e,
    };
    let db = match pool_for(&state, &p).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let mut tx = match as_user(db, &p).await {
        Ok(t) => t,
        Err(e) => return db_err(e),
    };
    let row = match sqlx::query("SELECT team_id, author_id, status FROM findings WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return api_error(404, "not_found_error", "no such finding"),
        Err(e) => return db_err(e),
    };
    let (team, author, status): (Uuid, Uuid, String) =
        (row.get("team_id"), row.get("author_id"), row.get("status"));
    let lead: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM memberships WHERE user_id = $1 AND team_id = $2 AND role = 'lead')",
    )
    .bind(p.user_id)
    .bind(team)
    .fetch_one(&mut *tx)
    .await
    .unwrap_or(false);
    if !(lead || p.is_admin()) {
        return api_error(
            403,
            "permission_error",
            "only a lead of this finding's team or an admin can verify it",
        );
    }
    if author == p.user_id {
        return api_error(
            403,
            "permission_error",
            "authors can't verify their own findings",
        );
    }
    if !matches!(status.as_str(), "active" | "stale") {
        return bad(format!("a {status} finding can't be verified"));
    }
    let _ = tx.commit().await;
    // Authorized by the RLS read and the checks above; hald writes it.
    let write = async {
        let mut t = db.begin().await?;
        sqlx::query(
            "UPDATE findings SET trust = 3, last_verified_at = now(), verified_by = $2, verify_method = 'human',
                    status = 'active', neg_feedback = 0 WHERE id = $1",
        )
        .bind(id)
        .bind(p.user_id)
        .execute(&mut *t)
        .await?;
        append_event(
            &mut t,
            p.user_id,
            None,
            "verify",
            Some(id),
            &json!({"method": "human"}),
        )
        .await?;
        t.commit().await
    };
    match write.await {
        Ok(()) => Json(json!({"id": id, "trust": 3, "trust_label": TRUST[3]})).into_response(),
        Err(e) => db_err(e),
    }
}
