//! Anthropic Messages API over raw HTTP + SSE.
//!
//! Points at `https://api.anthropic.com` directly, or at HAL's gateway
//! (`base_url` + bearer token), which forwards the body and headers untouched.

use crate::sse::SseParser;
use crate::{
    DeltaSink, ErrorKind, ModelRequest, Provider, ProviderError, ProviderKind, classify_http,
    header_retry_after, header_should_retry,
};
use async_trait::async_trait;
use futures::StreamExt;
use hal_proto::{AssistantTurn, Block, Message, Role, StopReason, StreamDelta, Usage};
use serde_json::{Map, Value, json};

pub const API_VERSION: &str = "2026-10-21";
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";

#[derive(Clone)]
pub enum Auth {
    /// Raw Anthropic key (`x-api-key`). Only HAL's gateway should hold these.
    ApiKey(String),
    /// Bearer token: a HAL virtual token for the gateway, or an OAuth token.
    Bearer(String),
}

#[derive(Clone)]
pub struct Anthropic {
    http: reqwest::Client,
    base_url: String,
    auth: Auth,
}

impl Anthropic {
    pub fn new(base_url: impl Into<String>, auth: Auth) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .build()
            .expect("reqwest client");
        Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            auth,
        }
    }

    /// Build the JSON body. Public for tests and for `count_tokens` reuse.
    pub fn build_body(req: &ModelRequest) -> Value {
        let mut body = Map::new();
        body.insert("model".into(), json!(req.model));
        body.insert("max_tokens".into(), json!(req.max_tokens));
        body.insert("stream".into(), json!(true));
        if !req.system.is_empty() {
            let sys: Vec<Value> = req
                .system
                .iter()
                .map(|b| {
                    let mut o = json!({"type": "text", "text": b.text});
                    if let Some(cc) = &b.cache {
                        o["cache_control"] = serde_json::to_value(cc).unwrap();
                    }
                    o
                })
                .collect();
            body.insert("system".into(), Value::Array(sys));
        }
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| {
                    let mut o = json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.input_schema,
                    });
                    if req.eager_tool_input {
                        o["eager_input_streaming"] = json!(true);
                    }
                    o
                })
                .collect();
            body.insert("tools".into(), Value::Array(tools));
        }
        body.insert(
            "messages".into(),
            serde_json::to_value(&req.messages).unwrap(),
        );
        let mut thinking = json!({"type": "adaptive"});
        if let Some(d) = &req.thinking_display {
            thinking["display"] = json!(d);
        }
        body.insert("thinking".into(), thinking);
        if let Some(e) = &req.effort {
            body.insert("output_config".into(), json!({"effort": e}));
        }
        if let Some(c) = &req.compaction {
            let mut edit = json!({
                "type": "compact_20260112",
                "trigger": {"type": "input_tokens", "value": c.trigger_tokens},
            });
            if let Some(i) = &c.instructions {
                edit["instructions"] = json!(i);
            }
            body.insert("context_management".into(), json!({"edits": [edit]}));
        }
        if req.auto_cache {
            body.insert("cache_control".into(), json!({"type": "ephemeral"}));
        }
        Value::Object(body)
    }
}

#[async_trait]
impl Provider for Anthropic {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Anthropic
    }
    fn base_url(&self) -> Option<&str> {
        Some(&self.base_url)
    }
    fn label(&self) -> String {
        if self.base_url == DEFAULT_BASE_URL {
            "anthropic".into()
        } else {
            format!("anthropic@{}", self.base_url)
        }
    }

    async fn send(
        &self,
        req: &ModelRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<AssistantTurn, ProviderError> {
        let body = Self::build_body(req);
        let mut rb = self
            .http
            .post(format!("{}/v1/messages", self.base_url))
            .header("anthropic-version", API_VERSION)
            .header("content-type", "application/json")
            .json(&body);
        rb = match &self.auth {
            Auth::ApiKey(k) => rb.header("x-api-key", k),
            Auth::Bearer(t) => rb.bearer_auth(t),
        };
        let mut betas = req.betas.clone();
        if req.compaction.is_some() && !betas.iter().any(|b| b == crate::COMPACTION_BETA) {
            betas.push(crate::COMPACTION_BETA.into());
        }
        if !betas.is_empty() {
            rb = rb.header("anthropic-beta", betas.join(","));
        }
        let resp = rb
            .send()
            .await
            .map_err(|e| ProviderError::new(ErrorKind::Network, e.to_string()))?;
        let status = resp.status().as_u16();
        if status != 200 {
            let ra = header_retry_after(resp.headers());
            let sr = header_should_retry(resp.headers());
            let text = resp.text().await.unwrap_or_default();
            return Err(classify_http(status, &text, ra, sr));
        }
        let mut acc = StreamAccumulator::default();
        let mut parser = SseParser::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|e| ProviderError::new(ErrorKind::StreamBroken, e.to_string()))?;
            for ev in parser.feed(&chunk) {
                acc.handle(&ev.data, on_delta)?;
            }
        }
        if let Some(ev) = parser.finish() {
            acc.handle(&ev.data, on_delta)?;
        }
        acc.finish()
    }
}

/// Folds Messages API stream events into an `AssistantTurn`.
///
/// Blocks are accumulated as raw JSON starting from `content_block_start` and
/// deltas are applied generically, so block types HAL doesn't model
/// (compaction, server tools, citations) survive for verbatim replay.
#[derive(Default)]
pub struct StreamAccumulator {
    model: String,
    blocks: Vec<Value>,
    partial_json: Vec<Option<String>>,
    usage: Usage,
    stop_reason: Option<StopReason>,
    refusal_category: Option<String>,
    saw_stop: bool,
}

impl StreamAccumulator {
    pub fn handle(&mut self, data: &str, on_delta: DeltaSink<'_>) -> Result<(), ProviderError> {
        let v: Value = serde_json::from_str(data)
            .map_err(|e| ProviderError::new(ErrorKind::Parse, format!("bad SSE json: {e}")))?;
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        match ty {
            "message_start" => {
                let m = &v["message"];
                self.model = m["model"].as_str().unwrap_or_default().to_owned();
                if let Ok(u) = serde_json::from_value::<Usage>(m["usage"].clone()) {
                    self.usage = u;
                }
            }
            "content_block_start" => {
                let idx = v["index"].as_u64().unwrap_or(0) as usize;
                let block = v["content_block"].clone();
                if self.blocks.len() <= idx {
                    self.blocks.resize(idx + 1, Value::Null);
                    self.partial_json.resize(idx + 1, None);
                }
                if block["type"] == "tool_use" {
                    self.partial_json[idx] = Some(String::new());
                    on_delta(StreamDelta::ToolStart {
                        id: block["id"].as_str().unwrap_or_default().into(),
                        name: block["name"].as_str().unwrap_or_default().into(),
                    });
                }
                self.blocks[idx] = block;
            }
            "content_block_delta" => {
                let idx = v["index"].as_u64().unwrap_or(0) as usize;
                let d = &v["delta"];
                let Some(block) = self.blocks.get_mut(idx) else {
                    return Err(ProviderError::new(
                        ErrorKind::Parse,
                        "delta for unknown block",
                    ));
                };
                match d["type"].as_str().unwrap_or("") {
                    "input_json_delta" => {
                        let frag = d["partial_json"].as_str().unwrap_or_default();
                        if let Some(Some(buf)) = self.partial_json.get_mut(idx) {
                            buf.push_str(frag);
                        }
                        on_delta(StreamDelta::ToolArgs {
                            id: block["id"].as_str().unwrap_or_default().into(),
                            partial_json: frag.into(),
                        });
                    }
                    "text_delta" => {
                        let t = d["text"].as_str().unwrap_or_default();
                        on_delta(StreamDelta::Text { text: t.into() });
                        apply_generic_delta(block, d);
                    }
                    "thinking_delta" => {
                        let t = d["thinking"].as_str().unwrap_or_default();
                        on_delta(StreamDelta::Thinking { text: t.into() });
                        apply_generic_delta(block, d);
                    }
                    _ => apply_generic_delta(block, d),
                }
            }
            "content_block_stop" => {
                let idx = v["index"].as_u64().unwrap_or(0) as usize;
                if let Some(Some(raw)) = self.partial_json.get_mut(idx).map(Option::take) {
                    let input = if raw.trim().is_empty() {
                        json!({})
                    } else {
                        match serde_json::from_str::<Value>(&raw) {
                            Ok(v) if v.is_object() => v,
                            // Strict parse failed: keep the raw text so the loop can
                            // answer with an INVALID_JSON error instead of running it.
                            _ => json!({ INVALID_JSON_KEY: raw }),
                        }
                    };
                    self.blocks[idx]["input"] = input;
                }
            }
            "message_delta" => {
                if let Some(sr) = v["delta"].get("stop_reason").filter(|s| !s.is_null()) {
                    self.stop_reason = serde_json::from_value(sr.clone()).ok();
                }
                if let Some(cat) = v["delta"]
                    .pointer("/stop_details/category")
                    .and_then(Value::as_str)
                {
                    self.refusal_category = Some(cat.to_owned());
                }
                if let Some(u) = v.get("usage") {
                    merge_usage(&mut self.usage, u);
                }
            }
            "message_stop" => self.saw_stop = true,
            "error" => {
                let et = v
                    .pointer("/error/type")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let msg = v
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("stream error");
                let kind = if et == "overloaded_error" {
                    ErrorKind::Overloaded
                } else {
                    ErrorKind::StreamBroken
                };
                return Err(ProviderError::new(kind, msg));
            }
            _ => {} // ping and future event types
        }
        Ok(())
    }

    pub fn finish(self) -> Result<AssistantTurn, ProviderError> {
        if !self.saw_stop {
            return Err(ProviderError::new(
                ErrorKind::StreamBroken,
                "stream ended without message_stop",
            ));
        }
        let content: Vec<Block> = self
            .blocks
            .into_iter()
            .filter(|b| !b.is_null())
            .map(|b| serde_json::from_value(b).expect("Block deserializes from any JSON"))
            .collect();
        Ok(AssistantTurn {
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop_reason: self.stop_reason.unwrap_or(StopReason::Other),
            usage: self.usage,
            model: self.model,
            refusal_category: self.refusal_category,
        })
    }
}

/// Marker key put in a tool input whose JSON failed to parse.
pub const INVALID_JSON_KEY: &str = "__hal_invalid_json";

/// Apply a delta to a raw block: strings append, singular objects push onto
/// the plural array (`citation` → `citations`), everything else replaces.
fn apply_generic_delta(block: &mut Value, delta: &Value) {
    let (Some(b), Some(d)) = (block.as_object_mut(), delta.as_object()) else {
        return;
    };
    for (k, v) in d {
        if k == "type" {
            continue;
        }
        if let (Some(Value::String(cur)), Value::String(add)) = (b.get_mut(k), v) {
            cur.push_str(add);
            continue;
        }
        let plural = format!("{k}s");
        let plural_ok = matches!(
            b.get(&plural),
            Some(Value::Array(_)) | Some(Value::Null) | None
        );
        if v.is_object() && plural_ok && k != "input" {
            if let Some(Value::Array(arr)) = b.get_mut(&plural) {
                arr.push(v.clone());
            } else {
                b.insert(plural, Value::Array(vec![v.clone()]));
            }
        } else {
            b.insert(k.clone(), v.clone());
        }
    }
}

fn merge_usage(u: &mut Usage, v: &Value) {
    let get = |k: &str| v.get(k).and_then(Value::as_u64);
    if let Some(x) = get("output_tokens") {
        u.output_tokens = x;
    }
    if let Some(x) = get("input_tokens").filter(|x| *x > 0) {
        u.input_tokens = x;
    }
    if let Some(x) = get("cache_read_input_tokens").filter(|x| *x > 0) {
        u.cache_read_input_tokens = x;
    }
    if let Some(x) = get("cache_creation_input_tokens").filter(|x| *x > 0) {
        u.cache_creation_input_tokens = x;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SystemBlock;
    use hal_proto::{CacheControl, KnownBlock, ToolDef};
    use std::sync::Mutex;

    fn run(events: &str) -> (Result<AssistantTurn, ProviderError>, Vec<StreamDelta>) {
        let deltas = Mutex::new(vec![]);
        let sink = |d: StreamDelta| deltas.lock().unwrap().push(d);
        let mut acc = StreamAccumulator::default();
        let mut p = SseParser::new();
        for ev in p.feed(events.as_bytes()) {
            if let Err(e) = acc.handle(&ev.data, &sink) {
                return (Err(e), deltas.into_inner().unwrap());
            }
        }
        (acc.finish(), deltas.into_inner().unwrap())
    }

    const TOOL_STREAM: &str = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"claude-opus-5-5","content":[],"usage":{"input_tokens":12,"cache_read_input_tokens":3000,"cache_creation_input_tokens":0,"output_tokens":1}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Check files."}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"EqQB"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: content_block_start
data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Looking."}}

event: content_block_stop
data: {"type":"content_block_stop","index":1}

event: ping
data: {"type":"ping"}

event: content_block_start
data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"bash","input":{}}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"comm"}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"and\": \"ls\"}"}}

event: content_block_stop
data: {"type":"content_block_stop","index":2}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":42}}

event: message_stop
data: {"type":"message_stop"}

"#;

    #[test]
    fn accumulates_thinking_text_and_tool_use() {
        let (turn, deltas) = run(TOOL_STREAM);
        let turn = turn.unwrap();
        assert_eq!(turn.stop_reason, StopReason::ToolUse);
        assert_eq!(turn.model, "claude-opus-5-5");
        assert_eq!(turn.usage.output_tokens, 42);
        assert_eq!(turn.usage.cache_read_input_tokens, 3000);
        assert_eq!(turn.message.content.len(), 3);
        assert_eq!(
            turn.message.content[0],
            Block::Known(KnownBlock::Thinking {
                thinking: "Check files.".into(),
                signature: "EqQB".into()
            })
        );
        let calls = turn.message.tool_calls();
        assert_eq!(calls[0].input, json!({"command":"ls"}));
        assert!(
            deltas
                .iter()
                .any(|d| matches!(d, StreamDelta::ToolStart { name, .. } if name == "bash"))
        );
        assert!(deltas.contains(&StreamDelta::Text {
            text: "Looking.".into()
        }));
    }

    #[test]
    fn truncated_stream_is_retryable_error() {
        let cut = TOOL_STREAM.split("event: message_stop").next().unwrap();
        let err = run(cut).0.unwrap_err();
        assert_eq!(err.kind, ErrorKind::StreamBroken);
        assert!(err.retryable());
    }

    #[test]
    fn invalid_tool_json_is_marked_not_dropped() {
        let s = TOOL_STREAM.replace(r#"and\": \"ls\"}"#, r#"and\": \"ls"#);
        let turn = run(&s).0.unwrap();
        let input = &turn.message.tool_calls()[0].input;
        assert!(input.get(INVALID_JSON_KEY).is_some());
    }

    #[test]
    fn refusal_and_midstream_error() {
        let refusal = r#"data: {"type":"message_start","message":{"model":"m","usage":{"input_tokens":5}}}

data: {"type":"message_delta","delta":{"stop_reason":"refusal","stop_details":{"type":"refusal","category":"cyber"}},"usage":{"output_tokens":0}}

data: {"type":"message_stop"}

"#;
        let t = run(refusal).0.unwrap();
        assert_eq!(t.stop_reason, StopReason::Refusal);
        assert_eq!(t.refusal_category.as_deref(), Some("cyber"));

        let err = r#"data: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}

"#;
        assert_eq!(run(err).0.unwrap_err().kind, ErrorKind::Overloaded);
    }

    #[test]
    fn unknown_block_types_survive() {
        let s = r#"data: {"type":"message_start","message":{"model":"m","usage":{}}}

data: {"type":"content_block_start","index":0,"content_block":{"type":"compaction","content":""}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"compaction_delta","content":"Summary so far"}}

data: {"type":"content_block_stop","index":0}

data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}

data: {"type":"message_stop"}

"#;
        let t = run(s).0.unwrap();
        assert_eq!(
            serde_json::to_value(&t.message.content[0]).unwrap(),
            json!({"type":"compaction","content":"Summary so far"})
        );
    }

    #[test]
    fn body_has_cache_layout_and_adaptive_thinking() {
        let mut req = ModelRequest::new("claude-opus-5-5");
        req.system = vec![SystemBlock {
            text: "core".into(),
            cache: Some(CacheControl::one_hour()),
        }];
        req.tools = vec![ToolDef {
            name: "bash".into(),
            description: "d".into(),
            input_schema: json!({"type":"object"}),
        }];
        req.messages = vec![Message::user_text("hi")];
        req.effort = Some("medium".into());
        let b = Anthropic::build_body(&req);
        assert_eq!(
            b["system"][0]["cache_control"],
            json!({"type":"ephemeral","ttl":"1h"})
        );
        assert_eq!(b["cache_control"], json!({"type":"ephemeral"}));
        assert_eq!(b["thinking"], json!({"type":"adaptive"}));
        assert_eq!(b["output_config"], json!({"effort":"medium"}));
        assert_eq!(b["tools"][0]["eager_input_streaming"], json!(true));
        assert!(b.get("context_management").is_none());
        req.compaction = Some(crate::Compaction {
            trigger_tokens: 100_000,
            instructions: Some("keep goals".into()),
        });
        let b2 = Anthropic::build_body(&req);
        assert_eq!(
            b2["context_management"],
            json!({"edits":[{"type":"compact_20260112","trigger":{"type":"input_tokens","value":100000},"instructions":"keep goals"}]})
        );
        assert!(
            b.get("tool_choice").is_none(),
            "forced tool_choice 400s on 5.5 models"
        );
    }
}
