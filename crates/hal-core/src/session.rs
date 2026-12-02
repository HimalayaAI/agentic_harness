//! Append-only session log (findings/00 §2, 04 §6.1).
//!
//! One JSONL file per session. Every user message, assistant message, tool
//! execution and usage record is appended before the loop moves on, so a
//! crash loses at most the in-flight model call. The transcript can be rebuilt
//! from the log alone, which gives resume (and later fork, rewind, sync).

use anyhow::{Context, Result};
use hal_proto::{Message, Usage};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Record {
    Meta {
        session_id: String,
        workspace: String,
        model: String,
        provider: String,
        created: String,
        hal_version: String,
    },
    Message {
        message: Message,
    },
    Usage {
        model: String,
        usage: Usage,
        cost_usd: f64,
    },
    ToolExec {
        id: String,
        name: String,
        ms: u64,
        is_error: bool,
        result_tokens: usize,
        decision: String,
    },
    Note {
        level: String,
        text: String,
    },
    /// A routing decision (findings/00 §6.7): the training signal for the
    /// self-improving loop. `reset` marks a handoff: the conversation
    /// restarts from the brief that follows.
    /// How a turn ended, with HAL's own record of what happened: the
    /// self-improving loop's outcome signal (findings/00 §8).
    Outcome {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        facts: crate::events::TurnFacts,
        lane: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        engine: String,
    },
    Route {
        class: String,
        lane: String,
        model: String,
        decision: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trigger: Option<String>,
        #[serde(default)]
        reset: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Line {
    ts: String,
    #[serde(flatten)]
    rec: Record,
}

pub struct SessionLog {
    pub id: String,
    pub path: PathBuf,
    file: File,
}

impl SessionLog {
    pub fn sessions_dir(workspace: &Path) -> PathBuf {
        let base = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("hal")
            .join("sessions");
        base.join(workspace_key(workspace))
    }

    pub fn create(dir: &Path, meta: Record) -> Result<Self> {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let id = format!(
            "{}-{}",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            &uuid::Uuid::new_v4().simple().to_string()[..6]
        );
        let path = dir.join(format!("{id}.jsonl"));
        let file = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)?;
        let mut s = Self { id, path, file };
        let meta = match meta {
            Record::Meta {
                workspace,
                model,
                provider,
                created,
                hal_version,
                ..
            } => Record::Meta {
                session_id: s.id.clone(),
                workspace,
                model,
                provider,
                created,
                hal_version,
            },
            other => other,
        };
        s.append(meta)?;
        Ok(s)
    }

    /// Reopen an existing session for appending and return its transcript.
    pub fn open(path: &Path) -> Result<(Self, Vec<Message>)> {
        let messages = Self::read_messages(path)?;
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .to_owned();
        let file = OpenOptions::new().append(true).open(path)?;
        Ok((
            Self {
                id,
                path: path.to_owned(),
                file,
            },
            messages,
        ))
    }

    pub fn append(&mut self, rec: Record) -> Result<()> {
        let line = Line {
            ts: chrono::Utc::now().to_rfc3339(),
            rec,
        };
        let mut s = serde_json::to_string(&line)?;
        s.push('\n');
        self.file.write_all(s.as_bytes())?;
        self.file.flush()?;
        Ok(())
    }

    pub fn read_messages(path: &Path) -> Result<Vec<Message>> {
        let f = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut out = Vec::new();
        for line in BufReader::new(f).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            // A torn last line after a crash is skipped, not fatal.
            match serde_json::from_str::<Line>(&line) {
                Ok(Line {
                    rec: Record::Message { message },
                    ..
                }) => out.push(message),
                // A handoff to another lane: the conversation restarts.
                Ok(Line {
                    rec: Record::Route { reset: true, .. },
                    ..
                }) => out.clear(),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Most recent session file for a workspace.
    pub fn latest(workspace: &Path) -> Option<PathBuf> {
        let dir = Self::sessions_dir(workspace);
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
            .collect();
        files.sort();
        files.pop()
    }
}

/// Stable directory name for a workspace: readable tail + short hash.
fn workspace_key(workspace: &Path) -> String {
    use sha2::{Digest, Sha256};
    let canon = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let hash = Sha256::digest(canon.to_string_lossy().as_bytes());
    let tail = canon
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "root".into());
    let tail: String = tail
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    format!("{tail}-{}", hex(&hash[..4]))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Make a transcript valid to send: every `tool_use` in the final assistant
/// message must be answered. After a crash mid-tools, answer the dangling
/// calls as interrupted instead of re-running them.
pub fn repair_dangling(messages: &mut Vec<Message>) {
    use hal_proto::{Block, Role};
    let Some(last) = messages.last() else { return };
    if last.role != Role::Assistant {
        return;
    }
    let calls = last.tool_calls();
    if calls.is_empty() {
        return;
    }
    messages.push(Message {
        role: Role::User,
        content: calls
            .into_iter()
            .map(|c| {
                Block::tool_result(
                    c.id,
                    "INTERRUPTED: the session stopped before this ran; it was not executed.",
                    true,
                )
            })
            .collect(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal_proto::{Block, KnownBlock, Role};
    use serde_json::json;

    #[test]
    fn round_trips_and_survives_torn_line() {
        let dir = tempfile::tempdir().unwrap();
        let meta = Record::Meta {
            session_id: String::new(),
            workspace: "/w".into(),
            model: "m".into(),
            provider: "p".into(),
            created: "now".into(),
            hal_version: "0".into(),
        };
        let mut log = SessionLog::create(dir.path(), meta).unwrap();
        log.append(Record::Message {
            message: Message::user_text("hi"),
        })
        .unwrap();
        log.append(Record::Message {
            message: Message {
                role: Role::Assistant,
                content: vec![Block::Known(KnownBlock::ToolUse {
                    id: "t".into(),
                    name: "bash".into(),
                    input: json!({"command":"ls"}),
                })],
            },
        })
        .unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&log.path)
            .unwrap()
            .write_all(b"{\"ts\":\"x\",\"type\":\"mess")
            .unwrap();
        let (_, mut msgs) = SessionLog::open(&log.path).unwrap();
        assert_eq!(msgs.len(), 2);
        repair_dangling(&mut msgs);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[2].role, Role::User);
    }
}
