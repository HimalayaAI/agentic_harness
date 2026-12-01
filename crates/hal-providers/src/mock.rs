//! Scripted provider for tests and offline evals. Returns queued turns in
//! order and records every request it receives.

use crate::{DeltaSink, ErrorKind, ModelRequest, Provider, ProviderError, ProviderKind};
use async_trait::async_trait;
use hal_proto::{AssistantTurn, Block, KnownBlock, Message, Role, StopReason, StreamDelta, Usage};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Mutex;

pub struct Scripted {
    turns: Mutex<VecDeque<Result<AssistantTurn, ProviderError>>>,
    pub requests: Mutex<Vec<ModelRequest>>,
    kind: ProviderKind,
}

impl Scripted {
    pub fn new(turns: Vec<AssistantTurn>) -> Self {
        Self {
            turns: Mutex::new(turns.into_iter().map(Ok).collect()),
            requests: Mutex::new(vec![]),
            kind: ProviderKind::Anthropic,
        }
    }
    pub fn with_kind(mut self, kind: ProviderKind) -> Self {
        self.kind = kind;
        self
    }
    pub fn push_err(&self, e: ProviderError) {
        self.turns.lock().unwrap().push_back(Err(e));
    }
}

/// Build an assistant turn from text and (name, input) tool calls.
pub fn turn(text: &str, calls: &[(&str, Value)]) -> AssistantTurn {
    let mut content = Vec::new();
    if !text.is_empty() {
        content.push(Block::text(text));
    }
    for (i, (name, input)) in calls.iter().enumerate() {
        content.push(Block::Known(KnownBlock::ToolUse {
            id: format!("toolu_{i}_{name}"),
            name: name.to_string(),
            input: input.clone(),
        }));
    }
    AssistantTurn {
        stop_reason: if calls.is_empty() {
            StopReason::EndTurn
        } else {
            StopReason::ToolUse
        },
        message: Message {
            role: Role::Assistant,
            content,
        },
        usage: Usage {
            input_tokens: 100,
            output_tokens: 20,
            ..Default::default()
        },
        model: "claude-opus-5-5".into(),
        refusal_category: None,
    }
}

#[async_trait]
impl Provider for Scripted {
    fn kind(&self) -> ProviderKind {
        self.kind
    }
    fn label(&self) -> String {
        "scripted".into()
    }
    async fn send(
        &self,
        req: &ModelRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<AssistantTurn, ProviderError> {
        self.requests.lock().unwrap().push(req.clone());
        let next = self.turns.lock().unwrap().pop_front();
        match next {
            Some(Ok(t)) => {
                let text = t.message.text();
                if !text.is_empty() {
                    on_delta(StreamDelta::Text { text });
                }
                Ok(t)
            }
            Some(Err(e)) => Err(e),
            None => Err(ProviderError::new(
                ErrorKind::InvalidRequest,
                "script exhausted",
            )),
        }
    }
}
