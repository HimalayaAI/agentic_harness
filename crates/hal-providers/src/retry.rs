//! Retry policy for model calls (findings/07 §G, simplified for the client).
//!
//! - Spend limits, auth and invalid requests: never retried.
//! - `retry-after` honoured exactly (plus small jitter).
//! - Otherwise full jitter: rand(0, min(cap, base * 2^n)).
//! - A broken stream retries the whole request; tools only run after a turn
//!   completes, so no tool is ever executed twice by a retry.

use crate::{DeltaSink, ModelRequest, Provider, ProviderError};
use hal_proto::{AssistantTurn, StreamDelta};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base: Duration,
    pub cap: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            base: Duration::from_millis(500),
            cap: Duration::from_secs(8),
        }
    }
}

impl RetryPolicy {
    pub fn batch() -> Self {
        Self {
            max_attempts: 8,
            ..Self::default()
        }
    }

    pub fn delay(&self, attempt: u32, err: &ProviderError) -> Duration {
        if let Some(ra) = err.retry_after {
            return ra + Duration::from_millis(jitter_ms(250));
        }
        let exp = self.base.saturating_mul(1u32 << attempt.min(16));
        let ceiling = exp.min(self.cap).as_millis() as u64;
        Duration::from_millis(jitter_ms(ceiling.max(1)))
    }
}

/// Cheap jitter without an RNG dependency: nanosecond clock mixed through a
/// splitmix step. Fine for spreading retries; not for anything secret.
fn jitter_ms(max: u64) -> u64 {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let mut z = n.wrapping_add(0x9E3779B97F4A7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    (z ^ (z >> 31)) % (max + 1)
}

pub async fn send_with_retry(
    provider: &dyn Provider,
    req: &ModelRequest,
    on_delta: DeltaSink<'_>,
    policy: RetryPolicy,
) -> Result<AssistantTurn, ProviderError> {
    let mut attempt = 0;
    loop {
        match provider.send(req, on_delta).await {
            Ok(t) => return Ok(t),
            Err(e) if e.retryable() && attempt + 1 < policy.max_attempts => {
                let wait = policy.delay(attempt, &e);
                on_delta(StreamDelta::Retrying {
                    attempt: attempt + 1,
                    wait_ms: wait.as_millis() as u64,
                    reason: format!("{:?}: {}", e.kind, e.message),
                });
                tokio::time::sleep(wait).await;
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ErrorKind, ProviderKind};
    use async_trait::async_trait;
    use hal_proto::{Message, StopReason, Usage};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Flaky {
        fails: Vec<ErrorKind>,
        calls: AtomicU32,
    }

    #[async_trait]
    impl Provider for Flaky {
        fn kind(&self) -> ProviderKind {
            ProviderKind::Anthropic
        }
        fn label(&self) -> String {
            "flaky".into()
        }
        async fn send(
            &self,
            _r: &ModelRequest,
            _d: DeltaSink<'_>,
        ) -> Result<AssistantTurn, ProviderError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) as usize;
            if let Some(k) = self.fails.get(n) {
                let mut e = ProviderError::new(*k, "x");
                e.retry_after = Some(Duration::from_millis(1));
                return Err(e);
            }
            Ok(AssistantTurn {
                message: Message::user_text("ok"),
                stop_reason: StopReason::EndTurn,
                usage: Usage::default(),
                model: "m".into(),
                refusal_category: None,
            })
        }
    }

    #[tokio::test]
    async fn retries_transient_then_succeeds() {
        let p = Flaky {
            fails: vec![ErrorKind::Overloaded, ErrorKind::StreamBroken],
            calls: AtomicU32::new(0),
        };
        let seen = Mutex::new(0);
        let sink = |d: StreamDelta| {
            if matches!(d, StreamDelta::Retrying { .. }) {
                *seen.lock().unwrap() += 1
            }
        };
        let r = send_with_retry(&p, &ModelRequest::new("m"), &sink, RetryPolicy::default()).await;
        assert!(r.is_ok());
        assert_eq!(*seen.lock().unwrap(), 2);
    }

    #[tokio::test]
    async fn never_retries_spend_limit() {
        let p = Flaky {
            fails: vec![ErrorKind::SpendLimit],
            calls: AtomicU32::new(0),
        };
        let r = send_with_retry(&p, &ModelRequest::new("m"), &|_| {}, RetryPolicy::default()).await;
        assert_eq!(r.unwrap_err().kind, ErrorKind::SpendLimit);
        assert_eq!(p.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn delay_is_bounded() {
        let p = RetryPolicy::default();
        let e = ProviderError::new(ErrorKind::Server, "x");
        for a in 0..20 {
            assert!(p.delay(a, &e) <= p.cap);
        }
    }
}
