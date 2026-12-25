//! The verification pyramid (findings/11): what HAL checks before a turn
//! that changed files may end, cheapest first. A failing layer goes back
//! to the agent; after `max_attempts` the turn ends as "needs human
//! review". Human review is the last layer, not the first.
//!
//! All of it lives in the repo, so it travels with the code:
//!
//! * `.hal/rules.toml`: corrections turned into lints. `[[rule]]` regexes
//!   over the lines a change adds, `[[ban_import]]` for directory
//!   boundaries, and `[comments] added = "deny"`. Checked in-process.
//! * `.hal/verify.toml`: `[static]`, `[tests]` and `[runtime]` commands
//!   (lints/types/compilers, tests, running the real thing). Run in the
//!   shell sandbox.
//! * `.hal/features.toml`: the feature map. What exists, how people reach
//!   it, and the command that proves it works; a change under a feature's
//!   paths runs its proof.

use crate::{CallInfo, Tool, ToolCtx, ToolOutput, ToolSpec};
use async_trait::async_trait;
use globset::{Glob, GlobSet, GlobSetBuilder};
use hal_proto::{Effects, ToolDef};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Pyramid layers, cheapest first (the derived order is the run order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    Rules,
    Static,
    Tests,
    Features,
    Runtime,
}

impl Layer {
    pub fn label(self) -> &'static str {
        match self {
            Layer::Rules => "repo rules",
            Layer::Static => "static analysis",
            Layer::Tests => "tests",
            Layer::Features => "feature proofs",
            Layer::Runtime => "runtime checks",
        }
    }
}

/// A command HAL runs (in the sandbox) for one layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub layer: Layer,
    /// The feature's name for feature proofs, else the command.
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LayerCfg {
    commands: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct VerifyFile {
    #[serde(rename = "static")]
    static_: LayerCfg,
    tests: LayerCfg,
    runtime: LayerCfg,
    max_attempts: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    pub name: String,
    /// How people reach it (a command, a screen, an endpoint).
    #[serde(default)]
    pub how: String,
    /// Globs, relative to the repo: a change under any of them runs `proof`.
    #[serde(default)]
    pub paths: Vec<String>,
    /// The command that proves it works.
    pub proof: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FeaturesFile {
    feature: Vec<Feature>,
}

/// A correction made permanent: lines a change adds must not match.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub message: String,
    pub pattern: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// Directory structure is context: files under `from` must not import
/// what matches `pattern`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BanImport {
    pub from: String,
    pub pattern: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CommentPolicy {
    /// "deny": new comment lines fail the check; "off" (default).
    pub added: Option<String>,
    /// Limit to these globs (default: every source file).
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct RulesFile {
    pub rule: Vec<Rule>,
    pub ban_import: Vec<BanImport>,
    pub comments: CommentPolicy,
}

/// A line a change added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedLine {
    /// Relative to the repo, `/`-separated.
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Violation {
    pub rule: String,
    pub path: String,
    pub line: usize,
    pub text: String,
    pub message: String,
}

/// Everything a repo asks HAL to check.
#[derive(Debug, Clone, Default)]
pub struct Pipeline {
    pub static_: Vec<String>,
    pub tests: Vec<String>,
    pub runtime: Vec<String>,
    pub features: Vec<Feature>,
    pub rules: RulesFile,
    pub max_attempts: u32,
    /// Files that couldn't be read or parsed (shown; never silently dropped).
    pub problems: Vec<String>,
}

pub const DEFAULT_ATTEMPTS: u32 = 3;

fn read_toml<T: for<'de> Deserialize<'de> + Default>(path: &Path, problems: &mut Vec<String>) -> T {
    match std::fs::read_to_string(path) {
        Err(_) => T::default(),
        Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
            problems.push(format!("{}: {e}", path.display()));
            T::default()
        }),
    }
}

fn globset(globs: &[String]) -> Option<GlobSet> {
    if globs.is_empty() {
        return None;
    }
    let mut b = GlobSetBuilder::new();
    for g in globs {
        if let Ok(g) = Glob::new(g) {
            b.add(g);
        }
    }
    b.build().ok()
}

impl Pipeline {
    pub fn dir(ws: &Path) -> PathBuf {
        ws.join(".hal")
    }

    /// The repo's pipeline. `test_cmd` (the older single setting) joins the
    /// tests layer.
    pub fn load(ws: &Path, test_cmd: Option<&str>) -> Pipeline {
        let dir = Self::dir(ws);
        let mut problems = vec![];
        let v: VerifyFile = read_toml(&dir.join("verify.toml"), &mut problems);
        let f: FeaturesFile = read_toml(&dir.join("features.toml"), &mut problems);
        let rules: RulesFile = read_toml(&dir.join("rules.toml"), &mut problems);
        let mut tests = v.tests.commands;
        if let Some(t) = test_cmd.map(str::trim).filter(|t| !t.is_empty())
            && !tests.iter().any(|c| c.trim() == t)
        {
            tests.push(t.to_string());
        }
        for r in &rules.rule {
            if let Err(e) = Regex::new(&r.pattern) {
                problems.push(format!("rules.toml: rule {}: {e}", r.id));
            }
        }
        for b in &rules.ban_import {
            if let Err(e) = Regex::new(&b.pattern) {
                problems.push(format!("rules.toml: ban_import from {}: {e}", b.from));
            }
        }
        Pipeline {
            static_: v.static_.commands,
            tests,
            runtime: v.runtime.commands,
            features: f.feature,
            rules,
            max_attempts: v.max_attempts.unwrap_or(DEFAULT_ATTEMPTS).clamp(1, 10),
            problems,
        }
    }

    pub fn has_rules(&self) -> bool {
        !self.rules.rule.is_empty()
            || !self.rules.ban_import.is_empty()
            || self.rules.comments.added.as_deref() == Some("deny")
    }

    /// Whether the repo checks anything at all (unattended runs need this).
    pub fn is_empty(&self) -> bool {
        !self.has_rules()
            && self.static_.is_empty()
            && self.tests.is_empty()
            && self.runtime.is_empty()
            && self.features.is_empty()
    }

    /// Features a change touches.
    pub fn features_for(&self, changed: &[String]) -> Vec<&Feature> {
        self.features
            .iter()
            .filter(|f| globset(&f.paths).is_some_and(|g| changed.iter().any(|c| g.is_match(c))))
            .collect()
    }

    /// The commands to run for a change, cheapest layer first.
    pub fn plan(&self, changed: &[String]) -> Vec<Step> {
        let mut out = vec![];
        let mut push = |layer, name: &str, cmd: &str| {
            if !out.iter().any(|s: &Step| s.command.trim() == cmd.trim()) {
                out.push(Step {
                    layer,
                    name: name.to_string(),
                    command: cmd.to_string(),
                });
            }
        };
        for c in &self.static_ {
            push(Layer::Static, c, c);
        }
        for c in &self.tests {
            push(Layer::Tests, c, c);
        }
        for f in self.features_for(changed) {
            push(Layer::Features, &f.name, &f.proof);
        }
        for c in &self.runtime {
            push(Layer::Runtime, c, c);
        }
        out
    }

    /// The repo rules over what a change added (in-process: the cheapest
    /// layer).
    pub fn check_rules(&self, added: &[AddedLine]) -> Vec<Violation> {
        // The checks' own files aren't held to the rules they define.
        let owned: Vec<AddedLine> = added
            .iter()
            .filter(|a| !a.path.starts_with(".hal/"))
            .cloned()
            .collect();
        let added = owned.as_slice();
        let mut out = vec![];
        for r in &self.rules.rule {
            let Ok(re) = Regex::new(&r.pattern) else {
                continue;
            };
            let inc = globset(&r.paths);
            let exc = globset(&r.exclude);
            for a in added {
                if inc.as_ref().is_some_and(|g| !g.is_match(&a.path))
                    || exc.as_ref().is_some_and(|g| g.is_match(&a.path))
                {
                    continue;
                }
                if re.is_match(&a.text) {
                    out.push(Violation {
                        rule: r.id.clone(),
                        path: a.path.clone(),
                        line: a.line,
                        text: a.text.trim().to_string(),
                        message: r.message.clone(),
                    });
                }
            }
        }
        for b in &self.rules.ban_import {
            let (Ok(re), Some(from)) = (
                Regex::new(&b.pattern),
                globset(std::slice::from_ref(&b.from)),
            ) else {
                continue;
            };
            for a in added {
                if from.is_match(&a.path) && is_import(&a.path, &a.text) && re.is_match(&a.text) {
                    out.push(Violation {
                        rule: "ban_import".into(),
                        path: a.path.clone(),
                        line: a.line,
                        text: a.text.trim().to_string(),
                        message: b.message.clone(),
                    });
                }
            }
        }
        if self.rules.comments.added.as_deref() == Some("deny") {
            let only = globset(&self.rules.comments.paths);
            for a in added {
                if only.as_ref().is_some_and(|g| !g.is_match(&a.path)) {
                    continue;
                }
                if is_comment(&a.path, &a.text) {
                    out.push(Violation {
                        rule: "comments".into(),
                        path: a.path.clone(),
                        line: a.line,
                        text: a.text.trim().to_string(),
                        message: "This repo keeps comments out of code: say it with names, types or a test instead".into(),
                    });
                }
            }
        }
        out
    }
}

fn ext(path: &str) -> &str {
    path.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
}

/// A comment line in a source file (not a shebang, attribute or string).
pub fn is_comment(path: &str, text: &str) -> bool {
    let t = text.trim_start();
    match ext(path) {
        "rs" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "go" | "c" | "h" | "cc" | "cpp"
        | "hpp" | "java" | "kt" | "swift" | "scala" | "cs" | "dart" | "zig" => {
            t.starts_with("//") || t.starts_with("/*") || (t.starts_with("* ") || t == "*")
        }
        "py" | "sh" | "bash" | "zsh" | "rb" | "pl" | "r" | "jl" | "ex" | "exs" | "nim" => {
            t.starts_with('#') && !t.starts_with("#!")
        }
        "lua" | "sql" | "hs" => t.starts_with("--"),
        _ => false,
    }
}

/// An import/use line in a source file.
pub fn is_import(path: &str, text: &str) -> bool {
    let t = text.trim_start();
    match ext(path) {
        "rs" => {
            t.starts_with("use ") || t.starts_with("pub use ") || t.starts_with("extern crate ")
        }
        "py" => t.starts_with("import ") || t.starts_with("from "),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => {
            t.starts_with("import ")
                || t.contains("require(")
                || t.starts_with("export ") && t.contains(" from ")
        }
        "go" => t.starts_with("import ") || t.starts_with('"'),
        "java" | "kt" | "scala" | "swift" | "dart" => t.starts_with("import "),
        "c" | "h" | "cc" | "cpp" | "hpp" => t.starts_with("#include"),
        _ => t.starts_with("import "),
    }
}

/// Repo-relative, `/`-separated form of a path the agent used.
pub fn rel(ws: &Path, p: &str) -> String {
    let pb = Path::new(p);
    let r = pb.strip_prefix(ws).unwrap_or(pb);
    r.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

/// Lines added to `paths` since HEAD (all lines of a file git doesn't
/// track yet). Outside a git repo every line of each file counts.
pub fn added_lines(ws: &Path, paths: &[String]) -> Vec<AddedLine> {
    let mut out = vec![];
    for p in paths {
        let rp = rel(ws, p);
        if rp.is_empty() || rp.starts_with("..") {
            continue;
        }
        let tracked = std::process::Command::new("git")
            .args(["ls-files", "--error-unmatch", "--", &rp])
            .current_dir(ws)
            .output()
            .is_ok_and(|o| o.status.success());
        if !tracked {
            if let Ok(s) = std::fs::read_to_string(ws.join(&rp)) {
                for (i, l) in s.lines().enumerate() {
                    out.push(AddedLine {
                        path: rp.clone(),
                        line: i + 1,
                        text: l.to_string(),
                    });
                }
            }
            continue;
        }
        let Ok(o) = std::process::Command::new("git")
            .args([
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-U0",
                "HEAD",
                "--",
                &rp,
            ])
            .current_dir(ws)
            .output()
        else {
            continue;
        };
        let mut line = 0usize;
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            if let Some(h) = l.strip_prefix("@@ ") {
                // @@ -a,b +c,d @@
                line = h
                    .split_whitespace()
                    .find_map(|x| x.strip_prefix('+'))
                    .and_then(|x| x.split(',').next())
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
            } else if l.starts_with("+++") || l.starts_with("---") {
            } else if let Some(t) = l.strip_prefix('+') {
                out.push(AddedLine {
                    path: rp.clone(),
                    line,
                    text: t.to_string(),
                });
                line += 1;
            }
        }
    }
    out
}

/// What `hal verify init` writes: the checks it can tell this repo has.
pub fn detect(ws: &Path) -> (Vec<String>, Vec<String>) {
    let has = |f: &str| ws.join(f).exists();
    let mut st = vec![];
    let mut tests = vec![];
    if has("Cargo.toml") {
        st.push("cargo fmt --all --check".into());
        st.push("cargo clippy --all-targets -q -- -D warnings".into());
        tests.push("cargo test -q".into());
    }
    if has("package.json") {
        let pkg = std::fs::read_to_string(ws.join("package.json")).unwrap_or_default();
        let v: Value = serde_json::from_str(&pkg).unwrap_or(json!({}));
        let runner = if has("pnpm-lock.yaml") {
            "pnpm"
        } else if has("yarn.lock") {
            "yarn"
        } else if has("bun.lockb") || has("bun.lock") {
            "bun"
        } else {
            "npm"
        };
        for s in ["lint", "typecheck", "check"] {
            if v["scripts"][s].is_string() {
                st.push(format!("{runner} run {s}"));
            }
        }
        if v["scripts"]["test"].is_string() {
            tests.push(format!("{runner} test"));
        }
    }
    if has("pyproject.toml") || has("setup.py") {
        let py = std::fs::read_to_string(ws.join("pyproject.toml")).unwrap_or_default();
        if py.contains("ruff") {
            st.push("ruff check .".into());
        }
        if py.contains("mypy") {
            st.push("mypy .".into());
        }
        if py.contains("pytest") || has("tests") {
            tests.push("pytest -q".into());
        }
    }
    if has("go.mod") {
        st.push("go vet ./...".into());
        tests.push("go test ./...".into());
    }
    (st, tests)
}

fn toml_str(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

fn toml_list(v: &[String]) -> String {
    format!(
        "[{}]",
        v.iter().map(|s| toml_str(s)).collect::<Vec<_>>().join(", ")
    )
}

/// Append a rule to `.hal/rules.toml`, keeping the file as written.
pub fn append_rule(ws: &Path, r: &Rule) -> Result<PathBuf, String> {
    if !valid_id(&r.id) {
        return Err("rule ids are lowercase letters, digits and -".into());
    }
    Regex::new(&r.pattern).map_err(|e| format!("pattern doesn't compile: {e}"))?;
    let dir = Pipeline::dir(ws);
    let path = dir.join("rules.toml");
    let mut existing = Pipeline::load(ws, None);
    if existing.rules.rule.iter().any(|x| x.id == r.id) {
        return Err(format!("there's already a rule {}", r.id));
    }
    if !existing.problems.is_empty() {
        return Err(format!("fix .hal first: {}", existing.problems.remove(0)));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut s = std::fs::read_to_string(&path).unwrap_or_default();
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    s.push_str(&format!(
        "\n[[rule]]\nid = {}\nmessage = {}\npattern = {}\n",
        toml_str(&r.id),
        toml_str(&r.message),
        toml_str(&r.pattern)
    ));
    if !r.paths.is_empty() {
        s.push_str(&format!("paths = {}\n", toml_list(&r.paths)));
    }
    if !r.exclude.is_empty() {
        s.push_str(&format!("exclude = {}\n", toml_list(&r.exclude)));
    }
    // Never write a file the loader would then reject.
    toml::from_str::<RulesFile>(&s).map_err(|e| format!("would break rules.toml: {e}"))?;
    std::fs::write(&path, s).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `rule_add`: correct once, lint forever. When the user corrects how the
/// agent works, the correction becomes a rule every later change is
/// checked against.
pub struct RuleAdd {
    spec: ToolSpec,
}

impl Default for RuleAdd {
    fn default() -> Self {
        Self::new()
    }
}

impl RuleAdd {
    pub fn new() -> Self {
        Self {
            spec: ToolSpec {
                def: ToolDef {
                    name: "rule_add".into(),
                    description: "Turn a correction into a repo rule (.hal/rules.toml) that HAL checks on every later change: \
                        lines a change adds must not match `pattern`. Use it when the user corrects how you write code \
                        (\"don't use X\", \"never do Y here\"). Give a `bad_example` line the rule must catch and, if you can, \
                        a `good_example` it must allow."
                        .into(),
                    input_schema: json!({"type":"object","additionalProperties":false,
                        "required":["id","message","pattern","bad_example"],
                        "properties":{
                            "id":{"type":"string","description":"short-kebab-id"},
                            "message":{"type":"string","description":"what to do instead, shown when the rule fires"},
                            "pattern":{"type":"string","description":"regex (Rust syntax) matched against each added line"},
                            "paths":{"type":"array","items":{"type":"string"},"description":"globs it applies to (default: all files)"},
                            "exclude":{"type":"array","items":{"type":"string"}},
                            "bad_example":{"type":"string","description":"a line the rule must flag"},
                            "good_example":{"type":"string","description":"a line the rule must allow"}}}),
                },
                effects: Effects::Write,
                parallel_safe: false,
                timeout: Duration::from_secs(10),
                max_result_tokens: 1_000,
            },
        }
    }
}

#[async_trait]
impl Tool for RuleAdd {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        CallInfo {
            summary: format!(
                "add repo rule {}: {} (/{}/)",
                input["id"].as_str().unwrap_or("?"),
                input["message"].as_str().unwrap_or(""),
                input["pattern"].as_str().unwrap_or("")
            ),
            paths: vec![Pipeline::dir(&ctx.workspace).join("rules.toml")],
            command: None,
            host: None,
        }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
        let list = |k: &str| -> Vec<String> {
            input[k]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        };
        let r = Rule {
            id: s("id"),
            message: s("message"),
            pattern: s("pattern"),
            paths: list("paths"),
            exclude: list("exclude"),
        };
        let re = match Regex::new(&r.pattern) {
            Ok(re) => re,
            Err(e) => {
                return ToolOutput::err("BAD_PATTERN", format!("{e}"), "use Rust regex syntax");
            }
        };
        if !re.is_match(&s("bad_example")) {
            return ToolOutput::err(
                "RULE_MISSES",
                "the pattern doesn't match bad_example, so it wouldn't catch the mistake",
                "adjust the pattern",
            );
        }
        let good = s("good_example");
        if !good.is_empty() && re.is_match(&good) {
            return ToolOutput::err(
                "RULE_TOO_BROAD",
                "the pattern also matches good_example",
                "narrow the pattern",
            );
        }
        match append_rule(&ctx.workspace, &r) {
            Ok(p) => ToolOutput::ok(format!(
                "added rule {} to {}: HAL now checks every line a change adds against it",
                r.id,
                p.display()
            )),
            Err(e) => ToolOutput::err("RULE_NOT_ADDED", e, ""),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(ws: &Path, f: &str, s: &str) {
        let p = ws.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    fn added(path: &str, lines: &[&str]) -> Vec<AddedLine> {
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| AddedLine {
                path: path.into(),
                line: i + 1,
                text: l.to_string(),
            })
            .collect()
    }

    #[test]
    fn plan_runs_layers_cheapest_first_and_only_touched_features() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            ".hal/verify.toml",
            "max_attempts = 2\n[runtime]\ncommands = [\"./smoke.sh\"]\n[tests]\ncommands = [\"cargo test -q\"]\n[static]\ncommands = [\"cargo clippy -q\"]\n",
        );
        write(
            d.path(),
            ".hal/features.toml",
            "[[feature]]\nname = \"picker\"\nhow = \"/model\"\npaths = [\"src/models/**\"]\nproof = \"cargo test -q models\"\n\n[[feature]]\nname = \"login\"\npaths = [\"src/login.rs\"]\nproof = \"./login-check\"\n",
        );
        let p = Pipeline::load(d.path(), Some("cargo test -q"));
        assert_eq!(p.max_attempts, 2);
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        let plan = p.plan(&["src/models/pick.rs".into()]);
        let layers: Vec<Layer> = plan.iter().map(|s| s.layer).collect();
        assert_eq!(
            layers,
            vec![Layer::Static, Layer::Tests, Layer::Features, Layer::Runtime]
        );
        assert_eq!(plan[2].name, "picker");
        // test_cmd equal to a configured test isn't run twice.
        assert_eq!(
            plan.iter().filter(|s| s.command == "cargo test -q").count(),
            1
        );
        assert!(
            !p.plan(&["README.md".into()])
                .iter()
                .any(|s| s.layer == Layer::Features)
        );
    }

    #[test]
    fn rules_bans_and_comments_check_only_added_lines() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            ".hal/rules.toml",
            r#"
[[rule]]
id = "no-timers"
message = "use the scheduler, not ad-hoc timers"
pattern = 'setTimeout\('
paths = ["src/**"]
exclude = ["src/scheduler/**"]

[[ban_import]]
from = "src/ui/**"
pattern = "db"
message = "the UI never talks to the database directly"

[comments]
added = "deny"
"#,
        );
        let p = Pipeline::load(d.path(), None);
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        let mut lines = added("src/app.ts", &["setTimeout(() => go(), 10)", "const x = 1"]);
        lines.extend(added("src/scheduler/run.ts", &["setTimeout(tick, 5)"]));
        lines.extend(added(
            "src/ui/page.ts",
            &["import { query } from '../db'", "// fetch rows"],
        ));
        lines.extend(added(
            "src/ui/page.rs",
            &["#[derive(Debug)]", "let url = \"http://x\";"],
        ));
        let v = p.check_rules(&lines);
        let ids: Vec<&str> = v.iter().map(|v| v.rule.as_str()).collect();
        assert_eq!(ids, vec!["no-timers", "ban_import", "comments"], "{v:?}");
        assert_eq!(v[0].path, "src/app.ts");
        assert!(!p.is_empty());
        assert!(Pipeline::load(tempfile::tempdir().unwrap().path(), None).is_empty());
    }

    #[test]
    fn comment_and_import_detection_by_language() {
        assert!(is_comment("a.rs", "    /// docs"));
        assert!(is_comment("a.py", "# note"));
        assert!(!is_comment("a.py", "#!/usr/bin/env python"));
        assert!(!is_comment("a.rs", "#[test]"));
        assert!(!is_comment("a.md", "# Title"));
        assert!(is_import("a.rs", "use crate::db;"));
        assert!(is_import("a.py", "from db import q"));
        assert!(!is_import("a.rs", "let db = 1;"));
    }

    #[test]
    fn added_lines_come_from_git_diff_or_whole_new_files() {
        let d = tempfile::tempdir().unwrap();
        let ws = d.path();
        let git = |a: &[&str]| {
            std::process::Command::new("git")
                .args(a)
                .current_dir(ws)
                .output()
                .unwrap()
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "t@t"]);
        git(&["config", "user.name", "t"]);
        write(ws, "a.rs", "fn a() {}\nfn b() {}\n");
        git(&["add", "."]);
        git(&["commit", "-qm", "x"]);
        write(ws, "a.rs", "fn a() {}\n// new\nfn b() {}\n");
        write(ws, "new.rs", "fn n() {}\n");
        let a = added_lines(
            ws,
            &[ws.join("a.rs").display().to_string(), "new.rs".into()],
        );
        assert_eq!(
            a,
            vec![
                AddedLine {
                    path: "a.rs".into(),
                    line: 2,
                    text: "// new".into()
                },
                AddedLine {
                    path: "new.rs".into(),
                    line: 1,
                    text: "fn n() {}".into()
                },
            ]
        );
    }

    #[tokio::test]
    async fn rule_add_checks_its_examples_and_appends() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), ".hal/rules.toml", "# team rules\n");
        let ctx = ToolCtx::new(
            d.path(),
            d.path().join("art"),
            hal_sandbox::SandboxConfig::new(d.path()),
        );
        let t = RuleAdd::new();
        let base = json!({"id":"no-unwrap","message":"use ? instead","pattern":"\\.unwrap\\(\\)",
            "bad_example":"let x = y.unwrap();","good_example":"let x = y?;","paths":["src/**"]});
        let out = t.run(base.clone(), &ctx).await;
        assert!(!out.is_error, "{}", out.text);
        let s = std::fs::read_to_string(d.path().join(".hal/rules.toml")).unwrap();
        assert!(s.starts_with("# team rules\n"), "kept the file as written");
        let p = Pipeline::load(d.path(), None);
        assert_eq!(p.rules.rule[0].id, "no-unwrap");
        assert_eq!(p.check_rules(&added("src/a.rs", &["a.unwrap();"])).len(), 1);
        // Duplicate id, a pattern that misses its example, one too broad.
        assert!(t.run(base, &ctx).await.is_error);
        let miss = json!({"id":"x","message":"m","pattern":"foo","bad_example":"bar"});
        assert!(t.run(miss, &ctx).await.text.contains("RULE_MISSES"));
        let broad =
            json!({"id":"y","message":"m","pattern":".","bad_example":"a","good_example":"b"});
        assert!(t.run(broad, &ctx).await.text.contains("RULE_TOO_BROAD"));
    }
}
