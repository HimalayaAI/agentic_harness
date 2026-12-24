//! Events the agent emits to whatever client is attached (TUI, headless
//! printer, eval runner). Approvals carry a reply channel so the loop can
//! wait for a human without knowing who the human is.

use hal_policy::Grant;
use hal_proto::{StreamDelta, Usage};
use hal_tools::TodoItem;
use tokio::sync::oneshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Once,
    /// Allow calls matching the suggested grant for the rest of the session.
    Session,
    Deny {
        note: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    Done,
    Interrupted,
    Refusal,
    MaxIterations,
    BudgetExhausted,
    Error,
    /// Unattended and blocked on information only a person can give; the
    /// detail carries the question (the case study's "clarify" outcome).
    NeedsInput,
    /// Guest sessions end after 3 denials in a row or 20 in total
    /// (findings/00 §9); the session takes no more turns.
    DenialLimit,
}

#[derive(Debug)]
pub enum AgentEvent {
    Delta(StreamDelta),
    /// The model finished one response (text may follow tool calls).
    AssistantDone {
        text: String,
    },
    ToolStarted {
        id: String,
        name: String,
        summary: String,
    },
    ApprovalNeeded {
        id: String,
        summary: String,
        reason: String,
        detail: String,
        grant: Grant,
        reply: oneshot::Sender<ApprovalAnswer>,
    },
    ToolFinished {
        id: String,
        name: String,
        is_error: bool,
        preview: String,
        ms: u64,
    },
    Usage {
        model: String,
        usage: Usage,
        cost_usd: f64,
        session_cost_usd: f64,
        context_tokens: u64,
    },
    Todos(Vec<TodoItem>),
    /// Something the user should know: retries, loops, sandbox, escalation.
    Notice {
        level: NoticeLevel,
        text: String,
    },
    /// Local model is struggling; suggest moving this task to Claude
    /// (no Claude lane is configured, or nobody can answer).
    EscalationSuggested {
        reason: String,
    },
    /// Ask before moving this task to Claude (findings/00 §6.4): the reason,
    /// the cost, and what data would leave the machine.
    EscalationNeeded {
        offer: crate::routing::EscalationOffer,
        reply: oneshot::Sender<crate::routing::EscalationAnswer>,
    },
    /// The task now runs on another lane.
    LaneChanged {
        lane: crate::routing::Lane,
        model: String,
        reason: String,
    },
    /// The main agent handed parts of the task to helpers that run at the
    /// same time (the `delegate` tool, `/batch`). `id` is the tool call's.
    HelpersStarted {
        id: String,
        helpers: Vec<HelperInfo>,
        /// How many run at once; the rest wait their turn.
        parallel: usize,
        /// Stops one helper while the others go on.
        stops: crate::delegate::HelperStops,
    },
    /// A helper started a tool call (`steps` so far, the call's summary).
    HelperProgress {
        id: String,
        index: usize,
        steps: u32,
        tool: String,
        activity: String,
    },
    /// A helper's model answered: its totals so far. `session_cost_usd`
    /// already includes every helper; the main agent's next `Usage` carries
    /// the same total on.
    HelperUsage {
        id: String,
        index: usize,
        /// Its model, when it isn't the main one.
        model: Option<String>,
        cost_usd: f64,
        tokens: u64,
        session_cost_usd: f64,
    },
    HelpersFinished {
        id: String,
        results: Vec<HelperResult>,
        ms: u64,
    },
    TurnEnded {
        reason: EndReason,
        detail: Option<String>,
        /// What actually happened, recorded by HAL rather than the model.
        facts: TurnFacts,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperInfo {
    pub label: String,
    /// The first line of its brief.
    pub task: String,
    /// The files it may change; empty for a read-only helper.
    pub files: Vec<String>,
    /// Its model, when it isn't the main one.
    pub model: Option<String>,
    /// It starts once an earlier helper is done (one at a time on Ollama).
    pub waits: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HelperResult {
    pub label: String,
    pub reason: EndReason,
    pub steps: u32,
    pub changed: Vec<String>,
    pub cost_usd: f64,
    pub tokens: u64,
    /// Its model, when it wasn't the main one.
    pub model: Option<String>,
    /// The user stopped this one.
    pub stopped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
    Info,
    Warn,
    Error,
}

/// The deterministic record of a turn, shown beside the model's own summary
/// so a claim like "tests pass" can be checked against what ran.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TurnFacts {
    /// Files changed with write_file / edit_file, workspace-relative, in order.
    pub changed: Vec<String>,
    /// Shell commands that actually ran (not declined or blocked).
    pub commands: u32,
    /// The last command run after the last file change.
    pub last_check: Option<Check>,
    pub tool_errors: u32,
    /// Code changed, and nothing ran after the last change or the last check failed.
    pub unverified: bool,
    /// Lines added/removed per changed file since the last commit (git
    /// workspaces only). New files count all their lines as added.
    #[serde(default)]
    pub diffstat: Vec<FileStat>,
    /// Checks (HAL's own, tests, builds) that passed on the files as they
    /// ended up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passed: Vec<String>,
    /// Those of them that had failed on this turn's changes before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileStat {
    pub path: String,
    pub added: u64,
    pub removed: u64,
    pub new: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Check {
    pub command: String,
    pub ok: bool,
    /// The result's status line, e.g. `[exit=1 ms=166 sandboxed]`.
    pub status: String,
}

impl TurnFacts {
    /// One line for humans, or None when the turn touched nothing.
    pub fn summary(&self) -> Option<String> {
        if self.changed.is_empty() && self.commands == 0 {
            return None;
        }
        let mut parts = Vec::new();
        if !self.changed.is_empty() {
            let shown: Vec<&str> = self.changed.iter().take(4).map(String::as_str).collect();
            let more = self.changed.len().saturating_sub(4);
            parts.push(if more > 0 {
                format!("changed {} +{more} more", shown.join(", "))
            } else {
                format!("changed {}", shown.join(", "))
            });
        }
        if self.commands > 0 {
            parts.push(format!(
                "{} command{}",
                self.commands,
                if self.commands == 1 { "" } else { "s" }
            ));
        }
        if let Some(c) = &self.last_check {
            let cmd: String = c.command.chars().take(60).collect();
            parts.push(if c.ok {
                format!("last check ok: {cmd}")
            } else {
                format!("last check FAILED: {cmd} {}", c.status)
            });
        } else if self.unverified {
            parts.push("not verified: nothing ran after the last change".into());
        }
        Some(parts.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_summary_reports_what_ran() {
        assert_eq!(TurnFacts::default().summary(), None);
        let f = TurnFacts {
            changed: vec!["stats.py".into()],
            commands: 2,
            last_check: Some(Check {
                command: "python3 -m unittest".into(),
                ok: false,
                status: "[exit=1 ms=5]".into(),
            }),
            tool_errors: 1,
            unverified: true,
            ..Default::default()
        };
        assert_eq!(
            f.summary().unwrap(),
            "changed stats.py · 2 commands · last check FAILED: python3 -m unittest [exit=1 ms=5]"
        );
        let f = TurnFacts {
            changed: vec!["a.py".into()],
            unverified: true,
            ..Default::default()
        };
        assert!(
            f.summary()
                .unwrap()
                .ends_with("not verified: nothing ran after the last change")
        );
    }
}
