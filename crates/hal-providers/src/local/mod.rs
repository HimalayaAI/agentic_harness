//! Local inference: auto-tuned context windows and server discovery.

pub mod memory;
pub mod ollama;
pub mod recipe;
pub mod tune;

use serde_json::Value;

/// Context window advertised by a non-Ollama OpenAI-compatible server:
/// llama.cpp `/props` (`n_ctx`) or vLLM `/v1/models` (`max_model_len`).
pub async fn discover_context(base: &str) -> Option<u64> {
    let c = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .ok()?;
    let root = ollama::root_of(base);
    if let Ok(r) = c.get(format!("{root}/props")).send().await
        && let Ok(v) = r.json::<Value>().await
        && let Some(n) = v
            .pointer("/default_generation_settings/n_ctx")
            .or_else(|| v.get("n_ctx"))
            .and_then(Value::as_u64)
    {
        return Some(n);
    }
    let v: Value = c
        .get(format!("{}/models", base.trim_end_matches('/')))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    v["data"].get(0)?.get("max_model_len")?.as_u64()
}
