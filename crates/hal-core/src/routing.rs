//! Hybrid routing, local ↔ Claude (findings/00 §6).
//!
//! Deterministic and visible: a request is classified by fixed rules, the
//! class picks a lane, and a local lane that struggles proposes moving the
//! task to Claude with the reason, the cost and what data would leave the
//! machine. Nothing here guesses with a model; the self-improving loop (§8)
//! is what earns local models more work over time.

use hal_proto::{Block, KnownBlock, Message, Role};
use hal_providers::Provider;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Task classes (§6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskClass {
    /// Commit message, explain a snippet, summarize, format, title.
    Trivial,
    /// Scoped multi-step work.
    Routine,
    /// Multi-file refactors, unknown failures, security work.
    Hard,
    /// Indexing, docs across a codebase, evals.
    Bulk,
}

impl TaskClass {
    pub fn label(self) -> &'static str {
        match self {
            TaskClass::Trivial => "trivial",
            TaskClass::Routine => "routine",
            TaskClass::Hard => "hard",
            TaskClass::Bulk => "bulk",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lane {
    Local,
    Claude,
}

/// Classify a request by fixed rules. Returns the class and the rule that
/// decided it (shown to the user and logged).
pub fn classify(input: &str) -> (TaskClass, &'static str) {
    let s = input.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    if has(&[
        "security",
        "vulnerab",
        "exploit",
        "cve-",
        "threat model",
        "auth bypass",
    ]) {
        return (TaskClass::Hard, "security work");
    }
    if has(&[
        "refactor",
        "across the codebase",
        "across all",
        "every file",
        "all files",
        "multi-file",
        "migrate",
        "rewrite",
        "redesign",
        "architecture",
    ]) {
        return (TaskClass::Hard, "multi-file change");
    }
    if has(&[
        "flaky",
        "intermittent",
        "race condition",
        "deadlock",
        "memory leak",
        "segfault",
        "heisenbug",
        "no idea why",
        "can't figure out",
    ]) {
        return (TaskClass::Hard, "unknown failure");
    }
    if has(&[
        "index the",
        "document every",
        "docs for every",
        "for each file",
        "run the eval",
        "batch",
    ]) {
        return (TaskClass::Bulk, "bulk work");
    }
    let short = s.split_whitespace().count() <= 25;
    if short
        && has(&[
            "commit message",
            "explain",
            "what does",
            "summarize",
            "summarise",
            "title for",
            "format ",
            "typo",
            "rename ",
            "translate",
        ])
    {
        return (TaskClass::Trivial, "small, read-mostly request");
    }
    (TaskClass::Routine, "scoped task")
}

/// Which lane a class goes to by default (§6.1). `routine_local` is the
/// self-tuning switch: set once local holds ≥ 80% on routine tasks (§8).
pub fn lane_for(class: TaskClass, routine_local: bool) -> Lane {
    match class {
        TaskClass::Trivial | TaskClass::Bulk => Lane::Local,
        TaskClass::Routine if routine_local => Lane::Local,
        TaskClass::Routine | TaskClass::Hard => Lane::Claude,
    }
}

/// Why the local lane wants to hand a task to Claude (§6.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    /// The request is classed hard (asked before the first local step).
    HardTask(&'static str),
    MalformedCalls(u32),
    SameTestFailed(String),
    Loop(String),
    ContextOverflow {
        need: u64,
        window: u64,
    },
    /// `/claude`.
    UserAsked,
}

impl Trigger {
    pub fn reason(&self) -> String {
        match self {
            Trigger::HardTask(why) => format!("this looks like a hard task ({why})"),
            Trigger::MalformedCalls(n) => {
                format!("the local model made {n} malformed tool calls in a row")
            }
            Trigger::SameTestFailed(c) => format!("the same check failed twice: {c}"),
            Trigger::Loop(tool) => format!("the local model is looping ({tool} repeated 3×)"),
            Trigger::ContextOverflow { need, window } => format!(
                "the task needs ~{}K tokens of context; the local window is {}K",
                need / 1000,
                window / 1000
            ),
            Trigger::UserAsked => "you asked for Claude".into(),
        }
    }

    /// Short tag for the session log.
    pub fn tag(&self) -> &'static str {
        match self {
            Trigger::HardTask(_) => "hard_task",
            Trigger::MalformedCalls(_) => "malformed_calls",
            Trigger::SameTestFailed(_) => "same_test_failed",
            Trigger::Loop(_) => "loop",
            Trigger::ContextOverflow { .. } => "context_overflow",
            Trigger::UserAsked => "user_asked",
        }
    }
}

/// The user's answer to "route up to Claude?" (§6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscalationAnswer {
    /// This task goes to Claude, until it's done.
    Once,
    /// This task, and later triggers this session without asking.
    Session,
    /// Stay local.
    Keep,
    /// Stay local, and never offer Claude for this repository again.
    NeverHere,
}

/// What the escalation prompt shows.
#[derive(Debug, Clone, PartialEq)]
pub struct EscalationOffer {
    pub reason: String,
    pub from_model: String,
    pub to_model: String,
    pub effort: Option<String>,
    /// Estimated cost of the handoff and the rest of the task.
    pub est_usd: f64,
    /// What leaves the machine, one item per line.
    pub leaves: Vec<String>,
    /// Remaining session budget, if one is set.
    pub budget_left: Option<f64>,
}

/// The Claude lane an agent can escalate to.
#[derive(Clone)]
pub struct ClaudeLane {
    pub provider: Arc<dyn Provider>,
    pub model: String,
    pub effort: Option<String>,
}

/// Routing settings for one agent.
#[derive(Clone)]
pub struct RouteCfg {
    pub claude: ClaudeLane,
    /// Follow the class table on its own (true), or ask before routing a
    /// request to Claude (false, the default when the user chose local).
    pub auto: bool,
    /// Routine tasks stay local (the §8 self-tuning switch).
    pub routine_local: bool,
}

/// A compact brief for a fresh Claude lane (§6.5): the goal, what was found,
/// what was tried and failed, and the files involved. Never the raw local
/// transcript.
pub fn handoff_brief(goal: &str, messages: &[Message], todos: &str) -> String {
    let mut files: Vec<String> = vec![];
    let mut failed: Vec<String> = vec![];
    let mut findings = String::new();
    let mut names: std::collections::HashMap<String, (String, String)> = Default::default();
    for m in messages {
        for b in &m.content {
            match b {
                Block::Known(KnownBlock::ToolUse { id, name, input }) => {
                    let arg = input
                        .get("path")
                        .or_else(|| input.get("command"))
                        .or_else(|| input.get("pattern"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if let Some(p) = input.get("path").and_then(|v| v.as_str())
                        && !files.iter().any(|f| f == p)
                    {
                        files.push(p.to_string());
                    }
                    names.insert(id.clone(), (name.clone(), arg));
                }
                Block::Known(KnownBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                    ..
                }) => {
                    let failed_run =
                        *is_error || content.contains("[exit=") && !content.contains("[exit=0");
                    if failed_run && let Some((n, a)) = names.get(tool_use_id) {
                        let first = content.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                        failed.push(format!("{n} {} → {}", clip(a, 80), clip(first, 120)));
                    }
                }
                Block::Known(KnownBlock::Text { text, .. })
                    if m.role == Role::Assistant && !text.trim().is_empty() =>
                {
                    findings = text.trim().to_string();
                }
                _ => {}
            }
        }
    }
    let mut out = format!(
        "<handoff from=\"local model\">\nA local model started this task and HAL moved it to you.\n\nGoal (the user's words):\n{}\n",
        clip(goal, 2000)
    );
    if !findings.is_empty() {
        out.push_str(&format!(
            "\nThe local model's last notes (unverified, may be wrong):\n{}\n",
            clip(&findings, 1200)
        ));
    }
    if !failed.is_empty() {
        out.push_str("\nAttempts that failed:\n");
        for f in failed.iter().rev().take(8).rev() {
            out.push_str(&format!("- {f}\n"));
        }
    }
    if !files.is_empty() {
        out.push_str(
            "\nFiles it touched or read (read them yourself; their current state is on disk):\n",
        );
        for f in files.iter().take(20) {
            out.push_str(&format!("- {f}\n"));
        }
    }
    if !todos.trim().is_empty() {
        out.push_str(&format!("\nIts todo list:\n{todos}\n"));
    }
    out.push_str("\nStart from the files on disk, not from these notes. Finish the goal and verify it.\n</handoff>");
    out
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// What a handoff sends to Claude, for the prompt (§6.4: "what data leaves
/// the machine").
pub fn data_leaving(brief: &str, files: usize) -> Vec<String> {
    let mut v = vec![format!(
        "a ~{}-token brief: your request, the local model's notes and failed attempts",
        brief.len() / 4 + 1
    )];
    if files > 0 {
        v.push(format!(
            "the contents of files Claude reads from here on ({files} named in the brief)"
        ));
    } else {
        v.push("the contents of files Claude reads from here on".into());
    }
    v.push("command output from the sandbox, as tools run".into());
    v
}

// ------------------------------------------------- "never for this repo"

fn never_file() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("hal").join("routing").join("never.txt"))
}

/// The user said "never route this repository to Claude".
pub fn never_here(workspace: &Path) -> bool {
    let key = workspace.display().to_string();
    never_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .is_some_and(|s| s.lines().any(|l| l == key))
}

/// Remember "never for this repo". Kept in the user's data dir, not in the
/// repo, so a cloned repository can't set or clear it.
pub fn set_never_here(workspace: &Path) -> std::io::Result<()> {
    let Some(f) = never_file() else {
        return Ok(());
    };
    if never_here(workspace) {
        return Ok(());
    }
    std::fs::create_dir_all(f.parent().unwrap())?;
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(f)?;
    writeln!(file, "{}", workspace.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_follow_the_table() {
        assert_eq!(
            classify("write a commit message for this").0,
            TaskClass::Trivial
        );
        assert_eq!(
            classify("explain what fertility() does").0,
            TaskClass::Trivial
        );
        assert_eq!(
            classify("refactor the tokenizer into its own crate").0,
            TaskClass::Hard
        );
        assert_eq!(
            classify("audit the login for security holes").0,
            TaskClass::Hard
        );
        assert_eq!(
            classify("the test is flaky, find out why").0,
            TaskClass::Hard
        );
        assert_eq!(
            classify("add a --json flag to the eval command").0,
            TaskClass::Routine
        );
        assert_eq!(
            classify("document every public function").0,
            TaskClass::Bulk
        );
        // Long requests that merely mention "explain" are not trivial.
        let long = "explain and then fix ".repeat(10);
        assert_eq!(classify(&long).0, TaskClass::Routine);
    }

    #[test]
    fn lanes_follow_the_table() {
        assert_eq!(lane_for(TaskClass::Trivial, false), Lane::Local);
        assert_eq!(lane_for(TaskClass::Routine, false), Lane::Claude);
        assert_eq!(lane_for(TaskClass::Routine, true), Lane::Local);
        assert_eq!(lane_for(TaskClass::Hard, true), Lane::Claude);
        assert_eq!(lane_for(TaskClass::Bulk, false), Lane::Local);
    }

    #[test]
    fn brief_has_goal_failures_and_files_not_the_transcript() {
        let msgs = vec![
            Message {
                role: Role::Assistant,
                content: vec![
                    Block::text("Looking at the tokenizer."),
                    Block::Known(KnownBlock::ToolUse {
                        id: "t1".into(),
                        name: "bash".into(),
                        input: serde_json::json!({"command": "pytest -q"}),
                    }),
                    Block::Known(KnownBlock::ToolUse {
                        id: "t2".into(),
                        name: "read_file".into(),
                        input: serde_json::json!({"path": "src/tok.py"}),
                    }),
                ],
            },
            Message {
                role: Role::User,
                content: vec![
                    Block::tool_result("t1", "[exit=1 ms=20]\nFAILED test_tok.py::test_ne", false),
                    Block::tool_result("t2", "SECRET-LOOKING FILE BODY", false),
                ],
            },
        ];
        let b = handoff_brief("fix the Nepali tokenizer test", &msgs, "");
        assert!(b.contains("fix the Nepali tokenizer test"));
        assert!(b.contains("bash pytest -q → [exit=1"));
        assert!(b.contains("- src/tok.py"));
        assert!(b.contains("Looking at the tokenizer."));
        assert!(
            !b.contains("SECRET-LOOKING"),
            "file bodies don't travel in the brief"
        );
    }

    #[test]
    fn triggers_explain_themselves() {
        assert!(Trigger::MalformedCalls(2).reason().contains("2 malformed"));
        let t = Trigger::ContextOverflow {
            need: 40_000,
            window: 13_000,
        };
        assert!(t.reason().contains("~40K") && t.reason().contains("13K"));
    }
}
