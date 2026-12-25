//! Model providers for HAL.
//!
//! `Provider` is the single seam between the agent loop and any model backend.
//! - `anthropic::Anthropic` speaks the Messages API over raw HTTP + SSE
//!   (there is no official Rust SDK), directly or through HAL's gateway.
//! - `openai::OpenAiCompat` speaks `/v1/chat/completions` for local servers
//!   (Ollama, llama-swap, vLLM, llama.cpp).
//!
//! Retries live in `retry::send_with_retry` so every caller gets the same
//! policy (findings/07 §G).

pub mod anthropic;
pub mod local;
pub mod mock;
pub mod openai;
pub mod pricing;
pub mod retry;
pub mod sse;

use async_trait::async_trait;
use hal_proto::{AssistantTurn, CacheControl, Message, StreamDelta, ToolDef};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Anthropic,
    OpenAiCompat,
}

#[derive(Debug, Clone)]
pub struct SystemBlock {
    pub text: String,
    pub cache: Option<CacheControl>,
}

/// One model request, provider-neutral.
///
/// Cache layout (findings/05 P1): tools and the system prompt form a frozen
/// prefix (breakpoint on the last system block, 1h); the transcript is cached
/// by top-level automatic caching (5m). Volatile data never goes in `system`.
#[derive(Debug, Clone)]
pub struct ModelRequest {
    pub model: String,
    pub system: Vec<SystemBlock>,
    pub tools: Vec<ToolDef>,
    pub messages: Vec<Message>,
    pub max_tokens: u32,
    /// `low|medium|high|xhigh|max`. Always set explicitly: defaults differ by model.
    pub effort: Option<String>,
    /// e.g. `summarized`, `updates`, `omitted`.
    pub thinking_display: Option<String>,
    /// Top-level automatic caching of the transcript.
    pub auto_cache: bool,
    /// Stream tool inputs as they are generated (client validates).
    pub eager_tool_input: bool,
    pub betas: Vec<String>,
    /// Server-side compaction (Claude only): summarize older context once the
    /// prompt passes `trigger_tokens`. Compaction blocks come back in the
    /// response and must be replayed verbatim.
    pub compaction: Option<Compaction>,
    /// Local models that think only on demand: think on this request (the
    /// agent sets it while the last check after a change is failing).
    pub think_boost: bool,
    /// The same question should get the same answer. Local models only: the
    /// newest cloud models take no sampling settings.
    pub steady: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Compaction {
    pub trigger_tokens: u64,
    pub instructions: Option<String>,
}

pub const COMPACTION_BETA: &str = "compact-2026-01-12";

impl ModelRequest {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            system: vec![],
            tools: vec![],
            messages: vec![],
            max_tokens: 64_000,
            effort: None,
            thinking_display: None,
            auto_cache: true,
            eager_tool_input: true,
            betas: vec![],
            compaction: None,
            think_boost: false,
            steady: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    RateLimited,
    Overloaded,
    Server,
    /// Spend cap reached (Anthropic tier/workspace or HAL budget). Never retry.
    SpendLimit,
    Auth,
    InvalidRequest,
    TooLarge,
    Network,
    /// Stream ended without `message_stop`, or an SSE error mid-stream.
    StreamBroken,
    Parse,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{kind:?} ({status:?}): {message}")]
pub struct ProviderError {
    pub kind: ErrorKind,
    pub status: Option<u16>,
    pub message: String,
    pub retry_after: Option<Duration>,
    /// Server explicitly said not to retry (`x-should-retry: false`).
    pub no_retry: bool,
}

impl ProviderError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            status: None,
            message: message.into(),
            retry_after: None,
            no_retry: false,
        }
    }
    pub fn retryable(&self) -> bool {
        if self.no_retry {
            return false;
        }
        matches!(
            self.kind,
            ErrorKind::RateLimited
                | ErrorKind::Overloaded
                | ErrorKind::Server
                | ErrorKind::Network
                | ErrorKind::StreamBroken
        )
    }
}

pub type DeltaSink<'a> = &'a (dyn Fn(StreamDelta) + Send + Sync);

#[async_trait]
pub trait Provider: Send + Sync {
    fn kind(&self) -> ProviderKind;
    /// Human-readable backend label, e.g. `anthropic` or `local:ollama`.
    fn label(&self) -> String;
    /// Where requests are sent, to tell people where their text goes.
    fn base_url(&self) -> Option<&str> {
        None
    }
    /// Max prompt tokens this backend can take for a reply of `max_tokens`
    /// (local servers with a fixed context window). None = no hard limit
    /// HAL needs to manage.
    fn prompt_budget(&self, _max_tokens: u32) -> Option<u64> {
        None
    }
    /// The backend's context window, for display.
    fn context_window(&self) -> Option<u64> {
        None
    }
    /// Stream one request to completion. `on_delta` gets live fragments for
    /// rendering; the returned turn is authoritative.
    async fn send(
        &self,
        req: &ModelRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<AssistantTurn, ProviderError>;
}

/// Classify an HTTP error response. Shared by both providers.
pub(crate) fn classify_http(
    status: u16,
    body: &str,
    retry_after: Option<Duration>,
    should_retry: Option<bool>,
) -> ProviderError {
    let lower = body.to_ascii_lowercase();
    let kind = if lower.contains("spend_limit") || lower.contains("you have reached your specified")
    {
        ErrorKind::SpendLimit
    } else {
        match status {
            429 => ErrorKind::RateLimited,
            529 => ErrorKind::Overloaded,
            401 | 403 => ErrorKind::Auth,
            413 => ErrorKind::TooLarge,
            500..=599 => {
                if lower.contains("overloaded") {
                    ErrorKind::Overloaded
                } else {
                    ErrorKind::Server
                }
            }
            _ => ErrorKind::InvalidRequest,
        }
    };
    let message = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(|m| m.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.chars().take(500).collect());
    ProviderError {
        kind,
        status: Some(status),
        message,
        retry_after,
        no_retry: should_retry == Some(false),
    }
}

pub(crate) fn header_retry_after(h: &reqwest::header::HeaderMap) -> Option<Duration> {
    h.get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()
        .map(Duration::from_secs_f64)
}

pub(crate) fn header_should_retry(h: &reqwest::header::HeaderMap) -> Option<bool> {
    h.get("x-should-retry")?
        .to_str()
        .ok()
        .map(|v| v.eq_ignore_ascii_case("true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_errors() {
        assert_eq!(
            classify_http(529, "{}", None, None).kind,
            ErrorKind::Overloaded
        );
        assert_eq!(
            classify_http(
                429,
                r#"{"error":{"type":"rate_limit_error","message":"slow"}}"#,
                None,
                None
            )
            .kind,
            ErrorKind::RateLimited
        );
        let spend = classify_http(
            429,
            r#"{"error":{"type":"rate_limit_error","message":"x","error_code":"enforced_spend_limit_reached"}}"#,
            None,
            None,
        );
        assert_eq!(spend.kind, ErrorKind::SpendLimit);
        assert!(!spend.retryable());
        assert_eq!(
            classify_http(
                400,
                "You have reached your specified API usage limits",
                None,
                None
            )
            .kind,
            ErrorKind::SpendLimit
        );
        let e = classify_http(500, "{}", None, Some(false));
        assert!(!e.retryable());
        assert_eq!(
            classify_http(400, r#"{"error":{"message":"bad"}}"#, None, None).message,
            "bad"
        );
    }
}
