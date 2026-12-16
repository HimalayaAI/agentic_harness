//! Shared wire and event types for HAL.
//!
//! The message model mirrors the Anthropic Messages API: it is HAL's canonical
//! transcript format. Other providers (OpenAI-compatible local servers) are
//! translated to and from it at the edge. Unknown content blocks (compaction,
//! fallback, server-tool results) are kept verbatim so they can be replayed
//! unchanged, which preserved thinking and compaction require.

pub mod functions;
pub mod verdict;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
}

/// A content block HAL understands, or a raw block it must replay untouched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Block {
    Known(KnownBlock),
    Raw(Value),
}

/// `deny_unknown_fields` matters: a block carrying fields HAL doesn't model
/// (e.g. text with `citations`) must fall through to `Block::Raw` so it is
/// replayed byte-for-byte instead of being silently stripped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum KnownBlock {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControl>,
    },
    Thinking {
        thinking: String,
        signature: String,
    },
    RedactedThinking {
        data: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        is_error: bool,
    },
}

impl Block {
    pub fn text(s: impl Into<String>) -> Self {
        Block::Known(KnownBlock::Text {
            text: s.into(),
            cache_control: None,
        })
    }
    pub fn tool_result(id: impl Into<String>, content: impl Into<String>, is_error: bool) -> Self {
        Block::Known(KnownBlock::ToolResult {
            tool_use_id: id.into(),
            content: content.into(),
            is_error,
        })
    }
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Block::Known(KnownBlock::Text { text, .. }) => Some(text),
            _ => None,
        }
    }
    pub fn as_tool_use(&self) -> Option<ToolCall> {
        match self {
            Block::Known(KnownBlock::ToolUse { id, name, input }) => Some(ToolCall {
                id: id.clone(),
                name: name.clone(),
                input: input.clone(),
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheControl {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<String>,
}

impl CacheControl {
    pub fn ephemeral() -> Self {
        Self {
            kind: "ephemeral".into(),
            ttl: None,
        }
    }
    pub fn one_hour() -> Self {
        Self {
            kind: "ephemeral".into(),
            ttl: Some("1h".into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<Block>,
}

impl Message {
    pub fn user_text(s: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: vec![Block::text(s)],
        }
    }
    pub fn tool_calls(&self) -> Vec<ToolCall> {
        self.content.iter().filter_map(Block::as_tool_use).collect()
    }
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(Block::as_text)
            .collect::<Vec<_>>()
            .join("")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// What the model is allowed to see about a tool. Rendered per provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_input_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: u64,
    /// Split of cache writes by TTL, when the API reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation: Option<CacheCreation>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheCreation {
    #[serde(default)]
    pub ephemeral_5m_input_tokens: u64,
    #[serde(default)]
    pub ephemeral_1h_input_tokens: u64,
}

impl Usage {
    pub fn add(&mut self, o: &Usage) {
        self.input_tokens += o.input_tokens;
        self.output_tokens += o.output_tokens;
        self.cache_read_input_tokens += o.cache_read_input_tokens;
        self.cache_creation_input_tokens += o.cache_creation_input_tokens;
        if let Some(oc) = o.cache_creation {
            let c = self
                .cache_creation
                .get_or_insert_with(CacheCreation::default);
            c.ephemeral_5m_input_tokens += oc.ephemeral_5m_input_tokens;
            c.ephemeral_1h_input_tokens += oc.ephemeral_1h_input_tokens;
        }
    }
    /// Total prompt size of the request that produced this usage.
    pub fn prompt_tokens(&self) -> u64 {
        self.input_tokens + self.cache_read_input_tokens + self.cache_creation_input_tokens
    }
    pub fn cache_hit_rate(&self) -> f64 {
        let p = self.prompt_tokens();
        if p == 0 {
            0.0
        } else {
            self.cache_read_input_tokens as f64 / p as f64
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    StopSequence,
    PauseTurn,
    Refusal,
    #[serde(other)]
    Other,
}

/// A finished assistant turn as returned by a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantTurn {
    pub message: Message,
    pub stop_reason: StopReason,
    pub usage: Usage,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal_category: Option<String>,
}

/// Incremental output while a provider streams, for live rendering only.
/// The authoritative result is the `AssistantTurn` returned at the end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StreamDelta {
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolStart {
        id: String,
        name: String,
    },
    ToolArgs {
        id: String,
        partial_json: String,
    },
    Retrying {
        attempt: u32,
        wait_ms: u64,
        reason: String,
    },
    /// Provider-side information worth showing (e.g. local context tuning).
    Info {
        text: String,
    },
}

/// Effects class of a tool, used by policy and the scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effects {
    Read,
    Write,
    Destructive,
    External,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_blocks_round_trip_verbatim() {
        let raw = json!({"type":"compaction","content":"summary","extra":{"a":1}});
        let b: Block = serde_json::from_value(raw.clone()).unwrap();
        assert!(matches!(b, Block::Raw(_)));
        assert_eq!(serde_json::to_value(&b).unwrap(), raw);
    }

    #[test]
    fn known_blocks_parse() {
        let b: Block = serde_json::from_value(
            json!({"type":"tool_use","id":"t1","name":"bash","input":{"command":"ls"}}),
        )
        .unwrap();
        assert_eq!(b.as_tool_use().unwrap().name, "bash");
        let t: Block =
            serde_json::from_value(json!({"type":"thinking","thinking":"","signature":"sig"}))
                .unwrap();
        assert!(matches!(t, Block::Known(KnownBlock::Thinking { .. })));
    }

    #[test]
    fn text_with_unmodelled_fields_stays_raw() {
        let raw = json!({"type":"text","text":"x","citations":[{"cited_text":"y"}]});
        let b: Block = serde_json::from_value(raw.clone()).unwrap();
        assert!(matches!(b, Block::Raw(_)));
        assert_eq!(
            serde_json::to_string(&b).unwrap(),
            serde_json::to_string(&raw).unwrap()
        );
    }

    #[test]
    fn tool_input_key_order_preserved() {
        let s = r#"{"type":"tool_use","id":"t","name":"n","input":{"z":1,"a":2}}"#;
        let b: Block = serde_json::from_str(s).unwrap();
        assert_eq!(serde_json::to_string(&b).unwrap(), s);
    }

    #[test]
    fn tool_result_omits_false_is_error() {
        let v = serde_json::to_value(Block::tool_result("t1", "ok", false)).unwrap();
        assert_eq!(
            v,
            json!({"type":"tool_result","tool_use_id":"t1","content":"ok"})
        );
    }
}
