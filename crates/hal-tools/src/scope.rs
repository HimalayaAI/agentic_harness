//! Write scopes for helper agents. When the main agent splits a task across
//! helpers that run at the same time, each helper that changes files owns a
//! set of paths, and no two helpers' sets overlap, so they can never edit the
//! same file under each other.

use crate::{CallInfo, Tool, ToolCtx, ToolOutput, ToolSpec, real_path};
use async_trait::async_trait;
use globset::{Glob, GlobSet, GlobSetBuilder};
use hal_proto::Effects;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Scope {
    set: GlobSet,
    patterns: Vec<String>,
}

/// `[` is always literal: `app/[slug]/page.tsx` is a common real path, and
/// a character class is not something a task list needs.
fn is_glob(p: &str) -> bool {
    p.contains(['*', '?', '{'])
}

fn glob(p: &str) -> Result<Glob, String> {
    let mut lit = String::with_capacity(p.len());
    for c in p.chars() {
        match c {
            '[' => lit.push_str("[[]"),
            ']' => lit.push_str("[]]"),
            c => lit.push(c),
        }
    }
    Glob::new(&lit).map_err(|e| format!("'{p}': {e}"))
}

/// Everything before the first wildcard, exactly as written
/// (`src/parse*.rs` gives `src/parse`).
fn prefix(p: &str) -> &str {
    &p[..p.find(['*', '?', '{']).unwrap_or(p.len())]
}

fn clean(p: &str) -> String {
    let p = p.trim();
    // The workspace itself.
    if matches!(p, "." | "./") {
        return "**".into();
    }
    p.trim_start_matches("./").trim_end_matches('/').to_string()
}

impl Scope {
    /// Paths or globs, workspace-relative. A plain path also covers
    /// everything under it, so `src/parser` means the whole directory.
    pub fn new(patterns: &[String]) -> Result<Self, String> {
        let patterns: Vec<String> = patterns
            .iter()
            .map(|p| clean(p))
            .filter(|p| !p.is_empty())
            .collect();
        if patterns.is_empty() {
            return Err("no files given".into());
        }
        let mut b = GlobSetBuilder::new();
        for p in &patterns {
            if p.starts_with('/') || p.split('/').any(|s| s == "..") {
                return Err(format!(
                    "'{p}' is outside the workspace: use workspace-relative paths"
                ));
            }
            b.add(glob(p)?);
            if !is_glob(p) {
                b.add(glob(&format!("{p}/**"))?);
            }
        }
        Ok(Self {
            set: b.build().map_err(|e| e.to_string())?,
            patterns,
        })
    }

    pub fn allows(&self, rel: &str) -> bool {
        self.set.is_match(rel.trim_start_matches("./"))
    }

    /// Whole files and directories in this scope that exist: what a
    /// helper's sandboxed commands may write. Other globs can't be mounted,
    /// so those files change through the edit tools only.
    pub fn writable_paths(&self, ws: &Path) -> Vec<PathBuf> {
        let root = ws.canonicalize().unwrap_or_else(|_| ws.to_path_buf());
        self.patterns
            .iter()
            .filter_map(|p| {
                let plain = match p.as_str() {
                    "**" => "",
                    p => p.strip_suffix("/**").unwrap_or(p),
                };
                (!is_glob(plain)).then(|| ws.join(plain))
            })
            // A symlink must not open up something outside the workspace.
            .filter(|p| p.exists() && real_path(p).starts_with(&root))
            .collect()
    }

    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// Could a file belong to both scopes? Errs on the side of yes: a
    /// pattern with no plain directory part (`**/*.rs`) overlaps everything.
    pub fn overlaps(&self, other: &Scope) -> bool {
        self.patterns.iter().any(|a| {
            other.patterns.iter().any(|b| {
                // A plain path covers itself and what is under it; a glob
                // can match anything that starts with its prefix.
                let (pa, pb) = (prefix(a), prefix(b));
                let (da, db) = (format!("{a}/"), format!("{b}/"));
                match (is_glob(a), is_glob(b)) {
                    (false, false) => a == b || a.starts_with(&db) || b.starts_with(&da),
                    (true, true) => pa.starts_with(pb) || pb.starts_with(pa),
                    (true, false) => db.starts_with(pa) || pa.starts_with(&db),
                    (false, true) => da.starts_with(pb) || pb.starts_with(&da),
                }
            })
        })
    }
}

/// A tool that may change only files inside a scope. Read-only tools pass
/// through untouched, and so do commands: the helper's sandbox limits what
/// those can write.
pub struct Scoped {
    inner: Arc<dyn Tool>,
    scope: Arc<Scope>,
}

impl Scoped {
    pub fn wrap(inner: Arc<dyn Tool>, scope: Arc<Scope>) -> Arc<dyn Tool> {
        if inner.spec().effects == Effects::Read {
            return inner;
        }
        Arc::new(Self { inner, scope })
    }
}

fn rel_to(ws: &Path, p: &Path) -> String {
    let ws = ws.canonicalize().unwrap_or_else(|_| ws.to_path_buf());
    let p = real_path(p);
    p.strip_prefix(&ws)
        .unwrap_or(&p)
        .to_string_lossy()
        .replace('\\', "/")
}

#[async_trait]
impl Tool for Scoped {
    fn spec(&self) -> &ToolSpec {
        self.inner.spec()
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        self.inner.describe(input, ctx)
    }
    fn precheck(&self, input: &Value, ctx: &ToolCtx) -> Option<ToolOutput> {
        let info = self.inner.describe(input, ctx);
        let paths = if info.command.is_some() {
            vec![]
        } else {
            info.paths
        };
        for p in paths {
            let rel = rel_to(&ctx.workspace, &p);
            if !ctx.in_workspace(&p) || !self.scope.allows(&rel) {
                return Some(ToolOutput::err(
                    "OUT_OF_SCOPE",
                    format!(
                        "{rel} is not yours to change: this task owns only {}",
                        self.scope.patterns().join(", ")
                    ),
                    "other helpers are working on the rest of the repo at the same time. Leave this \
                     file alone and say in your report what should change in it and why",
                ));
            }
        }
        self.inner.precheck(input, ctx)
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        self.inner.run(input, ctx).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(p: &[&str]) -> Scope {
        Scope::new(&p.iter().map(|x| x.to_string()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn plain_paths_cover_their_directory_and_globs_match() {
        let a = s(&["src/parser", "README.md"]);
        assert!(a.allows("src/parser/lex.rs"));
        assert!(a.allows("src/parser"));
        assert!(a.allows("README.md"));
        assert!(!a.allows("src/main.rs"));
        let b = s(&["tests/*.rs"]);
        assert!(b.allows("tests/a.rs"));
        assert!(!b.allows("src/a.rs"));
        assert!(Scope::new(&["../etc".into()]).is_err());
        assert!(Scope::new(&["/etc/passwd".into()]).is_err());
        assert!(Scope::new(&[" ".into()]).is_err());
    }

    #[test]
    fn overlap_is_detected_conservatively() {
        assert!(s(&["src"]).overlaps(&s(&["src/main.rs"])));
        assert!(s(&["src/*.rs"]).overlaps(&s(&["src/main.rs"])));
        assert!(s(&["**/*.rs"]).overlaps(&s(&["docs/a.md"])));
        assert!(s(&["./src/"]).overlaps(&s(&["src"])));
        assert!(s(&["."]).overlaps(&s(&["b.txt"])));
        assert!(s(&["."]).allows("any/file.rs"));
        assert!(!s(&["src/a.rs"]).overlaps(&s(&["src/b.rs"])));
        assert!(!s(&["src/parser"]).overlaps(&s(&["src/parse.rs"])));
        assert!(!s(&["crates/x/**"]).overlaps(&s(&["crates/y/**"])));
        assert!(!s(&["src/ab/**"]).overlaps(&s(&["src/a"])));
        // A wildcard in the middle of a name still reaches its siblings.
        assert!(s(&["crates/hal-*/src/lib.rs"]).overlaps(&s(&["crates/hal-core/src"])));
        assert!(s(&["src/parse*.rs"]).overlaps(&s(&["src/parser*"])));
    }

    #[test]
    fn brackets_are_literal_and_writable_paths_stay_inside() {
        let a = s(&["app/[slug]/page.tsx"]);
        assert!(a.allows("app/[slug]/page.tsx"));
        assert!(!a.allows("app/s/page.tsx"));
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("src")).unwrap();
        std::os::unix::fs::symlink("/etc", d.path().join("link")).unwrap();
        let w = s(&["src/**", "gone.rs", "tests/*.rs", "link"]).writable_paths(d.path());
        assert_eq!(w, vec![d.path().join("src")]);
    }
}
