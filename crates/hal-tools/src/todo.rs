//! Todo list: an attention anchor for multi-step work (findings/04 §6.9 #9).
//! The core re-injects the current list near the tail of context.

use crate::{CallInfo, TodoItem, Tool, ToolCtx, ToolOutput, ToolSpec};
use async_trait::async_trait;
use hal_proto::{Effects, ToolDef};
use serde_json::{Value, json};
use std::time::Duration;

pub struct TodoWrite(ToolSpec);

impl TodoWrite {
    pub fn new() -> Self {
        Self(ToolSpec {
            def: ToolDef {
                name: "todo_write".into(),
                description: "Replace the task's todo list. Use it for work with 3+ steps: write the plan \
                    first, keep exactly one item in_progress, and mark items completed as soon as they are \
                    done and verified. Skip it for simple one-step requests."
                    .into(),
                input_schema: json!({"type":"object","additionalProperties":false,"required":["todos"],"properties":{
                    "todos":{"type":"array","items":{"type":"object","additionalProperties":false,
                        "required":["content","status"],"properties":{
                            "content":{"type":"string","minLength":1},
                            "status":{"type":"string","enum":["pending","in_progress","completed"]}}}}}}),
            },
            effects: Effects::Read,
            parallel_safe: false,
            timeout: Duration::from_secs(5),
            max_result_tokens: 2_000,
        })
    }
}

impl Default for TodoWrite {
    fn default() -> Self {
        Self::new()
    }
}

pub fn render(items: &[TodoItem]) -> String {
    if items.is_empty() {
        return "(no todos)".into();
    }
    items
        .iter()
        .map(|t| {
            let mark = match t.status.as_str() {
                "completed" => "[x]",
                "in_progress" => "[>]",
                _ => "[ ]",
            };
            format!("{mark} {}", t.content)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[async_trait]
impl Tool for TodoWrite {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn describe(&self, input: &Value, _ctx: &ToolCtx) -> CallInfo {
        let n = input["todos"].as_array().map_or(0, |a| a.len());
        CallInfo {
            summary: format!("update todos ({n})"),
            ..Default::default()
        }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let items: Vec<TodoItem> = input["todos"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| TodoItem {
                content: t["content"].as_str().unwrap_or("").into(),
                status: t["status"].as_str().unwrap_or("pending").into(),
            })
            .collect();
        let in_progress = items.iter().filter(|t| t.status == "in_progress").count();
        let rendered = render(&items);
        *ctx.todos.lock().unwrap() = items;
        let note = if in_progress > 1 {
            "\nnote: keep exactly one item in_progress"
        } else {
            ""
        };
        ToolOutput::ok(format!("{rendered}{note}"))
    }
}
