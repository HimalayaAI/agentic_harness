//! HAL's built-in tools and the registry that renders them for providers.
//!
//! Tool design follows findings/03 "→ HAL tool-calling spec":
//! - one `ToolSpec` per tool with effects, parallel safety, timeout, result cap;
//! - few tools, workflow-shaped, descriptions that say when (not) to use them;
//! - inputs validated against the schema before running;
//! - results capped and overflowed to artifact files with an explicit marker;
//! - errors that tell the model what to do next.

pub mod bash;
pub mod commons;
pub mod fs;
pub mod mcp;
pub mod mcp_auth;
pub mod pdf;
pub mod scope;
pub mod search;
pub mod skills;
pub mod todo;
pub mod verify;
pub mod web;

use async_trait::async_trait;
use hal_proto::{Effects, ToolDef};
use hal_sandbox::SandboxConfig;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub def: ToolDef,
    pub effects: Effects,
    /// Safe to run concurrently with other parallel-safe calls.
    pub parallel_safe: bool,
    pub timeout: Duration,
    /// Inline cap for the result, in estimated tokens.
    pub max_result_tokens: usize,
}

/// What a call will touch, for policy decisions and the approval prompt.
#[derive(Debug, Clone, Default)]
pub struct CallInfo {
    /// One-line human summary, e.g. `bash: cargo test` or `edit src/main.rs`.
    pub summary: String,
    pub paths: Vec<PathBuf>,
    pub command: Option<String>,
    /// The site a web request goes to.
    pub host: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub text: String,
    pub is_error: bool,
}

impl ToolOutput {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
        }
    }
    /// Actionable error: what went wrong plus what to do instead.
    pub fn err(code: &str, msg: impl AsRef<str>, hint: impl AsRef<str>) -> Self {
        let hint = hint.as_ref();
        let text = if hint.is_empty() {
            format!("{code}: {}", msg.as_ref())
        } else {
            format!("{code}: {}\nhint: {hint}", msg.as_ref())
        };
        Self {
            text,
            is_error: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoItem {
    pub content: String,
    pub status: String,
}

/// Per-session state shared by tools.
#[derive(Clone)]
pub struct ToolCtx {
    pub workspace: PathBuf,
    pub artifacts_dir: PathBuf,
    pub sandbox: SandboxConfig,
    /// path -> mtime when last read in full or written by HAL. Edits require a
    /// fresh read so the model never overwrites changes it hasn't seen.
    pub read_state: Arc<Mutex<HashMap<PathBuf, SystemTime>>>,
    pub todos: Arc<Mutex<Vec<TodoItem>>>,
    /// The gateway's Commons, when this session is connected to one.
    pub commons: Option<Arc<dyn commons::CommonsApi>>,
}

impl ToolCtx {
    pub fn new(
        workspace: impl Into<PathBuf>,
        artifacts_dir: impl Into<PathBuf>,
        sandbox: SandboxConfig,
    ) -> Self {
        Self {
            workspace: workspace.into(),
            artifacts_dir: artifacts_dir.into(),
            sandbox,
            read_state: Default::default(),
            todos: Default::default(),
            commons: None,
        }
    }

    /// Resolve a model-supplied path against the workspace, lexically
    /// normalised (no filesystem access, so it works for new files).
    pub fn resolve(&self, p: &str) -> PathBuf {
        // "~/Downloads" means the home directory, not a folder named "~".
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let expanded = match (p.strip_prefix("~/"), &home) {
            (Some(rest), Some(h)) => h.join(rest),
            (None, Some(h)) if p == "~" => h.clone(),
            _ => PathBuf::from(p),
        };
        let raw = expanded.as_path();
        let joined = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            self.workspace.join(raw)
        };
        normalize(&joined)
    }

    /// Inside the workspace after resolving symlinks of the deepest existing ancestor.
    pub fn in_workspace(&self, p: &Path) -> bool {
        let ws = self
            .workspace
            .canonicalize()
            .unwrap_or_else(|_| self.workspace.clone());
        real_path(p).starts_with(&ws)
    }

    pub fn note_seen(&self, p: &Path) {
        if let Ok(m) = std::fs::metadata(p).and_then(|m| m.modified()) {
            self.read_state.lock().unwrap().insert(p.to_path_buf(), m);
        }
    }
}

pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// Canonicalize the deepest existing ancestor, then re-append the rest.
/// Catches symlinks that point out of the workspace.
pub fn real_path(p: &Path) -> PathBuf {
    let mut existing = p.to_path_buf();
    let mut rest = Vec::new();
    while !existing.exists() {
        match (
            existing.file_name().map(|s| s.to_owned()),
            existing.parent(),
        ) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut base = existing.canonicalize().unwrap_or(existing);
    for r in rest.into_iter().rev() {
        base.push(r);
    }
    base
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> &ToolSpec;
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo;
    /// Cheap check run before asking the user: a call that is certain to
    /// fail (stale file, missing path) should fail without a prompt.
    fn precheck(&self, _input: &Value, _ctx: &ToolCtx) -> Option<ToolOutput> {
        None
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput;
}

/// Deterministically ordered tool set. Any change to the definitions costs a
/// prompt cache miss, so it changes only between turns, when a connection did.
#[derive(Clone)]
pub struct Registry {
    tools: Vec<Arc<dyn Tool>>,
}

impl Registry {
    pub fn new(mut tools: Vec<Arc<dyn Tool>>) -> Self {
        tools.sort_by(|a, b| a.spec().def.name.cmp(&b.spec().def.name));
        Self { tools }
    }

    pub fn builtin() -> Self {
        Self::new(vec![
            Arc::new(bash::Bash::new()),
            Arc::new(fs::ReadFile::new()),
            Arc::new(fs::WriteFile::new()),
            Arc::new(fs::EditFile::new()),
            Arc::new(fs::Grep::new()),
            Arc::new(fs::Glob::new()),
            Arc::new(todo::TodoWrite::new()),
        ])
    }

    /// Add tools (e.g. the Commons tools when a gateway is connected).
    pub fn with(mut self, extra: Vec<Arc<dyn Tool>>) -> Self {
        self.tools.extend(extra);
        self.tools
            .sort_by(|a, b| a.spec().def.name.cmp(&b.spec().def.name));
        self
    }

    /// Drop tools by name (what an org role can't use).
    pub fn without(mut self, names: &[&str]) -> Self {
        self.tools
            .retain(|t| !names.contains(&t.spec().def.name.as_str()));
        self
    }

    /// Wrap every tool (a helper's write scope).
    pub fn map(self, f: impl Fn(Arc<dyn Tool>) -> Arc<dyn Tool>) -> Self {
        Self {
            tools: self.tools.into_iter().map(f).collect(),
        }
    }

    /// Only read-only tools (plan mode, read-only helpers).
    pub fn read_only(&self) -> Self {
        Self {
            tools: self
                .tools
                .iter()
                .filter(|t| t.spec().effects == Effects::Read)
                .cloned()
                .collect(),
        }
    }

    pub fn defs(&self) -> Vec<ToolDef> {
        self.tools.iter().map(|t| t.spec().def.clone()).collect()
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.iter().find(|t| t.spec().def.name == name)
    }

    pub fn names(&self) -> Vec<String> {
        self.tools
            .iter()
            .map(|t| t.spec().def.name.clone())
            .collect()
    }
}

/// Validate input against a tool's JSON schema. Returns an error message the
/// model can act on.
pub fn validate(spec: &ToolSpec, input: &Value) -> Result<(), String> {
    let validator = jsonschema::validator_for(&spec.def.input_schema)
        .map_err(|e| format!("bad schema: {e}"))?;
    let errs: Vec<String> = validator
        .iter_errors(input)
        .map(|e| format!("{} at '{}'", e, e.instance_path()))
        .collect();
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("; "))
    }
}

/// Rough token estimate (≈4 chars/token for code and English).
pub fn est_tokens(s: &str) -> usize {
    s.len().div_ceil(4)
}

/// Cap a result to `max_tokens`. Overflow goes to an artifact file and the
/// inline text keeps head (60%) + tail (40%) with an explicit marker.
pub fn cap_output(text: &str, max_tokens: usize, ctx: &ToolCtx, label: &str) -> String {
    if est_tokens(text) <= max_tokens {
        return text.to_owned();
    }
    let budget = max_tokens * 4;
    let head_n = floor_char(text, budget * 6 / 10);
    let tail_start = ceil_char(text, text.len().saturating_sub(budget * 4 / 10));
    let id = format!(
        "{label}-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let path = ctx.artifacts_dir.join(format!("{id}.txt"));
    // Copies of the user's files: git and searches must not count them as
    // files of the repo.
    let ignore = ctx.artifacts_dir.join(".gitignore");
    let saved = std::fs::create_dir_all(&ctx.artifacts_dir)
        .and_then(|_| {
            if ignore.exists() {
                return Ok(());
            }
            std::fs::write(&ignore, "*\n")
        })
        .and_then(|_| std::fs::write(&path, text))
        .is_ok();
    let lines = text.lines().count();
    let where_ = if saved {
        format!(
            "full output ({lines} lines) saved to {}; use read_file with offset/limit or grep on it",
            path.display()
        )
    } else {
        "full output could not be saved".into()
    };
    format!(
        "{}\n\n[... truncated ~{} tokens; {where_} ...]\n\n{}",
        &text[..head_n],
        est_tokens(text) - max_tokens,
        &text[tail_start..]
    )
}

fn floor_char(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}
fn ceil_char(s: &str, mut i: usize) -> usize {
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

pub(crate) fn str_arg<'a>(input: &'a Value, k: &str) -> Option<&'a str> {
    input.get(k).and_then(Value::as_str)
}

#[cfg(test)]
pub(crate) fn test_ctx() -> (tempfile::TempDir, ToolCtx) {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().canonicalize().unwrap();
    let ctx = ToolCtx::new(&ws, ws.join(".hal/out"), SandboxConfig::disabled(&ws));
    (dir, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_sorted_and_frozen() {
        let r = Registry::builtin();
        let names = r.names();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        assert!(
            r.read_only()
                .names()
                .iter()
                .all(|n| ["glob", "grep", "read_file", "todo_write"].contains(&n.as_str()))
        );
    }

    #[test]
    fn resolve_blocks_escapes() {
        let (_d, ctx) = test_ctx();
        let p = ctx.resolve("../../etc/passwd");
        assert!(!ctx.in_workspace(&p));
        assert!(ctx.in_workspace(&ctx.resolve("src/new.rs")));
        if let Some(h) = std::env::var_os("HOME") {
            let p = ctx.resolve("~/Downloads/x.md");
            assert_eq!(p, PathBuf::from(h).join("Downloads/x.md"));
            assert!(!ctx.in_workspace(&p), "~ is the home directory, outside");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", ctx.workspace.join("link")).unwrap();
            assert!(!ctx.in_workspace(&ctx.resolve("link/passwd")));
        }
    }

    #[test]
    fn cap_output_overflows_to_artifact() {
        let (_d, ctx) = test_ctx();
        let big: String = (0..5000).map(|i| format!("line {i}\n")).collect();
        let out = cap_output(&big, 100, &ctx, "t");
        assert!(out.len() < 1000);
        assert!(out.contains("truncated"));
        assert!(out.starts_with("line 0"));
        assert!(out.trim_end().ends_with("line 4999"));
        let ignore = std::fs::read_to_string(ctx.artifacts_dir.join(".gitignore"));
        assert_eq!(ignore.unwrap(), "*\n");
        assert_eq!(std::fs::read_dir(&ctx.artifacts_dir).unwrap().count(), 2);
    }

    #[test]
    fn validation_reports_actionable_errors() {
        let r = Registry::builtin();
        let spec = r.get("read_file").unwrap().spec();
        assert!(validate(spec, &serde_json::json!({"path":"a"})).is_ok());
        let e = validate(spec, &serde_json::json!({"offset":1})).unwrap_err();
        assert!(e.contains("path"), "{e}");
    }
}
