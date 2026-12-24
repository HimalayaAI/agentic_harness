//! Skills: short playbooks the agent loads when a task calls for them
//! (findings/10 R7). Three sources, later ones overriding earlier ones by name:
//! - built in (`crates/hal-tools/skills/*.md`): the stack pack: investigate,
//!   plan-review, review, prove-it, research, wiki, retro;
//! - the user's: `~/.config/hal/skills/<name>/SKILL.md`;
//! - the project's: `<workspace>/.hal/skills/<name>/SKILL.md`.
//!
//! Only an index (name + one line) goes into the cached system prompt; the
//! `skill` tool loads a playbook's body on demand, so skills cost context only
//! when used. A skill may declare `check:`, a command whose exit code is the
//! verdict (0 pass, 77 unverified, 126/127 blocked, else fail; mstack). The
//! `skill_check` tool runs it through the same policy as any shell command,
//! and only inside the sandbox. `functions:` names the org functions a skill
//! needs; a role without them doesn't see the skill.
//!
//! ```text
//! ---
//! name: release-check
//! description: Verify a release candidate end to end
//! when: before tagging a release
//! check: ./scripts/release-check.sh
//! functions: tools.shell
//! ---
//! (the playbook, in markdown)
//! ```

use crate::{CallInfo, Tool, ToolCtx, ToolOutput, ToolSpec};
use async_trait::async_trait;
use hal_proto::verdict::{Check, Verdict};
use hal_proto::{Effects, ToolDef};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const BUILTIN: [&str; 7] = [
    include_str!("../skills/investigate.md"),
    include_str!("../skills/plan-review.md"),
    include_str!("../skills/review.md"),
    include_str!("../skills/prove-it.md"),
    include_str!("../skills/research.md"),
    include_str!("../skills/wiki.md"),
    include_str!("../skills/retro.md"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Builtin,
    User,
    Project,
}

#[derive(Debug, Clone, Serialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub when: Option<String>,
    /// Shell command whose exit code is the verdict; runs in the skill's dir.
    pub check: Option<String>,
    /// Org functions the skill needs (hal_proto::functions ids).
    pub functions: Vec<String>,
    /// Where the ideas come from (the built-in pack credits its stacks).
    pub credit: Option<String>,
    pub source: Source,
    /// The SKILL.md's directory (None for built-ins).
    pub dir: Option<PathBuf>,
    #[serde(skip)]
    pub body: String,
}

/// Parse a SKILL.md: `---` front matter of `key: value` lines, then markdown.
pub fn parse(text: &str, source: Source, dir: Option<PathBuf>) -> Result<Skill, String> {
    let text = text.trim_start_matches('\u{feff}');
    let rest = text
        .strip_prefix("---")
        .ok_or("a skill starts with `---` front matter")?;
    let (front, body) = rest
        .split_once("\n---")
        .ok_or("front matter isn't closed with `---`")?;
    let mut s = Skill {
        name: String::new(),
        description: String::new(),
        when: None,
        check: None,
        functions: vec![],
        credit: None,
        source,
        dir,
        body: body
            .trim_start_matches(['-', '\r', '\n'])
            .trim()
            .to_string(),
    };
    for line in front.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            return Err(format!("front matter line isn't `key: value`: {line}"));
        };
        let v = v.trim().trim_matches('"').to_string();
        match k.trim() {
            "name" => s.name = v,
            "description" => s.description = v,
            "when" => s.when = Some(v),
            "check" => s.check = Some(v).filter(|c| !c.is_empty()),
            "functions" => {
                s.functions = v
                    .trim_matches(['[', ']'])
                    .split(',')
                    .map(|f| f.trim().to_string())
                    .filter(|f| !f.is_empty())
                    .collect()
            }
            "source" => s.credit = Some(v),
            _ => {} // unknown keys are ignored, for forward compatibility
        }
    }
    let ok = !s.name.is_empty()
        && s.name.len() <= 48
        && s.name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !ok {
        return Err(format!(
            "skill name {:?} must be lowercase letters, digits, - or _",
            s.name
        ));
    }
    if s.description.is_empty() {
        return Err(format!("skill {} has no description", s.name));
    }
    if s.body.is_empty() {
        return Err(format!("skill {} has no playbook text", s.name));
    }
    Ok(s)
}

pub fn builtin() -> Vec<Skill> {
    BUILTIN
        .iter()
        .map(|t| parse(t, Source::Builtin, None).expect("built-in skill parses"))
        .collect()
}

pub fn user_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("hal").join("skills"))
}

fn from_dir(root: &Path, source: Source, errors: &mut Vec<String>) -> Vec<Skill> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return vec![];
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.into_iter()
        .filter_map(|d| {
            let f = d.join("SKILL.md");
            let text = std::fs::read_to_string(&f).ok()?;
            match parse(&text, source, Some(d.clone())) {
                Ok(s) => Some(s),
                Err(e) => {
                    errors.push(format!("{}: {e}", f.display()));
                    None
                }
            }
        })
        .collect()
}

/// Built-in, then user, then project skills; a later one with the same name
/// replaces the earlier. Returns the skills (sorted by name) and any files
/// that failed to parse.
pub fn discover(workspace: &Path, user: Option<&Path>) -> (Vec<Skill>, Vec<String>) {
    let mut errors = vec![];
    let mut all = builtin();
    if let Some(u) = user {
        all.extend(from_dir(u, Source::User, &mut errors));
    }
    all.extend(from_dir(
        &workspace.join(".hal").join("skills"),
        Source::Project,
        &mut errors,
    ));
    let mut out: Vec<Skill> = vec![];
    for s in all {
        if let Some(i) = out.iter().position(|o| o.name == s.name) {
            out[i] = s;
        } else {
            out.push(s);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    (out, errors)
}

/// Keep the skills whose functions are all allowed.
pub fn visible(skills: Vec<Skill>, allowed: impl Fn(&str) -> bool) -> Vec<Skill> {
    skills
        .into_iter()
        .filter(|s| s.functions.iter().all(|f| allowed(f)))
        .collect()
}

/// The index for the cached system prompt.
pub fn index_prompt(skills: &[Skill]) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    let mut s = String::from(
        "# Skills\nPlaybooks for recurring kinds of work. When a task matches one, load it with the `skill` tool before starting and follow it; when a skill has a check, finish with `skill_check`.\n",
    );
    for k in skills {
        s.push_str(&format!("- {}: {}", k.name, k.description));
        if let Some(w) = &k.when {
            s.push_str(&format!(" (when: {w})"));
        }
        if k.check.is_some() {
            s.push_str(" [has check]");
        }
        s.push('\n');
    }
    Some(s)
}

/// What the work is checked against: `git:<head>` plus a hash of
/// uncommitted changes, or None outside git.
pub fn pin(workspace: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(workspace)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| o.stdout)
    };
    let head = String::from_utf8(git(&["rev-parse", "--short=12", "HEAD"])?).ok()?;
    let diff = git(&["diff", "HEAD"]).unwrap_or_default();
    let mut p = format!("git:{}", head.trim());
    if !diff.is_empty() {
        let h = Sha256::digest(&diff);
        p.push_str(&format!(
            "+wip:{}",
            h.iter()
                .take(4)
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ));
    }
    Some(p)
}

// ------------------------------------------------------------------ tools

/// `skill`: load a playbook.
pub struct SkillTool {
    spec: ToolSpec,
    skills: Arc<Vec<Skill>>,
}

impl SkillTool {
    pub fn new(skills: Arc<Vec<Skill>>) -> Self {
        let names: Vec<String> = skills.iter().map(|s| s.name.clone()).collect();
        Self {
            spec: ToolSpec {
                def: ToolDef {
                    name: "skill".into(),
                    description: "Load a skill's playbook (see the Skills list in the system prompt) and follow it for the current task.".into(),
                    input_schema: json!({"type":"object","additionalProperties":false,"required":["name"],
                        "properties":{"name":{"type":"string","enum":names}}}),
                },
                effects: Effects::Read,
                parallel_safe: true,
                timeout: Duration::from_secs(5),
                max_result_tokens: 4_000,
            },
            skills,
        }
    }
}

#[async_trait]
impl Tool for SkillTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn describe(&self, input: &Value, _ctx: &ToolCtx) -> CallInfo {
        CallInfo {
            summary: format!("skill: {}", input["name"].as_str().unwrap_or("?")),
            paths: vec![],
            command: None,
            host: None,
        }
    }
    async fn run(&self, input: Value, _ctx: &ToolCtx) -> ToolOutput {
        let name = input["name"].as_str().unwrap_or("");
        match self.skills.iter().find(|s| s.name == name) {
            Some(s) => {
                let mut t = format!("[skill {} · {:?}", s.name, s.source).to_lowercase();
                if let Some(c) = &s.credit {
                    t.push_str(&format!(" · from {c}"));
                }
                t.push_str("]\n");
                t.push_str(&s.body);
                if s.check.is_some() {
                    t.push_str("\n\nThis skill has a check: finish with skill_check.");
                }
                ToolOutput::ok(t)
            }
            None => ToolOutput::err(
                "NO_SUCH_SKILL",
                format!("no skill {name}"),
                "use a name from the Skills list",
            ),
        }
    }
}

/// `skill_check`: run a skill's check script and report its verdict.
pub struct SkillCheck {
    spec: ToolSpec,
    skills: Arc<Vec<Skill>>,
}

impl SkillCheck {
    pub fn new(skills: Arc<Vec<Skill>>) -> Self {
        let names: Vec<String> = skills
            .iter()
            .filter(|s| s.check.is_some())
            .map(|s| s.name.clone())
            .collect();
        Self {
            spec: ToolSpec {
                def: ToolDef {
                    name: "skill_check".into(),
                    description: "Run a skill's check script in the sandbox. Its exit code is the verdict: pass, fail, unverified (77) or blocked (126/127). Report the verdict as-is; never treat unverified as pass.".into(),
                    input_schema: json!({"type":"object","additionalProperties":false,"required":["name"],
                        "properties":{"name":{"type":"string","enum":names}}}),
                },
                effects: Effects::Write,
                parallel_safe: false,
                timeout: Duration::from_secs(600),
                max_result_tokens: 4_000,
            },
            skills,
        }
    }

    /// Only registered when at least one skill has a check.
    pub fn needed(skills: &[Skill]) -> bool {
        skills.iter().any(|s| s.check.is_some())
    }

    fn command(&self, name: &str) -> Option<(String, Option<PathBuf>)> {
        let s = self.skills.iter().find(|s| s.name == name)?;
        Some((s.check.clone()?, s.dir.clone()))
    }
}

#[async_trait]
impl Tool for SkillCheck {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        let name = input["name"].as_str().unwrap_or("?");
        let cmd = self.command(name).map(|(c, _)| c).unwrap_or_default();
        // The command goes through the same policy as bash (hard denies,
        // secret paths, approvals).
        CallInfo {
            summary: format!("skill_check {name}: {cmd}"),
            paths: vec![ctx.workspace.clone()],
            command: Some(cmd),
            host: None,
        }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let name = input["name"].as_str().unwrap_or("");
        let Some((cmd, dir)) = self.command(name) else {
            return ToolOutput::err(
                "NO_CHECK",
                format!("skill {name} has no check"),
                "pick a skill marked [has check]",
            );
        };
        let pinned = pin(&ctx.workspace);
        let verdict_out = |v: Verdict, evidence: String| {
            let c = Check {
                name: format!("skill:{name}"),
                verdict: v,
                pinned: pinned.clone(),
                evidence,
            };
            ToolOutput {
                text: serde_json::to_string_pretty(&c).unwrap_or_default(),
                is_error: !v.is_pass(),
            }
        };
        if !ctx.sandbox.active() {
            return verdict_out(
                Verdict::Blocked,
                format!("`{cmd}` not run: skill checks only run inside the shell sandbox"),
            );
        }
        // Run from the skill's own directory when it's inside the workspace
        // (so `./check.sh` works), else from the workspace.
        let cwd = dir
            .filter(|d| ctx.in_workspace(d))
            .unwrap_or_else(|| ctx.workspace.clone());
        let args = vec!["-c".to_string(), cmd.clone()];
        let (prog, argv) = hal_sandbox::wrap(&ctx.sandbox, "bash", &args);
        let out = tokio::time::timeout(
            self.spec.timeout,
            tokio::process::Command::new(prog)
                .args(argv)
                .current_dir(&cwd)
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true)
                .output(),
        )
        .await;
        match out {
            Err(_) => verdict_out(Verdict::Fail, format!("`{cmd}` timed out")),
            Ok(Err(e)) => verdict_out(Verdict::Blocked, format!("`{cmd}` couldn't start: {e}")),
            Ok(Ok(o)) => {
                let code = o.status.code().unwrap_or(-1);
                let tail = |b: &[u8]| {
                    let s = String::from_utf8_lossy(b);
                    let lines: Vec<&str> = s.lines().collect();
                    lines[lines.len().saturating_sub(15)..].join("\n")
                };
                verdict_out(
                    Verdict::from_exit(code),
                    format!(
                        "`{cmd}` exit={code}\n--- stdout (tail)\n{}\n--- stderr (tail)\n{}",
                        tail(&o.stdout),
                        tail(&o.stderr)
                    ),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_pack_parses_and_credits_its_stacks() {
        let b = builtin();
        let names: Vec<&str> = b.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "investigate",
                "plan-review",
                "review",
                "prove-it",
                "research",
                "wiki",
                "retro"
            ]
        );
        for s in &b {
            assert!(s.credit.is_some(), "{} credits its source", s.name);
            assert!(s.body.len() > 200, "{} has a playbook", s.name);
            assert!(s.body.lines().count() < 40, "{} stays short (R7)", s.name);
        }
    }

    #[test]
    fn parse_and_reject() {
        let ok = "---\nname: release-check\ndescription: Verify a release\ncheck: ./c.sh\nfunctions: [tools.shell, eval]\n---\nDo it.";
        let s = parse(ok, Source::Project, None).unwrap();
        assert_eq!(s.check.as_deref(), Some("./c.sh"));
        assert_eq!(s.functions, ["tools.shell", "eval"]);
        assert!(parse("no front matter", Source::User, None).is_err());
        assert!(
            parse(
                "---\nname: X Y\ndescription: d\n---\nbody",
                Source::User,
                None
            )
            .is_err()
        );
        assert!(parse("---\nname: x\n---\nbody", Source::User, None).is_err());
        assert!(parse("---\nname: x\ndescription: d\n---\n", Source::User, None).is_err());
    }

    #[test]
    fn project_overrides_builtin_and_roles_filter() {
        let ws = std::env::temp_dir().join(format!("hal-skills-{}", uuid::Uuid::new_v4()));
        let d = ws.join(".hal/skills/review");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("SKILL.md"),
            "---\nname: review\ndescription: Our review\nfunctions: eval\n---\nOur steps.",
        )
        .unwrap();
        std::fs::create_dir_all(ws.join(".hal/skills/broken")).unwrap();
        std::fs::write(ws.join(".hal/skills/broken/SKILL.md"), "nope").unwrap();
        let (all, errs) = discover(&ws, None);
        let r = all.iter().find(|s| s.name == "review").unwrap();
        assert_eq!(r.source, Source::Project);
        assert_eq!(r.description, "Our review");
        assert_eq!(errs.len(), 1);
        let shown = visible(all, |f| f != "eval");
        assert!(!shown.iter().any(|s| s.name == "review"));
        let idx = index_prompt(&shown).unwrap();
        assert!(idx.contains("- investigate:"));
        std::fs::remove_dir_all(ws).ok();
    }

    #[tokio::test]
    async fn check_exit_code_is_the_verdict_and_needs_the_sandbox() {
        let ws = std::env::temp_dir().join(format!("hal-skillchk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let mk = |name: &str, check: &str| {
            parse(
                &format!("---\nname: {name}\ndescription: d\ncheck: {check}\n---\nbody"),
                Source::Project,
                None,
            )
            .unwrap()
        };
        let skills = Arc::new(vec![
            mk("ok", "true"),
            mk("skip", "exit 77"),
            mk("bad", "exit 3"),
        ]);
        let tool = SkillCheck::new(skills);
        // No sandbox: blocked, never run.
        let mut off = hal_sandbox::SandboxConfig::new(&ws);
        off.enabled = false;
        let ctx = ToolCtx::new(&ws, ws.join("out"), off);
        let o = tool.run(json!({"name":"ok"}), &ctx).await;
        assert!(o.is_error && o.text.contains("\"blocked\""), "{}", o.text);
        if hal_sandbox::available() {
            let ctx = ToolCtx::new(&ws, ws.join("out"), hal_sandbox::SandboxConfig::new(&ws));
            for (n, v) in [("ok", "pass"), ("skip", "unverified"), ("bad", "fail")] {
                let o = tool.run(json!({"name": n}), &ctx).await;
                assert!(o.text.contains(&format!("\"{v}\"")), "{n}: {}", o.text);
                assert_eq!(o.is_error, v != "pass");
            }
        }
        std::fs::remove_dir_all(ws).ok();
    }
}
