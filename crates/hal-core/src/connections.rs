//! Connection tools (MCP servers, `hal eco`) that can change while a session
//! runs. The client keeps them current in the background; the agent takes
//! the new set between turns, never during one.

use crate::agent::Agent;
use crate::events::{AgentEvent, NoticeLevel};
use hal_tools::Tool;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

/// How long a message waits for connections that are still being made.
const WAIT: Duration = Duration::from_secs(10);

/// The connection tools as they are now.
#[derive(Clone, Default)]
pub struct Connected {
    /// Goes up whenever the set was rebuilt.
    pub version: u64,
    pub tools: Vec<Arc<dyn Tool>>,
    /// Tool name → what is behind it (a hash of its settings). "Allow for
    /// this session" ends when this changes.
    pub behind: BTreeMap<String, String>,
    /// What the user can use, in words: `search (docs)`.
    pub names: BTreeSet<String>,
    /// Servers that failed, tools that wait for trust.
    pub notes: Vec<String>,
}

#[async_trait::async_trait]
pub trait Connections: Send + Sync {
    /// Whether something changed that nobody is loading yet. Cheap.
    fn changed(&self) -> bool;
    /// The current set, loading what changed first.
    async fn current(&self) -> Connected;
}

fn list<'a>(names: impl Iterator<Item = &'a String>) -> String {
    names.cloned().collect::<Vec<_>>().join(", ")
}

impl Agent {
    /// Follow these connections; `first` is already in the registry.
    pub fn follow_connections(&mut self, c: Arc<dyn Connections>, first: Connected) {
        self.connections = Some(c);
        self.connected = first;
    }

    /// Take over connection changes. Call between turns.
    pub async fn sync_connections(
        &mut self,
        tx: &UnboundedSender<AgentEvent>,
        cancel: &CancellationToken,
    ) {
        let Some(c) = self.connections.clone() else {
            return;
        };
        let now = tokio::select! {
            r = tokio::time::timeout(WAIT, c.current()) => match r {
                Ok(n) => n,
                // Still connecting: this turn goes on without it.
                Err(_) => return,
            },
            _ = cancel.cancelled() => return,
        };
        if now.version == self.connected.version {
            return;
        }
        let old = std::mem::replace(&mut self.connected, now);
        let now = &self.connected;
        let gone: Vec<&str> = old.tools.iter().map(|t| &*t.spec().def.name).collect();
        self.tools = self.tools.clone().without(&gone).with(now.tools.clone());
        // A name can come back as something else, and what the user allowed
        // was the old one.
        self.policy.grants.retain(|g| {
            old.behind
                .get(&g.tool)
                .is_none_or(|was| now.behind.get(&g.tool) == Some(was))
        });
        let mut say = vec![];
        let new = list(now.names.difference(&old.names));
        if !new.is_empty() {
            say.push((NoticeLevel::Info, format!("HAL can now use: {new}")));
        }
        let lost = list(old.names.difference(&now.names));
        if !lost.is_empty() {
            say.push((NoticeLevel::Info, format!("no longer available: {lost}")));
        }
        for n in now.notes.iter().filter(|n| !old.notes.contains(n)) {
            say.push((NoticeLevel::Warn, n.clone()));
        }
        for (level, text) in say {
            self.notice(tx, level, text);
        }
    }
}
