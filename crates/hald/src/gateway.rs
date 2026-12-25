//! Anthropic passthrough with budgets (findings/00 §1.6, §12 week 3).
//!
//! Per request: authenticate the virtual token → price the model → reserve
//! against the monthly caps → forward with the org key (any credential the
//! client sent is dropped) → stream the response back while reading usage
//! from the SSE events → settle the ledger row with the real cost.

use crate::db::{self, Principal, ReserveError, Settlement};
use crate::{AppState, api_error};
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::Response;
use futures::{Stream, StreamExt};
use hal_proto::Usage;
use hal_providers::pricing;
use hal_providers::sse::SseParser;
use serde_json::Value;
use sqlx::PgPool;
use std::pin::Pin;
use std::task::{Context, Poll};

const DEFAULT_VERSION: &str = "2023-06-01";
/// Request headers passed upstream as-is; everything else (notably
/// `x-api-key` and `authorization`) is dropped.
const FORWARD_HEADERS: [&str; 3] = ["anthropic-version", "anthropic-beta", "content-type"];
/// Response headers passed back to the client.
const RETURN_HEADERS: [&str; 5] = [
    "content-type",
    "request-id",
    "retry-after",
    "x-should-retry",
    "anthropic-organization-id",
];

pub async fn principal(state: &AppState, headers: &HeaderMap) -> Result<Principal, Response> {
    let secret = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .or_else(|| {
            headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
        })
        .unwrap_or("")
        .trim();
    match db::authenticate(&state.db, secret).await {
        Ok(Some(p)) => Ok(p),
        Ok(None) => Err(api_error(
            401,
            "authentication_error",
            "invalid, expired or revoked HAL token (hal_vt_…); run `hal login` or ask an admin for a new one",
        )),
        Err(e) => Err(api_error(500, "api_error", format!("hald database: {e}"))),
    }
}

/// Guests don't use the org's Claude unless an admin allowed it (§9):
/// they run local models, or their own key, which never reaches the org.
fn no_claude(state: &AppState, p: &Principal) -> Option<Response> {
    (!state.authz.allows(p, crate::authz::Action::UseClaude)).then(|| {
        api_error(
            403,
            "permission_error",
            "this account can't use the org's Claude (guest accounts run local models, or their own Anthropic key, which stays on your machine). Ask your host to allow it: hal admin user claude <email> on",
        )
    })
}

/// Worst-case cost in micro-dollars: every input token at the full input
/// price (no cache discount) plus `max_tokens` of output. Input tokens are
/// estimated as body bytes / 3, which over-counts for JSON-heavy prompts.
pub fn estimate_micros(model: &str, body_len: usize, max_tokens: u64) -> Option<i64> {
    let p = pricing::price_for(model)?;
    // $/Mtok × tokens = micro-dollars.
    let micros = (body_len as f64 / 3.0) * p.input + max_tokens as f64 * p.output;
    Some(micros.ceil() as i64)
}

pub fn cost_micros(model: &str, u: &Usage) -> i64 {
    (pricing::cost_usd(model, u) * 1_000_000.0).ceil() as i64
}

pub async fn messages(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let p = match principal(&state, &headers).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    // One span per request; metadata only (§9). Settlement records into it.
    let span = tracing::info_span!(
        "gateway.request",
        hal.user = %p.user_id,
        hal.team = %p.team_id,
        hal.role = %p.role,
        gen_ai.request.model = tracing::field::Empty,
        hal.reserved_micros = tracing::field::Empty,
        hal.cost_micros = tracing::field::Empty,
        gen_ai.usage.input_tokens = tracing::field::Empty,
        gen_ai.usage.output_tokens = tracing::field::Empty,
        http.upstream_status = tracing::field::Empty,
        hal.outcome = tracing::field::Empty,
    );
    if let Some(r) = no_claude(&state, &p) {
        return r;
    }
    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        return api_error(400, "invalid_request_error", "request body is not JSON");
    };
    let model = req["model"].as_str().unwrap_or("").to_string();
    let max_tokens = req["max_tokens"].as_u64().unwrap_or(4096);
    let Some(estimate) = estimate_micros(&model, body.len(), max_tokens) else {
        // Unpriced models can't be budgeted, so they don't go through.
        return api_error(
            400,
            "invalid_request_error",
            format!("model '{model}' is not available through the HAL gateway"),
        );
    };
    let Some(key) = state.cfg.upstream_key.clone() else {
        return api_error(503, "api_error", "hald has no upstream API key configured");
    };
    let res = match db::reserve(&state.db, &p, &model, estimate).await {
        Ok(r) => r,
        Err(ReserveError::Budget(b)) => {
            // "spend_limit" makes HAL's client classify this as a budget stop
            // (no retries) and pause gracefully.
            return api_error(
                400,
                "invalid_request_error",
                format!(
                    "HAL spend_limit reached for {}: ${:.2} of ${:.2} used this month. Ask an admin to raise it (hal admin budget set), or wait for next month.",
                    b.scope,
                    b.spent_micros as f64 / 1e6,
                    b.cap_micros as f64 / 1e6
                ),
            );
        }
        Err(ReserveError::Db(e)) => {
            return api_error(500, "api_error", format!("hald database: {e}"));
        }
    };
    span.record("gen_ai.request.model", model.as_str());
    span.record("hal.reserved_micros", res.reserved_micros);
    tracing::debug!(parent: &span, model, reserved = res.reserved_micros, "reserved");

    let mut up = state
        .http
        .post(format!(
            "{}/v1/messages",
            state.cfg.upstream.trim_end_matches('/')
        ))
        .header("x-api-key", key)
        .body(body.clone());
    let mut has_version = false;
    for name in FORWARD_HEADERS {
        if let Some(v) = headers.get(name) {
            has_version |= name == "anthropic-version";
            up = up.header(name, v.clone());
        }
    }
    if !has_version {
        up = up.header("anthropic-version", DEFAULT_VERSION);
    }
    let settle = SettleCtx {
        db: state.db.clone(),
        ledger_id: res.ledger_id,
        model: model.clone(),
        span: span.clone(),
    };
    let resp = match up.send().await {
        Ok(r) => r,
        Err(e) => {
            settle.done(Usage::default(), false, None, None).await;
            return api_error(502, "api_error", format!("upstream unreachable: {e}"));
        }
    };
    let status = resp.status().as_u16();
    let request_id = resp
        .headers()
        .get("request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut out = Response::builder().status(status);
    for name in RETURN_HEADERS {
        if let Some(v) = resp.headers().get(name) {
            out = out.header(name, v.clone());
        }
    }
    let is_sse = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.starts_with("text/event-stream"));

    if status != 200 || !is_sse {
        // Errors and non-streaming replies: read fully, settle, pass through.
        let bytes = resp.bytes().await.unwrap_or_default();
        let usage = (status == 200)
            .then(|| serde_json::from_slice::<Value>(&bytes).ok())
            .flatten()
            .and_then(|v| serde_json::from_value::<Usage>(v["usage"].clone()).ok())
            .unwrap_or_default();
        settle
            .done(usage, status == 200, Some(status), request_id)
            .await;
        return out.body(Body::from(bytes)).unwrap();
    }
    let tap = UsageTap {
        inner: Box::pin(resp.bytes_stream()),
        parser: SseParser::new(),
        usage: Usage::default(),
        settle: Some((settle, request_id)),
        finished: false,
    };
    out.header("cache-control", HeaderValue::from_static("no-cache"))
        .body(Body::from_stream(tap))
        .unwrap()
}

/// The caller's own budget: for the TUI's home screen and `/budget`.
pub async fn me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    use axum::response::IntoResponse;
    let p = match principal(&state, &headers).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let b = match db::my_budget(&state.db, &p).await {
        Ok(b) => b,
        Err(e) => return api_error(500, "api_error", format!("hald database: {e}")),
    };
    // The team's accepted playbook and routing switch (findings/00 §8).
    let (version, lines) = crate::improve::playbook(&state.db, p.team_id)
        .await
        .unwrap_or((0, vec![]));
    let routine_local = crate::improve::routine_local(&state.db, p.team_id)
        .await
        .unwrap_or(false);
    let mut v = serde_json::to_value(b).unwrap_or_default();
    v["playbook"] = serde_json::json!(lines);
    v["playbook_version"] = serde_json::json!(version);
    v["routine_local"] = serde_json::json!(routine_local);
    // The caller's role and what it grants, so `hal` hides what it can't use.
    v["role"] = serde_json::json!(p.role);
    v["grants"] = serde_json::json!(p.grants);
    axum::Json(v).into_response()
}

/// Token counting is free: authenticate and forward, no ledger row.
pub async fn count_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match principal(&state, &headers).await {
        Err(r) => return r,
        Ok(p) => {
            if let Some(r) = no_claude(&state, &p) {
                return r;
            }
        }
    }
    let Some(key) = state.cfg.upstream_key.clone() else {
        return api_error(503, "api_error", "hald has no upstream API key configured");
    };
    let mut up = state
        .http
        .post(format!(
            "{}/v1/messages/count_tokens",
            state.cfg.upstream.trim_end_matches('/')
        ))
        .header("x-api-key", key)
        .body(body);
    for name in FORWARD_HEADERS {
        if let Some(v) = headers.get(name) {
            up = up.header(name, v.clone());
        }
    }
    match up.send().await {
        Ok(r) => {
            let status = r.status().as_u16();
            let bytes = r.bytes().await.unwrap_or_default();
            Response::builder()
                .status(status)
                .header("content-type", "application/json")
                .body(Body::from(bytes))
                .unwrap()
        }
        Err(e) => api_error(502, "api_error", format!("upstream unreachable: {e}")),
    }
}

struct SettleCtx {
    db: PgPool,
    ledger_id: i64,
    model: String,
    span: tracing::Span,
}

impl SettleCtx {
    async fn done(self, usage: Usage, ok: bool, status: Option<u16>, request_id: Option<String>) {
        let s = Settlement {
            cost_micros: cost_micros(&self.model, &usage),
            usage,
            ok,
            upstream_status: status,
            request_id,
        };
        self.span.record("hal.cost_micros", s.cost_micros);
        self.span
            .record("gen_ai.usage.input_tokens", s.usage.input_tokens);
        self.span
            .record("gen_ai.usage.output_tokens", s.usage.output_tokens);
        if let Some(st) = status {
            self.span.record("http.upstream_status", st);
        }
        self.span
            .record("hal.outcome", if ok { "settled" } else { "failed" });
        tracing::info!(parent: &self.span, cost_micros = s.cost_micros, ok, "settled");
        if let Err(e) = db::settle(&self.db, self.ledger_id, &s).await {
            tracing::error!(ledger_id = self.ledger_id, "settle failed: {e}");
        }
    }
}

/// Passes the SSE stream through untouched while reading usage from
/// `message_start` and `message_delta`. Settles when the stream ends, or when
/// it is dropped early (client gone): what was used so far is still charged.
struct UsageTap {
    inner: Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>,
    parser: SseParser,
    usage: Usage,
    settle: Option<(SettleCtx, Option<String>)>,
    finished: bool,
}

impl UsageTap {
    fn observe(&mut self, chunk: &[u8]) {
        for ev in self.parser.feed(chunk) {
            let Ok(v) = serde_json::from_str::<Value>(&ev.data) else {
                continue;
            };
            let u = match v["type"].as_str() {
                Some("message_start") => &v["message"]["usage"],
                Some("message_delta") => &v["usage"],
                _ => continue,
            };
            if let Ok(u) = serde_json::from_value::<Usage>(u.clone()) {
                merge(&mut self.usage, &u);
            }
        }
    }

    fn finish(&mut self, ok: bool) {
        if let Some((ctx, rid)) = self.settle.take() {
            let usage = self.usage;
            tokio::spawn(async move { ctx.done(usage, ok, Some(200), rid).await });
        }
    }
}

/// Usage fields only grow during a stream; keep the largest seen.
fn merge(acc: &mut Usage, u: &Usage) {
    acc.input_tokens = acc.input_tokens.max(u.input_tokens);
    acc.output_tokens = acc.output_tokens.max(u.output_tokens);
    acc.cache_read_input_tokens = acc.cache_read_input_tokens.max(u.cache_read_input_tokens);
    acc.cache_creation_input_tokens = acc
        .cache_creation_input_tokens
        .max(u.cache_creation_input_tokens);
    if u.cache_creation.is_some() {
        acc.cache_creation = u.cache_creation;
    }
}

impl Stream for UsageTap {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.inner.poll_next_unpin(cx) {
            Poll::Ready(Some(Ok(b))) => {
                self.observe(&b);
                Poll::Ready(Some(Ok(b)))
            }
            Poll::Ready(Some(Err(e))) => {
                self.finished = true;
                // Usage already streamed is still billed upstream.
                self.finish(true);
                Poll::Ready(Some(Err(std::io::Error::other(e))))
            }
            Poll::Ready(None) => {
                self.finished = true;
                self.finish(true);
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for UsageTap {
    fn drop(&mut self) {
        if !self.finished {
            self.finish(true);
        }
    }
}

#[derive(serde::Deserialize)]
pub struct SyncBody {
    /// Line number of the first record in `records`.
    from: i64,
    records: Vec<Value>,
    #[serde(default)]
    workspace: String,
    #[serde(default)]
    model: String,
}

/// Upload lines of a session log (findings/00 §9: transcripts in the
/// session-viewer store, team ACL, 30-day retention). Guests don't sync.
pub async fn sync_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(client_id): axum::extract::Path<String>,
    axum::Json(b): axum::Json<SyncBody>,
) -> Response {
    use axum::response::IntoResponse;
    let p = match principal(&state, &headers).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if !state.authz.allows(&p, crate::authz::Action::SyncSession) {
        return api_error(
            403,
            "permission_error",
            "this account's sessions stay on its machine (guests don't sync)",
        );
    }
    let ok_id = !client_id.is_empty()
        && client_id.len() <= 128
        && client_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if !ok_id || b.from < 0 || b.records.len() > 2000 {
        return api_error(
            400,
            "invalid_request_error",
            "bad session id, offset or batch size",
        );
    }
    // Sealed teams' transcripts go to the sealed database only.
    let pool = match crate::commons::pool_for(&state, &p).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    match db::sync_session(pool, &p, &client_id, &b.workspace, &b.model, b.from, &b.records).await {
        Ok(db::SyncResult::Stored(n)) => axum::Json(serde_json::json!({"stored": n})).into_response(),
        Ok(db::SyncResult::Gap(n)) => (
            axum::http::StatusCode::CONFLICT,
            axum::Json(serde_json::json!({"stored": n, "error": {"type": "gap", "message": format!("resend from line {n}")}})),
        )
            .into_response(),
        Err(e) => api_error(500, "api_error", format!("hald database: {e}")),
    }
}

/// Sessions the caller may see (own; team's for leads; all for admins).
pub async fn list_sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    use axum::response::IntoResponse;
    let p = match principal(&state, &headers).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let pool = match crate::commons::pool_for(&state, &p).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    match db::visible_sessions(pool, &p, 100).await {
        Ok(rows) => axum::Json(rows).into_response(),
        Err(e) => api_error(500, "api_error", format!("hald database: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_are_worst_case_and_unknown_models_refused() {
        // Opus 5.5: $4 in / $20 out per Mtok. 3000 bytes ≈ 1000 tokens.
        assert_eq!(estimate_micros("claude-opus-5-5", 3000, 1000), Some(24_000));
        assert_eq!(estimate_micros("gpt-x", 3000, 1000), None);
    }

    #[test]
    fn usage_merge_keeps_largest() {
        let mut a = Usage {
            input_tokens: 100,
            cache_read_input_tokens: 50,
            ..Default::default()
        };
        merge(
            &mut a,
            &Usage {
                output_tokens: 42,
                ..Default::default()
            },
        );
        assert_eq!(
            (a.input_tokens, a.output_tokens, a.cache_read_input_tokens),
            (100, 42, 50)
        );
    }
}
