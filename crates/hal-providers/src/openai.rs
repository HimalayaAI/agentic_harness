//! OpenAI-compatible `/v1/chat/completions` for local models
//! (Ollama, llama-swap, vLLM, llama.cpp server).
//!
//! HAL's canonical transcript is Anthropic-shaped; this module translates at
//! the edge. Thinking blocks are dropped (local models can't read them), and
//! tool results become `role: tool` messages.

use crate::anthropic::INVALID_JSON_KEY;
use crate::sse::SseParser;
use crate::{
    DeltaSink, ErrorKind, ModelRequest, Provider, ProviderError, ProviderKind, classify_http,
    header_retry_after, header_should_retry,
};
use async_trait::async_trait;
use futures::StreamExt;
use hal_proto::{AssistantTurn, Block, KnownBlock, Message, Role, StopReason, StreamDelta, Usage};
use serde_json::{Value, json};

#[derive(Clone)]
pub struct OpenAiCompat {
    http: reqwest::Client,
    /// e.g. `http://localhost:11434/v1`
    base_url: String,
    api_key: Option<String>,
    label: String,
    /// Cleared when the server says the model can't take tools (e.g. gemma3
    /// on Ollama); later requests then run chat-only.
    tools_ok: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Server context window when known (llama.cpp /props, vLLM max_model_len).
    context: Option<u64>,
}

impl OpenAiCompat {
    pub fn new(
        base_url: impl Into<String>,
        api_key: Option<String>,
        label: impl Into<String>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .build()
            .expect("reqwest client");
        Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key,
            label: label.into(),
            tools_ok: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            context: None,
        }
    }

    pub fn with_context(mut self, ctx: Option<u64>) -> Self {
        self.context = ctx;
        self
    }

    pub fn supports_tools(&self) -> bool {
        self.tools_ok.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn build_body(req: &ModelRequest) -> Value {
        let mut msgs: Vec<Value> = Vec::new();
        let sys: Vec<&str> = req.system.iter().map(|b| b.text.as_str()).collect();
        if !sys.is_empty() {
            msgs.push(json!({"role": "system", "content": sys.join("\n\n")}));
        }
        for m in &req.messages {
            translate_message(m, &mut msgs);
        }
        let mut body = json!({
            "model": req.model,
            "messages": msgs,
            "stream": true,
            "stream_options": {"include_usage": true},
            "max_tokens": req.max_tokens.min(32_768),
        });
        if !req.tools.is_empty() {
            body["tools"] = Value::Array(
                req.tools
                    .iter()
                    .map(|t| {
                        json!({"type": "function", "function": {
                            "name": t.name, "description": t.description, "parameters": t.input_schema}})
                    })
                    .collect(),
            );
        }
        body
    }
}

fn translate_message(m: &Message, out: &mut Vec<Value>) {
    match m.role {
        Role::System => out.push(json!({"role": "system", "content": m.text()})),
        Role::User => {
            let mut text = Vec::new();
            for b in &m.content {
                match b {
                    Block::Known(KnownBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    }) => {
                        let c = if *is_error {
                            format!("ERROR: {content}")
                        } else {
                            content.clone()
                        };
                        out.push(
                            json!({"role": "tool", "tool_call_id": tool_use_id, "content": c}),
                        );
                    }
                    Block::Known(KnownBlock::Text { text: t, .. }) => text.push(t.clone()),
                    _ => {}
                }
            }
            if !text.is_empty() {
                out.push(json!({"role": "user", "content": text.join("\n")}));
            }
        }
        Role::Assistant => {
            let text = m.text();
            let calls: Vec<Value> = m
                .tool_calls()
                .into_iter()
                .map(|c| {
                    json!({"id": c.id, "type": "function",
                           "function": {"name": c.name, "arguments": c.input.to_string()}})
                })
                .collect();
            let mut o = json!({"role": "assistant", "content": text});
            if !calls.is_empty() {
                o["tool_calls"] = Value::Array(calls);
            }
            out.push(o);
        }
    }
}

#[async_trait]
impl Provider for OpenAiCompat {
    fn kind(&self) -> ProviderKind {
        ProviderKind::OpenAiCompat
    }
    fn base_url(&self) -> Option<&str> {
        Some(&self.base_url)
    }
    fn label(&self) -> String {
        self.label.clone()
    }
    fn prompt_budget(&self, max_tokens: u32) -> Option<u64> {
        self.context.map(|n| {
            n.saturating_sub((max_tokens as u64).min(n / 4))
                .saturating_sub(256)
        })
    }
    fn context_window(&self) -> Option<u64> {
        self.context
    }

    async fn send(
        &self,
        req: &ModelRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<AssistantTurn, ProviderError> {
        use std::sync::atomic::Ordering;
        let mut body = Self::build_body(req);
        if !self.supports_tools() {
            strip_tools(&mut body);
        }
        match self.send_body(&body, &req.model, on_delta).await {
            Err(e)
                if e.kind == ErrorKind::InvalidRequest
                    && e.message.contains("does not support tools")
                    && body.get("tools").is_some() =>
            {
                self.tools_ok.store(false, Ordering::Relaxed);
                on_delta(StreamDelta::Retrying {
                    attempt: 1,
                    wait_ms: 0,
                    reason: format!(
                        "{} can't call tools; continuing as chat-only (no file or shell access)",
                        req.model
                    ),
                });
                strip_tools(&mut body);
                self.send_body(&body, &req.model, on_delta).await
            }
            r => r,
        }
    }
}

/// Remove tools and flatten tool traffic to text, for models without tool support.
fn strip_tools(body: &mut Value) {
    if let Some(o) = body.as_object_mut() {
        o.remove("tools");
    }
    if let Some(msgs) = body["messages"].as_array_mut() {
        for m in msgs.iter_mut() {
            if m["role"] == "tool" {
                let c = m["content"].as_str().unwrap_or_default().to_owned();
                *m = json!({"role": "user", "content": format!("[tool result]\n{c}")});
            } else if let Some(o) = m.as_object_mut() {
                o.remove("tool_calls");
            }
        }
    }
}

impl OpenAiCompat {
    async fn send_body(
        &self,
        body: &Value,
        model: &str,
        on_delta: DeltaSink<'_>,
    ) -> Result<AssistantTurn, ProviderError> {
        let mut rb = self
            .http
            .post(format!("{}/chat/completions", self.base_url))
            .json(body);
        if let Some(k) = &self.api_key {
            rb = rb.bearer_auth(k);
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
        let mut acc = ChatAccumulator::new(model.to_owned());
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

#[derive(Default)]
struct PendingCall {
    id: String,
    name: String,
    args: String,
}

pub struct ChatAccumulator {
    model: String,
    text: String,
    calls: Vec<PendingCall>,
    finish: Option<String>,
    usage: Usage,
    done: bool,
}

impl ChatAccumulator {
    pub fn new(model: String) -> Self {
        Self {
            model,
            text: String::new(),
            calls: vec![],
            finish: None,
            usage: Usage::default(),
            done: false,
        }
    }

    pub fn handle(&mut self, data: &str, on_delta: DeltaSink<'_>) -> Result<(), ProviderError> {
        if data.trim() == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let v: Value = serde_json::from_str(data)
            .map_err(|e| ProviderError::new(ErrorKind::Parse, format!("bad chunk json: {e}")))?;
        if let Some(err) = v.get("error") {
            return Err(ProviderError::new(ErrorKind::StreamBroken, err.to_string()));
        }
        if let Some(m) = v["model"].as_str() {
            self.model = m.to_owned();
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            self.usage.input_tokens = u["prompt_tokens"].as_u64().unwrap_or(0);
            self.usage.output_tokens = u["completion_tokens"].as_u64().unwrap_or(0);
        }
        let Some(choice) = v["choices"].get(0) else {
            return Ok(());
        };
        let d = &choice["delta"];
        for key in ["reasoning_content", "reasoning"] {
            if let Some(t) = d[key].as_str().filter(|t| !t.is_empty()) {
                on_delta(StreamDelta::Thinking { text: t.into() });
            }
        }
        if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
            self.text.push_str(t);
            on_delta(StreamDelta::Text { text: t.into() });
        }
        if let Some(tcs) = d["tool_calls"].as_array() {
            for tc in tcs {
                let idx = tc["index"].as_u64().unwrap_or(self.calls.len() as u64) as usize;
                if self.calls.len() <= idx {
                    self.calls.resize_with(idx + 1, PendingCall::default);
                }
                let c = &mut self.calls[idx];
                if let Some(id) = tc["id"].as_str().filter(|s| !s.is_empty()) {
                    c.id = id.to_owned();
                }
                if let Some(n) = tc
                    .pointer("/function/name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    c.name = n.to_owned();
                    on_delta(StreamDelta::ToolStart {
                        id: c.id.clone(),
                        name: c.name.clone(),
                    });
                }
                // Ollama sometimes sends arguments as an object rather than a string.
                match tc.pointer("/function/arguments") {
                    Some(Value::String(s)) => c.args.push_str(s),
                    Some(o @ Value::Object(_)) => c.args = o.to_string(),
                    _ => {}
                }
            }
        }
        if let Some(f) = choice["finish_reason"].as_str() {
            self.finish = Some(f.to_owned());
        }
        Ok(())
    }

    pub fn finish(self) -> Result<AssistantTurn, ProviderError> {
        if !self.done && self.finish.is_none() {
            return Err(ProviderError::new(
                ErrorKind::StreamBroken,
                "stream ended early",
            ));
        }
        let mut content = Vec::new();
        if !self.text.is_empty() {
            content.push(Block::text(self.text));
        }
        let has_calls = !self.calls.is_empty();
        for (i, c) in self.calls.into_iter().enumerate() {
            let input = match serde_json::from_str::<Value>(&c.args) {
                Ok(v) if v.is_object() => v,
                _ if c.args.trim().is_empty() => json!({}),
                _ => json!({ INVALID_JSON_KEY: c.args }),
            };
            let id = if c.id.is_empty() {
                format!("call_{i}")
            } else {
                c.id
            };
            content.push(Block::Known(KnownBlock::ToolUse {
                id,
                name: c.name,
                input,
            }));
        }
        let stop_reason = match (self.finish.as_deref(), has_calls) {
            (_, true) => StopReason::ToolUse, // Ollama often reports "stop" with tool calls
            (Some("length"), _) => StopReason::MaxTokens,
            (Some("content_filter"), _) => StopReason::Refusal,
            _ => StopReason::EndTurn,
        };
        Ok(AssistantTurn {
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop_reason,
            usage: self.usage,
            model: self.model,
            refusal_category: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SystemBlock;
    use hal_proto::ToolDef;

    #[test]
    fn translates_transcript() {
        let mut req = ModelRequest::new("qwen3");
        req.system = vec![SystemBlock {
            text: "sys".into(),
            cache: None,
        }];
        req.tools = vec![ToolDef {
            name: "bash".into(),
            description: "run".into(),
            input_schema: json!({"type":"object"}),
        }];
        req.messages = vec![
            Message::user_text("list files"),
            Message {
                role: Role::Assistant,
                content: vec![
                    Block::Known(KnownBlock::Thinking {
                        thinking: "x".into(),
                        signature: "s".into(),
                    }),
                    Block::Known(KnownBlock::ToolUse {
                        id: "c1".into(),
                        name: "bash".into(),
                        input: json!({"command":"ls"}),
                    }),
                ],
            },
            Message {
                role: Role::User,
                content: vec![Block::tool_result("c1", "a.txt", false)],
            },
        ];
        let b = OpenAiCompat::build_body(&req);
        let m = b["messages"].as_array().unwrap();
        assert_eq!(m[0]["role"], "system");
        assert_eq!(
            m[2]["tool_calls"][0]["function"]["arguments"],
            r#"{"command":"ls"}"#
        );
        assert_eq!(
            m[3],
            json!({"role":"tool","tool_call_id":"c1","content":"a.txt"})
        );
        assert_eq!(b["tools"][0]["function"]["name"], "bash");
    }

    #[test]
    fn accumulates_streamed_tool_calls() {
        let mut acc = ChatAccumulator::new("m".into());
        let sink = |_d: StreamDelta| {};
        for line in [
            r#"{"choices":[{"delta":{"content":"ok "}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"bash","arguments":"{\"comm"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"and\":\"ls\"}"}}]},"finish_reason":"stop"}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5}}"#,
            "[DONE]",
        ] {
            acc.handle(line, &sink).unwrap();
        }
        let t = acc.finish().unwrap();
        assert_eq!(t.stop_reason, StopReason::ToolUse);
        assert_eq!(t.message.tool_calls()[0].input, json!({"command":"ls"}));
        assert_eq!(t.usage.input_tokens, 10);
    }
}
