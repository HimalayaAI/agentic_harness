//! The TUI's live panels: `/skills`, `/settings`, `/commons`, `/mcp`,
//! `/chiya` and `/admin`, filled from the same places the `hal` commands
//! read. Org-only data says so on the individual plan instead of showing
//! anything made up.

use crate::access::Access;
use crate::config::FileConfig;
use crate::eco::Kind;
use async_trait::async_trait;
use hal_tui::panels::{Applied, Panel, PanelSource, Section, Tone, cell, field, item};
use serde_json::Value;
use std::path::PathBuf;

pub struct CliPanels {
    ws: PathBuf,
    cfg: FileConfig,
    access: Access,
    /// The model `hal` was started with, for studies.
    model: crate::research::ModelArgs,
}

impl CliPanels {
    pub fn new(
        ws: PathBuf,
        cfg: FileConfig,
        access: Access,
        model: crate::research::ModelArgs,
    ) -> Self {
        Self {
            ws,
            cfg,
            access,
            model,
        }
    }

    /// The config as it is now (panels change it).
    fn cfg(&self) -> FileConfig {
        crate::config::load(&self.ws).unwrap_or_else(|_| self.cfg.clone())
    }
}

const NEXT: &str = "from your next session";
const CLAUDE_COACH: &str = "start, with Claude as the coach";
const SIGN_IN: &str = "sign in (opens your browser)";

const MAIN_SERVER: &str = "same as main";
const CONNECTION: &str = "connection: ";

/// Where read-only helpers can run, and the choice in effect.
fn helper_servers(h: &crate::config::HelpersCfg) -> (Vec<String>, String) {
    let mut all: Vec<String> = [MAIN_SERVER, "anthropic", "local"].map(String::from).into();
    if let Ok(eco) = crate::eco::Eco::load() {
        let servers = eco
            .file
            .adapter
            .iter()
            .filter(|(_, a)| a.kind.is_model_server());
        all.extend(servers.map(|(n, _)| format!("{CONNECTION}{n}")));
    }
    let now = match (&h.provider, h.backend.as_deref()) {
        (Some(p), _) => format!("{CONNECTION}{p}"),
        (None, None) => MAIN_SERVER.into(),
        (None, Some("claude" | "anthropic")) => "anthropic".into(),
        (None, Some(_)) => "local".into(),
    };
    // A connection that was removed still shows as what's configured.
    if !all.contains(&now) {
        all.push(now.clone());
    }
    (all, now)
}

const KINDS: [Kind; 7] = [
    Kind::Openai,
    Kind::Ollama,
    Kind::Anthropic,
    Kind::ClaudeCode,
    Kind::Codex,
    Kind::Agent,
    Kind::Data,
];

fn hint(cmd: &str, what: &str) -> (String, String) {
    (cmd.into(), what.into())
}

fn path(p: Option<PathBuf>) -> String {
    p.map(|p| {
        let s = p.display().to_string();
        match dirs::home_dir() {
            Some(h) => s.replacen(&h.display().to_string(), "~", 1),
            None => s,
        }
    })
    .unwrap_or_else(|| "?".into())
}

fn org_only(what: &str) -> Section {
    Section::new("Organization plan only").note(format!(
        "{what} live on your organization's HAL server. You're on the individual plan, so there's nothing to show. To join an org: `hal setup --mode organization --invite <link>`, or `hal login <server>`."
    ))
}

#[async_trait]
impl PanelSource for CliPanels {
    fn has(&self, name: &str) -> bool {
        match name {
            "skills" | "settings" | "commons" | "verify" => true,
            "mcp" => self.access.can("mcp"),
            "eco" => self.access.can("eco"),
            "research" | "improve" => self.access.can("research"),
            "study" => self.access.can("study"),
            "chiya" => self.access.can("jobs"),
            "admin" => true,
            _ => false,
        }
    }

    async fn panel(&self, name: &str, arg: Option<String>) -> Panel {
        match name {
            "skills" => self.skills(),
            "settings" => self.settings(),
            "commons" => self.commons(arg).await,
            "mcp" => self.mcp().await,
            "eco" => self.eco(),
            "research" => self.research(false),
            "improve" => self.research(true),
            "study" => self.studies(),
            "chiya" => self.chiya().await,
            "admin" => self.admin().await,
            "verify" => self.verify(),
            _ => Panel::default(),
        }
    }

    async fn apply(&self, name: &str, key: &str, values: Vec<String>) -> Result<Applied, String> {
        let v0 = values.first().cloned().unwrap_or_default();
        let r = match name {
            "settings" => self.apply_settings(key, &v0),
            "mcp" => self.apply_mcp(key, &values).await,
            "eco" => self.apply_eco(key, &values).await,
            "research" | "improve" => self.apply_research(key, &v0).await,
            "study" => self.apply_study(key, &v0),
            "verify" => self.apply_verify(key, &values),
            "commons" => self.apply_commons(key, &v0).await,
            "chiya" => self.apply_chiya(key, &v0).await,
            "admin" => self.apply_admin(key, &v0).await,
            _ => Err(anyhow::anyhow!("this panel can't change anything")),
        };
        r.map_err(|e| format!("{e:#}"))
    }

    async fn study(&self, line: &str) -> Result<String, String> {
        self.access
            .require("study", "studies (/study)")
            .and_then(|_| crate::study::start(line, &self.ws, &self.model))
            .map_err(|e| format!("{e:#}"))
    }

    async fn study_result(&self, id: &str) -> Vec<String> {
        crate::study::wait(id).await
    }
}

impl CliPanels {
    fn apply_study(&self, key: &str, what: &str) -> anyhow::Result<Applied> {
        if let Some(id) = key.strip_prefix("ask\t") {
            let what = what.trim();
            if what.is_empty() {
                return Ok(Applied::msg("nothing asked".to_string()));
            }
            // What is typed here is a question, not flags.
            let line = format!("--follow {id} {}", what.trim_start_matches('-'));
            let new = crate::study::start(&line, &self.ws, &self.model)?;
            return Ok(Applied::msg(format!(
                "started {new}; its answer appears here"
            )));
        }
        let Some(id) = key.strip_prefix("study\t") else {
            anyhow::bail!("unknown change {key}");
        };
        Ok(Applied::msg(match what {
            "refresh" => "up to date".to_string(),
            "stop it" => {
                crate::study::find(id)?.request_stop()?;
                format!("stopping {id}; what it has is kept")
            }
            "go on with it" => {
                crate::study::resume(id)?;
                format!("going on with {id}")
            }
            "write a report" | "as a Word file" | "as a web page" => {
                let ext = match what {
                    "as a Word file" => "docx",
                    "as a web page" => "html",
                    _ => "md",
                };
                let (md, bib) = crate::study::report::write(
                    &crate::study::find(id)?,
                    &self.ws.join(format!("study-{id}.{ext}")),
                )?;
                format!("wrote {} and {}", md.display(), bib.display())
            }
            "forget it" => {
                crate::study::forget(id)?;
                format!("forgot {id}")
            }
            o => anyhow::bail!("unknown action {o}"),
        }))
    }

    /// Studies, newest first, with their answers.
    fn studies(&self) -> Panel {
        let mut sections = vec![];
        let all = crate::study::all();
        if all.is_empty() {
            sections.push(Section::new("No studies yet").note(
                "Type /study and a question, e.g. \"/study how does this repo handle retries?\". HAL reads this folder, your findings, the pages you name and the connection tools you allow, and answers only with claims whose quotes it found in a source.",
            ));
        }
        for st in all.iter().take(10) {
            let status = st.status();
            let running = status == "running";
            let tone = match status {
                "running" => Tone::Accent,
                "finished" => Tone::Good,
                "failed" => Tone::Bad,
                _ => Tone::Warn,
            };
            let mut s =
                Section::new(st.question.clone()).note(format!("{} · {}", st.started, st.id));
            s = s.kv("status", format!("{status} {}", st.now), tone);
            if running {
                s = s.kv("progress", st.progress(), Tone::Normal);
            } else {
                for l in crate::study::lines(st) {
                    s = s.kv("", l, Tone::Normal);
                }
            }
            let items = if running {
                vec![
                    item("refresh", None),
                    item(
                        "stop it",
                        Some("Stop this study? What it has is kept.".into()),
                    ),
                ]
            } else {
                let mut v = vec![];
                if status != "finished" {
                    v.push(item("go on with it", None));
                }
                v.extend([
                    item("write a report", None),
                    item("as a Word file", None),
                    item("as a web page", None),
                    item(
                        "forget it",
                        Some("Delete this study's record? A saved finding stays.".into()),
                    ),
                ]);
                v
            };
            if !running && status != "failed" {
                s = s.row_with(
                    vec![cell("› ask something more", Tone::Accent)],
                    hal_tui::panels::Control::Text {
                        key: format!("ask\t{}", st.id),
                        value: String::new(),
                        hint: "a question; the papers and pages it read are used again".into(),
                    },
                );
            }
            sections.push(s.row_with(
                vec![cell("› actions", Tone::Accent)],
                hal_tui::panels::Control::Menu {
                    key: format!("study\t{}", st.id),
                    items,
                },
            ));
        }
        Panel {
            title: "Studies".into(),
            subtitle: "questions answered from checked quotes".into(),
            sections,
            hints: vec![
                hint("/study <question>", "start one"),
                hint(
                    "/study --papers <question>",
                    "search papers too (--web: the web)",
                ),
                hint(
                    "hal study --show last --source 2",
                    "source 2 of the newest one, its quotes in place",
                ),
                hint(
                    "hal study --compare ID ID",
                    "what a later study found that an earlier one didn't",
                ),
                hint(
                    "hal study --help",
                    "another model as checker, limits, connection tools, sites",
                ),
            ],
        }
    }

    async fn apply_research(&self, key: &str, what: &str) -> anyhow::Result<Applied> {
        if key == "start" {
            let args = crate::RunArgs {
                cwd: Some(self.ws.clone()),
                ..Default::default()
            };
            let mut coach = crate::improve::CoachArgs::default();
            if what == CLAUDE_COACH {
                coach.coach_backend = Some("anthropic".into());
            }
            let id = crate::improve::start_in_background(&args, &coach).await?;
            return Ok(Applied::msg(format!("started {id}")));
        }
        if let Some(name) = key.strip_prefix("case\t") {
            crate::improve::delete_case(name)?;
            return Ok(Applied::msg(format!("deleted the case {name}")));
        }
        if let Some(model) = key.strip_prefix("lessons\t") {
            let l = crate::improve::undo(model)?;
            return Ok(Applied::msg(format!(
                "{model} is back to {} lessons",
                l.len()
            )));
        }
        let Some(id) = key.strip_prefix("run\t") else {
            anyhow::bail!("unknown change {key}");
        };
        Ok(Applied::msg(match what {
            "refresh" => "up to date".to_string(),
            "stop it" => {
                crate::research::find(id)?.request_stop()?;
                format!("stopping {id}")
            }
            "resume it" => {
                crate::research::resume_in_background(id)?;
                format!("resumed {id}")
            }
            "use it" => {
                let (m, l) = crate::improve::adopt(id)?;
                format!(
                    "{m} uses these {} lessons from your next session on",
                    l.len()
                )
            }
            "forget it" => {
                crate::research::forget(id)?;
                format!("forgot {id}")
            }
            o => anyhow::bail!("unknown action {o}"),
        }))
    }

    fn verify(&self) -> Panel {
        use hal_tools::verify::Pipeline;
        use hal_tui::panels::Control;
        let cfg = self.cfg();
        let p = Pipeline::load(&self.ws, cfg.test_cmd.as_deref());
        let mut sections = vec![];
        if !p.problems.is_empty() {
            let mut s = Section::new("Couldn't read");
            for e in &p.problems {
                s = s.row(vec![cell(e, Tone::Bad)]);
            }
            sections.push(s);
        }
        let rm = |what: &str, key: String| Control::Action {
            key,
            confirm: Some(format!("Remove {what}?")),
        };
        if p.is_empty() {
            sections.push(
                Section::new("No checks yet")
                    .note("Nothing verifies what HAL changes in this repo, so unattended runs are refused.")
                    .action(
                        "+ set up checks from this repo's lint and test setup",
                        "init",
                        None,
                    ),
            );
        } else {
            let attempts: Vec<String> = (1..=5).map(|n| n.to_string()).collect();
            let attempts: Vec<&str> = attempts.iter().map(String::as_str).collect();
            sections.push(Section::new("How hard HAL tries").choice(
                "attempts",
                "attempts",
                &attempts,
                &p.max_attempts.min(5).to_string(),
                "fixes per turn before it stops and asks you to review",
            ));
            let mut layers = Section::new("Checks, cheapest first")
                .cols(&["layer", "check"])
                .empty("none");
            for r in &p.rules.rule {
                layers = layers.row_with(
                    vec![
                        cell("rule", Tone::Accent),
                        cell(
                            format!("{} · /{}/ · {}", r.id, r.pattern, r.message),
                            Tone::Normal,
                        ),
                    ],
                    rm(&format!("the rule {}", r.id), format!("rm_rule\t{}", r.id)),
                );
            }
            for b in &p.rules.ban_import {
                layers = layers.row(vec![
                    cell("rule", Tone::Accent),
                    cell(
                        format!("{} may not import /{}/ · {}", b.from, b.pattern, b.message),
                        Tone::Normal,
                    ),
                ]);
            }
            if p.rules.comments.added.as_deref() == Some("deny") {
                layers = layers.row(vec![
                    cell("rule", Tone::Accent),
                    cell("no new comment lines", Tone::Normal),
                ]);
            }
            for (layer, cmds) in [
                ("static", &p.static_),
                ("tests", &p.tests),
                ("runtime", &p.runtime),
            ] {
                for c in cmds.iter() {
                    if layer == "tests" && cfg.test_cmd.as_deref() == Some(c.as_str()) {
                        layers = layers.row(vec![
                            cell(layer, Tone::Accent),
                            cell(format!("{c}  (test_cmd in config)"), Tone::Normal),
                        ]);
                        continue;
                    }
                    layers = layers.row_with(
                        vec![cell(layer, Tone::Accent), cell(c, Tone::Normal)],
                        rm(
                            &format!("the check `{c}`"),
                            format!("rm_check\t{layer}\t{c}"),
                        ),
                    );
                }
            }
            for f in &p.features {
                layers = layers.row_with(
                    vec![
                        cell("feature", Tone::Accent),
                        cell(
                            format!(
                                "{} · {} · when {} changes",
                                f.name,
                                f.proof,
                                f.paths.join(", ")
                            ),
                            Tone::Normal,
                        ),
                    ],
                    rm(
                        &format!("the feature {}", f.name),
                        format!("rm_feature\t{}", f.name),
                    ),
                );
            }
            layers = layers.row(vec![
                cell("you", Tone::Accent),
                cell(
                    "review, when a layer still fails after the attempts",
                    Tone::Dim,
                ),
            ]);
            sections.push(layers);
        }
        sections.push(
            Section::new("Add")
                .form(
                    "+ add a check",
                    "add_check",
                    "add a check",
                    vec![
                        field(
                            "layer",
                            "static: lints, types · tests · runtime: drive the real thing",
                        )
                        .options(&["static", "tests", "runtime"]),
                        field("command", "runs in the sandbox; exit 0 means it passed"),
                    ],
                )
                .form(
                    "+ add a rule (correct once, lint forever)",
                    "add_rule",
                    "add a repo rule",
                    vec![
                        field("id", "short-kebab-id"),
                        field("pattern", "a regex added lines must not match"),
                        field("message", "what to do instead"),
                        field("bad example", "a line it must catch"),
                        field("paths", "globs, comma separated; empty: every file"),
                    ],
                )
                .form(
                    "+ add a feature to the map",
                    "add_feature",
                    "add a feature",
                    vec![
                        field("name", "e.g. login"),
                        field("how", "how people reach it, e.g. POST /login"),
                        field("paths", "where it lives, e.g. src/auth/**"),
                        field("proof", "the command that proves it works"),
                    ],
                ),
        );
        Panel {
            title: "verification".into(),
            subtitle: ".hal/ in this repo · applies from your next session".into(),
            sections,
            hints: vec![hint(
                "hal verify run",
                "run the checks on your uncommitted changes",
            )],
        }
    }

    fn apply_verify(&self, key: &str, values: &[String]) -> anyhow::Result<Applied> {
        use crate::verify_cmd::edit;
        let get = |i: usize| {
            values
                .get(i)
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let ws = &self.ws;
        let parts: Vec<&str> = key.split('\t').collect();
        let done = |m: String| Ok(Applied::msg(m));
        match parts.as_slice() {
            ["init"] => {
                let lines = crate::verify_cmd::init(ws)?;
                done(format!("set up .hal/ ({}); commit it", lines.len()))
            }
            ["attempts"] => {
                edit::set_attempts(ws, get(0).parse().unwrap_or(3))?;
                done(format!("up to {} attempt(s) a turn", get(0)))
            }
            ["rm_rule", id] => {
                edit::remove_rule(ws, id)?;
                done(format!("removed the rule {id}"))
            }
            ["rm_feature", name] => {
                edit::remove_feature(ws, name)?;
                done(format!("removed the feature {name}"))
            }
            ["rm_check", layer, cmd] => {
                edit::remove_check(ws, layer, cmd)?;
                done(format!("removed `{cmd}`"))
            }
            ["add_check"] => {
                edit::add_check(ws, &get(0), &get(1))?;
                done(format!("added a {} check", get(0)))
            }
            ["add_feature"] => {
                edit::add_feature(ws, &get(0), &get(1), &get(2), &get(3))?;
                done(format!("added the feature {}", get(0)))
            }
            ["add_rule"] => {
                let (id, pattern, message, bad) = (get(0), get(1), get(2), get(3));
                let re = regex::Regex::new(&pattern)
                    .map_err(|e| anyhow::anyhow!("the pattern isn't a valid regex: {e}"))?;
                if bad.is_empty() {
                    anyhow::bail!("give a line the rule must catch");
                }
                if !re.is_match(&bad) {
                    anyhow::bail!(
                        "the pattern doesn't match your bad example, so it wouldn't catch it"
                    );
                }
                if message.is_empty() {
                    anyhow::bail!("say what to do instead");
                }
                hal_tools::verify::append_rule(
                    ws,
                    &hal_tools::verify::Rule {
                        id: id.clone(),
                        message,
                        pattern,
                        paths: edit::globs(&get(4)),
                        exclude: vec![],
                    },
                )
                .map_err(anyhow::Error::msg)?;
                done(format!("added the rule {id}"))
            }
            _ => anyhow::bail!("unknown change {key}"),
        }
    }

    fn skills(&self) -> Panel {
        use hal_tools::skills::{self, Source};
        let user = skills::user_dir();
        let (all, problems) = skills::discover(&self.ws, user.as_deref());
        let total = all.len();
        let shown = skills::visible(all, |f| self.access.can(f));
        let hidden = total - shown.len();
        let mut s = Section::new("Loaded")
            .note("HAL loads a skill when a task calls for it; only this index is in the prompt.")
            .cols(&["skill", "from", "needs", "what it does"]);
        for k in &shown {
            let from = match k.source {
                Source::Builtin => ("built in", Tone::Accent),
                Source::User => ("yours", Tone::Good),
                Source::Project => ("this repo", Tone::Warn),
            };
            let mut needs = k.functions.join(", ");
            if k.check.is_some() {
                needs = if needs.is_empty() {
                    "check".into()
                } else {
                    format!("{needs}, check")
                };
            }
            s = s.row(vec![
                cell(&k.name, Tone::Strong),
                cell(from.0, from.1),
                cell(needs, Tone::Dim),
                cell(&k.description, Tone::Normal),
            ]);
        }
        let mut sections = vec![s];
        if hidden > 0 {
            sections.push(Section::new("Hidden by your role").note(format!(
                "{hidden} skill(s) need functions your org role doesn't have."
            )));
        }
        if !problems.is_empty() {
            let mut p = Section::new("Couldn't load");
            for e in problems {
                p = p.row(vec![cell(e, Tone::Bad)]);
            }
            sections.push(p);
        }
        Panel {
            title: "skills".into(),
            subtitle: format!("{} loaded", shown.len()),
            sections,
            hints: vec![
                hint("hal skills show NAME", "read a skill"),
                hint(
                    &format!("{}/NAME/SKILL.md", path(user)),
                    "add your own (name, description, when, check)",
                ),
                hint(
                    "<repo>/.hal/skills/NAME/SKILL.md",
                    "a skill for everyone working in this repo",
                ),
            ],
        }
    }

    fn settings(&self) -> Panel {
        let cfg = self.cfg();
        let prof = crate::profile::load().ok().flatten().unwrap_or_default();
        let dep = crate::profile::current();
        let org = dep.is_org();
        let mut plan = Section::new("Plan");
        plan = if prof.org_server.is_some() {
            plan.choice(
                "plan",
                "plan",
                &["individual", "organization"],
                if org { "organization" } else { "individual" },
                "each keeps its own data; restart hal after switching",
            )
        } else {
            plan.kv(
                "plan",
                "individual · no restrictions, data on this machine",
                Tone::Strong,
            )
        };
        if org {
            plan = plan
                .kv(
                    "server",
                    prof.org_server
                        .clone()
                        .unwrap_or_else(|| "not joined yet".into()),
                    Tone::Accent,
                )
                .kv(
                    "role",
                    self.access.role.clone().unwrap_or_else(|| "?".into()),
                    Tone::Accent,
                )
                .kv("grants from", self.access.source, Tone::Dim);
            let off = self.access.off_list();
            if !off.is_empty() {
                plan = plan.kv("off for you", off.join(", "), Tone::Warn);
            }
            let hidden = self.access.hidden();
            if !hidden.is_empty() {
                plan = plan.kv("hidden", hidden.join(", "), Tone::Dim);
            }
        }
        let accent = hal_ui::theme::accent_label(prof.theme.accent);
        let mut accents: Vec<&str> = hal_ui::theme::ACCENTS.iter().map(|(n, _)| *n).collect();
        if !accents.contains(&accent.as_str()) {
            accents.push(&accent);
        }
        let look = Section::new("Appearance")
            .choice(
                "theme",
                "theme",
                &["dark", "light"],
                prof.theme.shade.label(),
                "",
            )
            .choice("accent", "accent", &accents, &accent, "");
        let claude = if crate::claude_available() {
            ("available", Tone::Good)
        } else {
            (
                "not set up · add a key in /model (ctrl+a, kind anthropic) or set ANTHROPIC_API_KEY",
                Tone::Dim,
            )
        };
        let backend = match cfg.backend.as_deref() {
            None => "auto",
            Some("claude" | "anthropic") => "anthropic",
            Some(_) => "local",
        };
        let local = cfg.local.base_url.clone().unwrap_or_default();
        let budget = cfg.budget_usd.map(|b| format!("{b}")).unwrap_or_default();
        let mut models = Section::new("Models")
            .choice(
                "backend",
                "backend",
                &["auto", "anthropic", "local"],
                backend,
                "auto: Claude when it's set up, else local",
            )
            .kv("Claude", claude.0, claude.1)
            .choice(
                "effort",
                "effort",
                &["default", "low", "medium", "high", "max"],
                cfg.anthropic.effort.as_deref().unwrap_or("default"),
                "how hard Claude thinks; applies now",
            )
            .text(
                "local server",
                "local_url",
                &local,
                if local.is_empty() {
                    "http://localhost:11434/v1 (Ollama default)"
                } else {
                    &local
                },
                "an OpenAI-compatible /v1 URL; empty: the Ollama default",
            )
            .choice(
                "escalation",
                "routing",
                &["on", "off"],
                if cfg.routing.enabled == Some(false) {
                    "off"
                } else {
                    "on"
                },
                "a local model hands hard tasks to Claude",
            )
            .choice(
                "escalate",
                "routing_auto",
                &["ask first", "automatically"],
                if cfg.routing.auto == Some(true) {
                    "automatically"
                } else {
                    "ask first"
                },
                "",
            )
            .text(
                "session budget",
                "budget",
                &budget,
                &if budget.is_empty() {
                    "none".to_string()
                } else {
                    format!("${budget}")
                },
                "USD a session may spend on Claude; empty: no limit",
            );
        let (servers, server) = helper_servers(&cfg.helpers);
        let names: Vec<&str> = servers.iter().map(String::as_str).collect();
        let model = cfg.helpers.model.clone().unwrap_or_default();
        models = models
            .choice(
                "helpers run on",
                "helpers_server",
                &names,
                &server,
                "for /batch helpers that only read",
            )
            .text(
                "helper model",
                "helpers_model",
                &model,
                if !model.is_empty() {
                    &model
                } else if cfg.helpers.is_empty() {
                    "the main model"
                } else {
                    "that server's default"
                },
                "a cheaper model for them; helpers that change files keep the main one",
            );
        if let Ok(eco) = crate::eco::Eco::load() {
            models = models.kv(
                "connections",
                format!("{} (/model, ctrl+a adds one)", eco.file.adapter.len()),
                Tone::Normal,
            );
        }
        let mode = cfg.mode.as_deref().unwrap_or("ask");
        let mode = match mode {
            "default" => "ask",
            "acceptEdits" | "edits" => "accept-edits",
            m => m,
        };
        let mut data = Section::new("Safety, data and privacy")
            .choice(
                "start in mode",
                "mode",
                &["ask", "accept-edits", "plan", "auto"],
                mode,
                "what HAL may do without asking (shift+tab switches it in a session)",
            )
            .choice(
                "sandbox",
                "sandbox",
                &["on", "off"],
                if cfg.sandbox.unwrap_or(true) {
                    "on"
                } else {
                    "off"
                },
                "commands run in bubblewrap",
            )
            .choice(
                "network in sandbox",
                "network",
                &["off", "allowed"],
                if cfg.allow_network.unwrap_or(false) {
                    "allowed"
                } else {
                    "off"
                },
                "off: only domains you approve, through HAL's proxy",
            );
        if self.access.can("research") {
            data = data.choice(
                "offer test cases",
                "offer_cases",
                &["on", "off"],
                if cfg.improve.offer_cases.unwrap_or(true) {
                    "on"
                } else {
                    "off"
                },
                "after a turn that taught something; saved only when you say so, on this machine",
            );
        }
        if org {
            data = data.choice(
                "session sync",
                "sync",
                &["on", "off"],
                if cfg.sync.sessions.unwrap_or(true) {
                    "on"
                } else {
                    "off"
                },
                "logs go to your org server",
            );
        } else {
            let embed = cfg.findings.embed_url.clone().unwrap_or_default();
            data = data
                .kv("sessions", "stay on this machine", Tone::Good)
                .kv(
                    "findings",
                    path(
                        std::env::var_os("HAL_FINDINGS_DB")
                            .map(PathBuf::from)
                            .or_else(|| {
                                crate::profile::data_dir(&dep).map(|d| d.join("findings.db"))
                            }),
                    ),
                    Tone::Normal,
                )
                .text(
                    "embeddings",
                    "embed_url",
                    &embed,
                    if embed.is_empty() {
                        "off (full-text search only)"
                    } else {
                        &embed
                    },
                    "an OpenAI-compatible /v1 URL for /embeddings, e.g. a local Ollama; empty: off",
                );
        }
        let files = Section::new("Files")
            .kv("profile", path(crate::profile::path()), Tone::Normal)
            .kv(
                "config",
                path(crate::config::user_config_path()),
                Tone::Normal,
            )
            .kv(
                "this repo",
                path(Some(self.ws.join(".hal/config.toml"))),
                Tone::Dim,
            )
            .kv(
                "plan config",
                path(crate::profile::config_dir(&dep)),
                Tone::Normal,
            )
            .kv(
                "plan data",
                path(crate::profile::data_dir(&dep)),
                Tone::Normal,
            );
        Panel {
            title: "settings".into(),
            subtitle: format!(
                "{} · changes save to your config",
                if org {
                    "organization plan"
                } else {
                    "individual plan"
                }
            ),
            sections: vec![plan, look, models, data, files],
            hints: vec![
                hint("/model", "pick a model or connect a provider"),
                hint(
                    "hal setup --mode organization --invite LINK",
                    "join an organization",
                ),
            ],
        }
    }

    fn apply_settings(&self, key: &str, v: &str) -> anyhow::Result<Applied> {
        use crate::config_edit::{set_bool, set_str};
        let on = v == "on";
        let saved = |what: &str| Ok(Applied::msg(format!("{what} {NEXT}")));
        match key {
            "theme" | "accent" => {
                let mut prof = crate::profile::load()?.unwrap_or_default();
                if key == "theme" {
                    prof.theme.shade = hal_ui::theme::Shade::parse(v)
                        .ok_or_else(|| anyhow::anyhow!("dark or light"))?;
                } else {
                    prof.theme.accent = hal_ui::theme::parse_accent(v)
                        .ok_or_else(|| anyhow::anyhow!("unknown accent {v}"))?;
                }
                crate::profile::save(&prof)?;
                hal_ui::theme::set(prof.theme);
                Ok(Applied::msg(format!("{key}: {v}")))
            }
            "plan" => {
                let mut prof = crate::profile::load()?.unwrap_or_default();
                prof.plan = if v == "organization" {
                    hal_ui::profile::Plan::Organization
                } else {
                    hal_ui::profile::Plan::Individual
                };
                crate::profile::save(&prof)?;
                Ok(Applied::msg(format!(
                    "switched to the {v} plan: restart hal to use it"
                )))
            }
            "backend" => {
                set_str(&["backend"], (v != "auto").then_some(v))?;
                saved(&format!("backend {v}"))
            }
            "effort" => {
                let e = (v != "default").then(|| v.to_string());
                set_str(&["anthropic", "effort"], e.as_deref())?;
                Ok(Applied {
                    message: format!("effort {v}, from this message on"),
                    effort: Some(e),
                })
            }
            "local_url" => {
                if !v.is_empty() && !v.starts_with("http://") && !v.starts_with("https://") {
                    anyhow::bail!("a URL starting with http:// or https://");
                }
                set_str(&["local", "base_url"], (!v.is_empty()).then_some(v))?;
                saved("local server saved,")
            }
            "routing" => {
                set_bool(&["routing", "enabled"], on)?;
                saved(&format!("escalation {v}"))
            }
            "routing_auto" => {
                set_bool(&["routing", "auto"], v == "automatically")?;
                saved(&format!("escalate {v}"))
            }
            "budget" => {
                if v.is_empty() {
                    crate::config_edit::set(&["budget_usd"], None)?;
                    return saved("no session budget");
                }
                let b: f64 = v
                    .trim_start_matches('$')
                    .parse()
                    .map_err(|_| anyhow::anyhow!("a number of dollars, e.g. 5"))?;
                if b <= 0.0 {
                    anyhow::bail!("more than 0, or empty for no limit");
                }
                crate::config_edit::set(&["budget_usd"], Some(toml_edit::value(b)))?;
                saved(&format!("budget ${b} a session"))
            }
            "helpers_server" => {
                let connection = v.strip_prefix(CONNECTION);
                let backend = (connection.is_none() && v != MAIN_SERVER).then_some(v);
                set_str(&["helpers", "provider"], connection)?;
                set_str(&["helpers", "backend"], backend)?;
                // A model name belongs to the server it was typed for.
                set_str(&["helpers", "model"], None)?;
                saved(&match (connection, backend) {
                    (None, None) => "helpers on the main model".to_string(),
                    _ => format!("read-only helpers on {v}, its default model"),
                })
            }
            "helpers_model" => {
                set_str(&["helpers", "model"], (!v.is_empty()).then_some(v))?;
                saved(&match v {
                    "" => "helper model cleared,".to_string(),
                    m => format!("read-only helpers on {m}"),
                })
            }
            "mode" => {
                crate::parse_mode(v)?;
                set_str(&["mode"], Some(v))?;
                saved(&format!("start in {v}"))
            }
            "sandbox" => {
                set_bool(&["sandbox"], on)?;
                if on {
                    saved("sandbox on")
                } else {
                    Ok(Applied::msg(format!(
                        "sandbox off {NEXT}: commands will run directly on this machine"
                    )))
                }
            }
            "network" => {
                set_bool(&["allow_network"], v == "allowed")?;
                saved(&format!("network {v}"))
            }
            "offer_cases" => {
                set_bool(&["improve", "offer_cases"], on)?;
                saved(&format!("offers of test cases {v}"))
            }
            "sync" => {
                set_bool(&["sync", "sessions"], on)?;
                saved(&format!("session sync {v}"))
            }
            "embed_url" => {
                if !v.is_empty() && !v.starts_with("http://") && !v.starts_with("https://") {
                    anyhow::bail!("a URL starting with http:// or https://");
                }
                set_str(&["findings", "embed_url"], (!v.is_empty()).then_some(v))?;
                saved(if v.is_empty() {
                    "embeddings off"
                } else {
                    "embeddings on"
                })
            }
            k => anyhow::bail!("unknown setting {k}"),
        }
    }

    async fn commons(&self, query: Option<String>) -> Panel {
        let q = query.unwrap_or_default().trim().to_string();
        if crate::profile::current().is_org() {
            return self.org_commons(&q).await;
        }
        let st = match crate::findings::open_default(&self.cfg, "").await {
            Ok(s) => s,
            Err(e) => {
                return Panel {
                    title: "your findings".into(),
                    sections: vec![
                        Section::new("Couldn't open the findings store").note(format!("{e:#}")),
                    ],
                    ..Default::default()
                };
            }
        };
        let all = st.list(false).await.unwrap_or_default();
        let words: Vec<String> = q
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let hits: Vec<&Value> = all
            .iter()
            .filter(|f| {
                let hay = format!(
                    "{} {} {}",
                    f["title"].as_str().unwrap_or(""),
                    f["summary"].as_str().unwrap_or(""),
                    f["tags"]
                )
                .to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect();
        let mut s = Section::new(if q.is_empty() {
            "Findings".to_string()
        } else {
            format!("Matching \"{q}\"")
        })
        .cols(&["finding", "status", "trust", "saved", "id"])
        .empty(if q.is_empty() {
            "No findings yet. When HAL establishes something worth keeping, it offers to save it (you approve each save)."
        } else {
            "Nothing matches. Try fewer words."
        });
        for f in &hits {
            let status = f["status"].as_str().unwrap_or("");
            let tone = match status {
                "verified" | "fresh" => Tone::Good,
                "stale" | "unverified" => Tone::Warn,
                "conflict" | "invalidated" => Tone::Bad,
                _ => Tone::Normal,
            };
            let id = f["id"].as_str().unwrap_or("").to_string();
            let mut items = vec![];
            if status != "invalidated" {
                items.push(item("mark verified: I checked it", None));
                items.push(item(
                    "retire it: it's wrong or out of date",
                    Some(format!(
                        "Retire \"{}\"? HAL stops using it; the ledger keeps the history.",
                        f["title"].as_str().unwrap_or("")
                    )),
                ));
            }
            let control = (!items.is_empty()).then(|| hal_tui::panels::Control::Menu {
                key: format!("finding\t{id}"),
                items,
            });
            let cells = vec![
                cell(f["title"].as_str().unwrap_or(""), Tone::Strong),
                cell(status, tone),
                cell(f["trust_label"].as_str().unwrap_or(""), Tone::Dim),
                cell(
                    f["recorded_at"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(10)
                        .collect::<String>(),
                    Tone::Dim,
                ),
                cell(id, Tone::Dim),
            ];
            s = match control {
                Some(c) => s.row_with(cells, c),
                None => s.row(cells),
            };
        }
        let mut sections = vec![s];
        if q.is_empty() {
            let log = st.ledger(8).await.unwrap_or_default();
            let mut l = Section::new("Recent activity").cols(&["when", "what", "finding"]);
            for e in log {
                l = l.row(vec![
                    cell(
                        e["at"]
                            .as_str()
                            .unwrap_or("")
                            .replace('T', " ")
                            .chars()
                            .take(16)
                            .collect::<String>(),
                        Tone::Dim,
                    ),
                    cell(e["action"].as_str().unwrap_or(""), Tone::Accent),
                    cell(e["finding"].as_str().unwrap_or(""), Tone::Dim),
                ]);
            }
            sections.push(l.empty("nothing yet"));
        }
        Panel {
            title: "your findings".into(),
            subtitle: format!("{} on this machine", all.len()),
            sections,
            hints: vec![
                hint(
                    "/commons WORDS",
                    "filter by words in the title, summary or tags",
                ),
                hint("hal findings show ID", "read one in full"),
                hint(
                    "hal findings verify ID | invalidate ID",
                    "re-check or retire one",
                ),
                hint("hal findings lint", "find stale or conflicting findings"),
            ],
        }
    }

    async fn org_commons(&self, q: &str) -> Panel {
        let hints = vec![
            hint("/commons WORDS", "search the org Commons"),
            hint("hal findings", "(individual plan) your local findings"),
        ];
        if q.is_empty() {
            return Panel {
                title: "org Commons".into(),
                subtitle: "search".into(),
                sections: vec![Section::new("Search the Commons").note(
                    "Type /commons followed by what you're looking for, e.g. /commons tokenizer eval. The org server ranks findings by meaning and by repo.",
                )],
                hints,
            };
        }
        let Some(client) = crate::gateway::CommonsClient::from_login("") else {
            return Panel {
                title: "org Commons".into(),
                sections: vec![
                    Section::new("Not logged in")
                        .note("Run `hal login` to reach your org's server."),
                ],
                hints,
                ..Default::default()
            };
        };
        use hal_tools::commons::CommonsApi;
        let r = client
            .search(serde_json::json!({"query": q, "limit": 20}))
            .await;
        let mut s = Section::new(format!("Matching \"{q}\""))
            .cols(&["finding", "status", "trust", "match"])
            .empty("Nothing matches.");
        match r {
            Err(e) => s = s.note(format!("couldn't search: {e}")),
            Ok(v) => {
                for f in v["candidates"].as_array().into_iter().flatten() {
                    s = s.row(vec![
                        cell(f["title"].as_str().unwrap_or(""), Tone::Strong),
                        cell(f["status"].as_str().unwrap_or(""), Tone::Normal),
                        cell(f["trust_label"].as_str().unwrap_or(""), Tone::Dim),
                        cell(f["match"].as_str().unwrap_or(""), Tone::Dim),
                    ]);
                }
            }
        }
        Panel {
            title: "org Commons".into(),
            subtitle: String::new(),
            sections: vec![s],
            hints,
        }
    }

    async fn mcp(&self) -> Panel {
        let servers = crate::mcp_cmd::status(&self.cfg()).await;
        let mut sections = vec![];
        if servers.is_empty() {
            sections.push(Section::new("No MCP servers yet").note(
                "An MCP server gives HAL more tools: a program on this machine, or a remote service like Linear or Notion. Add one below, then trust it once you've read what its tools do: HAL blocks any tool whose definition changes after that.",
            ));
        }
        for s in servers {
            let mut sec = Section::new(s.name.clone()).note(match s.auth {
                Some(a) => format!("{} · {a}", s.command),
                None => s.command.clone(),
            });
            let mut items = vec![];
            match s.tools {
                Err(_) if s.needs_login => {
                    sec = sec.row(vec![cell("needs you to sign in", Tone::Warn)]);
                    items.push(item(SIGN_IN, None));
                }
                Err(e) => sec = sec.row(vec![cell(format!("✗ {e}"), Tone::Bad)]),
                Ok(tools) => {
                    let untrusted = tools.iter().filter(|(_, st)| *st != "trusted").count();
                    if untrusted > 0 {
                        items.push(item(
                            "trust its tools",
                            Some(format!(
                                "Trust the {} tool(s) {} offers now? HAL pins their definitions and blocks any that later change.",
                                tools.len(),
                                s.name
                            )),
                        ));
                    }
                    sec = sec.cols(&["tool", "state"]).empty("lists no tools");
                    for (t, st) in tools {
                        let tone = match st {
                            "trusted" => Tone::Good,
                            "not trusted yet" => Tone::Warn,
                            _ => Tone::Bad,
                        };
                        sec = sec.row(vec![cell(t, Tone::Strong), cell(st, tone)]);
                    }
                }
            }
            if s.remote && s.auth.is_some() {
                if !s.needs_login && s.auth == Some("signed in") {
                    items.push(item(SIGN_IN, None));
                }
                items.push(item(
                    "forget its key or sign-in",
                    Some(format!("Forget how HAL signs in to {}?", s.name)),
                ));
            }
            items.push(item(
                "remove it from your config",
                Some(format!(
                    "Remove the MCP server {} from your config?",
                    s.name
                )),
            ));
            sec = sec.row_with(
                vec![cell("› actions", Tone::Accent)],
                hal_tui::panels::Control::Menu {
                    key: format!("server\t{}", s.name),
                    items,
                },
            );
            sections.push(sec);
        }
        sections.push(Section::new("Add").form(
            "+ add a server",
            "add",
            "add an MCP server",
            vec![
                field("name", "what to call it, e.g. docs"),
                field(
                    "URL or command",
                    "https://mcp.linear.app/mcp, or npx -y some-mcp-server ~/notes",
                ),
                field(
                    "API key",
                    "remote servers only; leave empty to sign in with your browser",
                )
                .secret(),
            ],
        ));
        Panel {
            title: "MCP servers".into(),
            subtitle: "your config · HAL uses trusted tools from your next message".into(),
            sections,
            hints: vec![hint(
                "hal mcp list",
                "each tool's description, before you trust it",
            )],
        }
    }

    /// Research runs, newest first, or (`improve`) the runs that tune HAL itself.
    fn research(&self, improve: bool) -> Panel {
        use crate::research::Outcome;
        let mut sections = vec![];
        let mut runs = crate::research::runs();
        runs.retain(|r| r.spec.suite.is_some() == improve);
        if improve {
            let mut start = vec![item(
                "start",
                Some("Start practising in the background with the model from your settings? Up to 5 rounds and $5.".into()),
            )];
            if let Some(host) = crate::improve::claude_as_coach(&self.cfg()) {
                start.push(item(
                    CLAUDE_COACH,
                    Some(format!("Your local model practises and Claude writes its lessons. The practice tasks that fail, and what HAL said in them, are sent to {host}. Up to 5 rounds and $5. Start?")),
                ));
            }
            sections.push(
                Section::new("Practice")
                    .note("HAL works through test cases, reads what went wrong, and rewrites its playbook: the short lessons it follows on this model. It keeps a playbook only if more cases pass than luck explains, and you decide whether to use it.")
                    .row_with(
                        vec![cell("› start a run", Tone::Accent)],
                        hal_tui::panels::Control::Menu {
                            key: "start".into(),
                            items: start,
                        },
                    ),
            );
            for (model, lessons) in crate::improve::all_accepted() {
                let mut s = Section::new(format!("In use on {model}"));
                for l in lessons {
                    s = s.kv("", l, Tone::Normal);
                }
                sections.push(s.row_with(
                    vec![cell("› actions", Tone::Accent)],
                    hal_tui::panels::Control::Menu {
                        key: format!("lessons\t{model}"),
                        items: vec![item(
                            "undo",
                            Some("Go back to the playbook from before the last change?".into()),
                        )],
                    },
                ));
            }
            let mut s = Section::new("Your test cases").empty(
                "None yet. HAL offers one after a turn that taught it something; `hal improve case` makes one by hand.",
            );
            for c in crate::improve::own_cases() {
                let side = if c.held { "held back" } else { "practice" };
                s = s.row_with(
                    vec![
                        cell(c.name.clone(), Tone::Accent),
                        cell(side, Tone::Dim),
                        cell(crate::eco::trunc(&c.check, 50), Tone::Normal),
                    ],
                    hal_tui::panels::Control::Menu {
                        key: format!("case\t{}", c.name),
                        items: vec![item(
                            "delete",
                            Some(format!(
                                "Delete the case {}? It isn't kept anywhere else.",
                                c.name
                            )),
                        )],
                    },
                );
            }
            sections.push(s);
        } else if runs.is_empty() {
            sections.push(Section::new("No research runs yet").note(
                "Type /research and a goal that has a number, e.g. \"/research make the parser faster\". HAL works out how to score it and asks you before starting. Then it tries one change after another on its own, and keeps only what beats the score by more than the noise.",
            ));
        }
        for r in runs.iter().take(10) {
            let status = r.status();
            let tone = match status {
                "running" => Tone::Accent,
                "finished" => Tone::Good,
                "failed" => Tone::Bad,
                _ => Tone::Warn,
            };
            let mut s = Section::new(r.state.id.clone()).note(format!(
                "{} · {}",
                r.spec.goal,
                r.state.repo.display()
            ));
            s = match status {
                "running" => s
                    .kv("status", status, tone)
                    .kv("now", r.doing(), Tone::Normal),
                _ => s.kv("status", format!("{status} {}", r.state.now), tone),
            };
            if let Some(o) = r.outlook().filter(|_| status == "running") {
                s = s.kv("", o, Tone::Dim);
            }
            if let Some(c) = &r.spec.coach {
                s = s.kv("", c.line(), Tone::Normal);
            }
            for l in r.result() {
                s = s.kv("", l, Tone::Normal);
            }
            for a in r.attempts.iter().rev().take(12).rev() {
                let tone = match a.outcome {
                    Outcome::Kept => Tone::Good,
                    Outcome::Discarded | Outcome::NoChange => Tone::Dim,
                    _ => Tone::Warn,
                };
                let score = a.score.map(|x| format!(" {x:.4}")).unwrap_or_default();
                s = s.kv(
                    &format!("round {}", a.round),
                    format!("{}{score} · {}", a.outcome.label(), a.change),
                    tone,
                );
            }
            let mut items = match status {
                "running" => vec![
                    item("refresh", None),
                    item(
                        "stop it",
                        Some("Stop this run? Its best result so far is kept.".into()),
                    ),
                ],
                "interrupted" => vec![
                    item("resume it", None),
                    item("forget it", Some("Delete this run's record?".into())),
                ],
                _ => vec![item(
                    "forget it",
                    Some("Delete this run's record? Its branch stays.".into()),
                )],
            };
            if improve && status == "finished" && matches!(r.state.confirmed, Some((_, _, true))) {
                items.insert(
                    0,
                    item(
                        "use it",
                        Some("Use this playbook from your next session on?".into()),
                    ),
                );
            }
            sections.push(s.row_with(
                vec![cell("› actions", Tone::Accent)],
                hal_tui::panels::Control::Menu {
                    key: format!("run\t{}", r.state.id),
                    items,
                },
            ));
        }
        Panel {
            title: if improve { "Improve HAL" } else { "Research" }.into(),
            subtitle: "scored runs on this machine".into(),
            sections,
            hints: if improve {
                vec![
                    hint("/case", "keep the last turn that taught HAL something"),
                    hint("hal improve case", "add a test case by hand"),
                    hint("hal improve start --help", "cases, target, budget"),
                ]
            } else {
                vec![
                    hint("/research <goal>", "set up a new run"),
                    hint("hal research show ID", "every attempt, with errors"),
                ]
            },
        }
    }

    /// Connections: model servers, other agents, data services.
    fn eco(&self) -> Panel {
        use hal_proto::verdict::Verdict;
        let mut sections = vec![];
        let manage = self.access.can("eco.manage");
        match crate::eco::Eco::load() {
            Err(e) => sections.push(
                Section::new("Couldn't read your connections")
                    .row(vec![cell(format!("{e:#}"), Tone::Bad)]),
            ),
            Ok(eco) => {
                if eco.file.adapter.is_empty() {
                    sections.push(Section::new("No connections yet").note(
                        "Connect model servers, other agents (Claude Code, Codex, or your own over HTTP) and data services. HAL can then ask them, with your approval for each call.",
                    ));
                }
                let learned = eco.learned();
                for (n, a) in &eco.file.adapter {
                    let (v, why) = eco.status(n);
                    let tone = match v {
                        Verdict::Pass => Tone::Good,
                        Verdict::Fail => Tone::Bad,
                        _ => Tone::Warn,
                    };
                    let mut s = Section::new(format!("{n} · {}", a.kind.label()));
                    if let Some(note) = &a.note {
                        s = s.note(note.clone());
                    }
                    if let Some(u) = eco.url(n) {
                        // A query can hold a key.
                        let u = u.split(['?', '#']).next().unwrap_or("").to_string();
                        s = s.kv("address", u, Tone::Normal);
                    }
                    let l = learned.get(n);
                    let evidence = l
                        .filter(|l| v != Verdict::Pass && l.config_hash == eco.config_hash(n))
                        .map(|l| format!(": {}", crate::eco::trunc(&l.check.evidence, 160)))
                        .unwrap_or_default();
                    s = s.kv("status", format!("{} · {why}{evidence}", v.as_str()), tone);
                    if let Some(l) = l.filter(|l| !l.models.is_empty()) {
                        s = s.kv(
                            "models",
                            format!("{} (/model picks one)", l.models.len()),
                            Tone::Normal,
                        );
                    }
                    let mut items = vec![item("test it", None)];
                    if manage {
                        items.push(item(
                            "remove it",
                            Some(format!("Remove {n} and its saved key?")),
                        ));
                    }
                    sections.push(s.row_with(
                        vec![cell("› actions", Tone::Accent)],
                        hal_tui::panels::Control::Menu {
                            key: format!("conn\t{n}"),
                            items,
                        },
                    ));
                }
            }
        }
        if manage {
            let kinds: Vec<&str> = KINDS.iter().map(|k| k.label()).collect();
            sections.push(Section::new("Add").form(
                "+ add a connection",
                "add",
                "add a connection",
                vec![
                    field("name", "what to call it, e.g. lab"),
                    field(
                        "kind",
                        "openai fits vLLM, LM Studio, OpenRouter · agent and data are your own HTTP services",
                    )
                    .options(&kinds),
                    field("URL", "empty for claude-code and codex; ollama defaults to this machine"),
                    field("API key", "only if it needs one").secret(),
                    field("model", "the default model, optional"),
                    field("note", "what it's for; the agent sees this"),
                    field(
                        "agent protocol",
                        "agent kind only: OpenAI chat, or plain JSON in and out",
                    )
                    .options(&["openai-chat", "json"]),
                    field("request field", "json agents: where the question goes, e.g. message"),
                    field("response field", "json agents: where the answer is, e.g. reply"),
                ],
            ));
        }
        Panel {
            title: "Connections".into(),
            subtitle: "this plan's ecosystem · HAL uses changes from your next message".into(),
            sections,
            hints: vec![
                hint("/mcp", "servers that give HAL more tools"),
                hint("hal eco ask NAME \"…\"", "ask one yourself"),
            ],
        }
    }

    async fn apply_eco(&self, key: &str, values: &[String]) -> anyhow::Result<Applied> {
        let get = |i: usize| {
            values
                .get(i)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let mut eco = crate::eco::Eco::load()?;
        if key == "add" {
            self.access.require("eco.manage", "adding connections")?;
            let name = get(0).unwrap_or_default();
            if eco.file.adapter.contains_key(&name) {
                anyhow::bail!("there's already a connection named {name}");
            }
            let kind = get(1).unwrap_or_default();
            let kind = *KINDS
                .iter()
                .find(|k| k.label() == kind)
                .ok_or_else(|| anyhow::anyhow!("pick a kind"))?;
            let agent = kind == Kind::Agent;
            let json = agent && get(6).as_deref() == Some("json");
            eco.add(
                &name,
                crate::eco::Adapter {
                    kind,
                    url: get(2),
                    key_env: None,
                    model: get(4),
                    protocol: get(6).filter(|_| agent),
                    request_field: get(7).filter(|_| json),
                    response_field: get(8).filter(|_| json),
                    note: get(5),
                },
                get(3).as_deref(),
            )?;
            return Ok(Applied::msg(format!(
                "added {name}; HAL can use it from your next message. Test it to check it works"
            )));
        }
        let Some(name) = key.strip_prefix("conn\t") else {
            anyhow::bail!("unknown change {key}");
        };
        match get(0).as_deref() {
            Some("test it") => {
                let l = eco.test_and_record(name, &self.cfg()).await?;
                let msg = format!(
                    "{name}: {} · {}",
                    l.check.verdict.as_str(),
                    l.check.evidence
                );
                if l.check.verdict == hal_proto::verdict::Verdict::Fail {
                    anyhow::bail!(msg);
                }
                Ok(Applied::msg(msg))
            }
            Some("remove it") => {
                self.access.require("eco.manage", "removing connections")?;
                eco.remove(name)?;
                Ok(Applied::msg(format!("removed {name}")))
            }
            o => anyhow::bail!("unknown action {o:?}"),
        }
    }

    async fn apply_mcp(&self, key: &str, values: &[String]) -> anyhow::Result<Applied> {
        let get = |i: usize| {
            values
                .get(i)
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        if key == "add" {
            let (name, line, key) = (get(0), get(1), get(2));
            let mut s = hal_tools::mcp::ServerCfg::default();
            if line.starts_with("https://") || line.starts_with("http://") {
                s.url = Some(line);
            } else {
                if !key.is_empty() {
                    anyhow::bail!("a key goes with a remote server's URL, not a command");
                }
                let mut parts = crate::config_edit::split_args(&line).into_iter();
                s.command = parts.next().unwrap_or_default();
                s.args = parts.collect();
            }
            crate::mcp_cmd::add(&name, &s, Some(key.as_str()).filter(|k| !k.is_empty()))?;
            return Ok(Applied::msg(format!(
                "added {name}: sign in if it asks, then trust it once you've read its tools"
            )));
        }
        let Some(server) = key.strip_prefix("server\t") else {
            anyhow::bail!("unknown change {key}");
        };
        match get(0).as_str() {
            "trust its tools" => {
                let n = crate::mcp_cmd::trust(&self.cfg(), server).await?;
                Ok(Applied::msg(format!(
                    "trusted {n} tool(s) from {server}; HAL loads them now"
                )))
            }
            SIGN_IN => {
                crate::mcp_cmd::login_quiet(&self.cfg(), server).await?;
                Ok(Applied::msg(format!(
                    "signed in to {server}: trust its tools once you've read them"
                )))
            }
            "forget its key or sign-in" => {
                crate::mcp_cmd::logout(server)?;
                Ok(Applied::msg(format!("forgot how to sign in to {server}")))
            }
            "remove it from your config" => {
                crate::mcp_cmd::remove(server)?;
                Ok(Applied::msg(format!("removed {server}")))
            }
            o => anyhow::bail!("unknown action {o}"),
        }
    }

    async fn chiya(&self) -> Panel {
        let hints = vec![
            hint(
                "hal jobs add NAME --prompt … --repo …",
                "define a job (add --cron for a schedule)",
            ),
            hint("hal jobs run NAME", "queue a run now"),
            hint("hal attach RUN", "follow a run as it happens"),
            hint("hal jobs inbox", "results since you last looked"),
        ];
        if !crate::profile::current().is_org() {
            return Panel {
                title: "background jobs".into(),
                subtitle: String::new(),
                sections: vec![org_only("Unattended jobs and their runners")],
                hints,
            };
        }
        let mut s = Section::new("Your team's jobs")
            .cols(&["job", "schedule", "budget", "last run"])
            .empty("No jobs yet.");
        match crate::jobs::list().await {
            Err(e) => s = s.note(format!("couldn't reach the server: {e:#}")),
            Ok(rows) => {
                for j in rows {
                    let last = &j["last_run"];
                    let (txt, tone) = if last.is_null() {
                        ("never run".to_string(), Tone::Dim)
                    } else {
                        let st = last["status"].as_str().unwrap_or("").to_string();
                        let tone = match st.as_str() {
                            "succeeded" | "done" | "pass" => Tone::Good,
                            "failed" | "error" => Tone::Bad,
                            _ => Tone::Accent,
                        };
                        (st, tone)
                    };
                    let name = format!(
                        "{}{}",
                        j["name"].as_str().unwrap_or(""),
                        if j["enabled"] == false {
                            " (disabled)"
                        } else {
                            ""
                        }
                    );
                    let job = j["name"].as_str().unwrap_or("").to_string();
                    let mut items = vec![item("run it now", None)];
                    if j["enabled"] != false && !j["cron"].is_null() {
                        items.push(item(
                            "stop its schedule",
                            Some(format!("Stop {job} running on its schedule?")),
                        ));
                    }
                    s = s.row_with(
                        vec![
                            cell(name, Tone::Strong),
                            cell(j["cron"].as_str().unwrap_or("on demand"), Tone::Normal),
                            cell(
                                format!("${:.2}", j["budget_usd"].as_f64().unwrap_or(0.0)),
                                Tone::Dim,
                            ),
                            cell(txt, tone),
                        ],
                        hal_tui::panels::Control::Menu {
                            key: format!("job\t{job}"),
                            items,
                        },
                    );
                }
            }
        }
        Panel {
            title: "background jobs".into(),
            subtitle: String::new(),
            sections: vec![s],
            hints,
        }
    }

    async fn admin(&self) -> Panel {
        if !crate::profile::current().is_org() {
            return Panel {
                title: "admin".into(),
                subtitle: String::new(),
                sections: vec![org_only("Users, roles and budgets")],
                hints: vec![],
            };
        }
        let hints = vec![
            hint("hal admin user add EMAIL --role ROLE", "add someone"),
            hint(
                "hal admin role set ROLE FUNCTION on|off|hidden",
                "change what a role may use",
            ),
            hint(
                "the web console",
                "the same, in a browser: /console on your server",
            ),
        ];
        let roles_v = crate::gateway::admin_get("/admin/roles").await.ok();
        let role_names: Vec<String> = roles_v
            .as_ref()
            .and_then(|v| v["roles"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|r| r["name"].as_str().map(str::to_string))
            .collect();
        let mut users = Section::new("Users")
            .note("Select someone and press ←→ to change their role.")
            .cols(&["email", "role", "teams", ""])
            .empty("No users.");
        match crate::gateway::admin_get("/admin/users").await {
            Err(e) => {
                return Panel {
                    title: "admin".into(),
                    subtitle: String::new(),
                    sections: vec![Section::new("Can't open admin").note(format!(
                        "{e:#}\nOnly admins can; others see their role in /settings."
                    ))],
                    hints,
                };
            }
            Ok(v) => {
                for u in v.as_array().into_iter().flatten() {
                    let email = u["email"].as_str().unwrap_or("").to_string();
                    let role = u["role"].as_str().unwrap_or("").to_string();
                    let control =
                        (!role_names.is_empty()).then(|| hal_tui::panels::Control::Choice {
                            key: format!("role\t{email}"),
                            options: role_names.clone(),
                            current: role_names.iter().position(|r| *r == role).unwrap_or(0),
                        });
                    users.rows.push(hal_tui::panels::Row {
                        control,
                        cells: vec![
                            cell(&email, Tone::Strong),
                            cell(&role, Tone::Accent),
                            cell(u["teams"].as_str().unwrap_or(""), Tone::Normal),
                            cell(
                                if u["disabled"].as_bool() == Some(true) {
                                    "disabled"
                                } else {
                                    ""
                                },
                                Tone::Warn,
                            ),
                        ],
                    });
                }
            }
        }
        let mut roles = Section::new("Roles").cols(&["role", "people", "", "description"]);
        if let Some(v) = roles_v {
            for r in v["roles"].as_array().into_iter().flatten() {
                roles = roles.row(vec![
                    cell(r["name"].as_str().unwrap_or(""), Tone::Strong),
                    cell(r["users"].to_string(), Tone::Normal),
                    cell(
                        if r["builtin"] == true { "built in" } else { "" },
                        Tone::Dim,
                    ),
                    cell(r["description"].as_str().unwrap_or(""), Tone::Normal),
                ]);
            }
        }
        Panel {
            title: "admin".into(),
            subtitle: String::new(),
            sections: vec![users, roles],
            hints,
        }
    }
}

impl CliPanels {
    async fn apply_commons(&self, key: &str, what: &str) -> anyhow::Result<Applied> {
        let Some(id) = key.strip_prefix("finding\t") else {
            anyhow::bail!("unknown change {key}");
        };
        let st = crate::findings::open_default(&self.cfg(), "").await?;
        let ok = if what.starts_with("mark verified") {
            st.verify(id, "checked by you in /commons", None).await?
        } else {
            st.invalidate(id, "retired by you in /commons").await?
        };
        if !ok {
            anyhow::bail!("that finding can't be changed that way (already retired?)");
        }
        Ok(Applied::msg(if what.starts_with("mark") {
            "marked verified".to_string()
        } else {
            "retired".to_string()
        }))
    }

    async fn apply_chiya(&self, key: &str, what: &str) -> anyhow::Result<Applied> {
        let Some(job) = key.strip_prefix("job\t") else {
            anyhow::bail!("unknown change {key}");
        };
        if what == "run it now" {
            let run = crate::jobs::run_now(job).await?;
            Ok(Applied::msg(format!("queued {job}: hal attach {run}")))
        } else {
            crate::jobs::disable(job).await?;
            Ok(Applied::msg(format!(
                "{job} won't run on its schedule any more"
            )))
        }
    }

    async fn apply_admin(&self, key: &str, role: &str) -> anyhow::Result<Applied> {
        let Some(email) = key.strip_prefix("role\t") else {
            anyhow::bail!("unknown change {key}");
        };
        crate::gateway::admin_set_role(email, role).await?;
        Ok(Applied::msg(format!("{email} is now {role}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn verify_panel_sets_up_and_edits_a_repos_checks() {
        let ws = tempfile::tempdir().unwrap();
        std::fs::write(
            ws.path().join("pyproject.toml"),
            "[tool.pytest.ini_options]\n",
        )
        .unwrap();
        let p = CliPanels::new(
            ws.path().to_path_buf(),
            FileConfig::default(),
            Access::individual(),
            Default::default(),
        );
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let panel = p.panel("verify", None).await;
        assert!(panel.sections.iter().any(|s| s.heading == "No checks yet"));
        p.apply("verify", "init", vec![]).await.unwrap();
        p.apply("verify", "add_check", v(&["runtime", "./smoke.sh"]))
            .await
            .unwrap();
        assert!(
            p.apply("verify", "add_check", v(&["runtime", "./smoke.sh"]))
                .await
                .is_err()
        );
        p.apply("verify", "attempts", v(&["2"])).await.unwrap();
        // A rule that wouldn't catch its own example is refused.
        let e = p
            .apply(
                "verify",
                "add_rule",
                v(&["no-print", "print\\(", "use logging", "log(x)", ""]),
            )
            .await
            .unwrap_err();
        assert!(e.contains("doesn't match"), "{e}");
        p.apply(
            "verify",
            "add_rule",
            v(&["no-print", "print\\(", "use logging", "print(x)", "src/**"]),
        )
        .await
        .unwrap();
        p.apply(
            "verify",
            "add_feature",
            v(&[
                "login",
                "POST /login",
                "src/auth/**",
                "pytest -q tests/test_login.py",
            ]),
        )
        .await
        .unwrap();
        let pl = hal_tools::verify::Pipeline::load(ws.path(), None);
        assert!(pl.problems.is_empty(), "{:?}", pl.problems);
        assert_eq!(pl.runtime, ["./smoke.sh"]);
        assert_eq!(pl.max_attempts, 2);
        assert_eq!(pl.rules.rule[0].paths, ["src/**"]);
        assert_eq!(pl.features[0].name, "login");
        // The starter comments survive the edits.
        let vt = std::fs::read_to_string(ws.path().join(".hal/verify.toml")).unwrap();
        assert!(vt.contains("# HAL runs these"), "{vt}");
        // Every row with a check can remove it.
        let panel = p.panel("verify", None).await;
        let removable = panel
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .filter(|r| matches!(&r.control, Some(hal_tui::panels::Control::Action { key, .. }) if key.starts_with("rm_")))
            .count();
        assert_eq!(removable, 4, "pytest -q, ./smoke.sh, the rule, the feature");
        p.apply("verify", "rm_check\truntime\t./smoke.sh", vec![])
            .await
            .unwrap();
        p.apply("verify", "rm_rule\tno-print", vec![])
            .await
            .unwrap();
        p.apply("verify", "rm_feature\tlogin", vec![])
            .await
            .unwrap();
        let pl = hal_tools::verify::Pipeline::load(ws.path(), None);
        assert!(pl.runtime.is_empty() && pl.rules.rule.is_empty() && pl.features.is_empty());
        assert!(p.apply("verify", "rm_rule\tnope", vec![]).await.is_err());
    }

    #[tokio::test]
    async fn connections_are_added_and_removed_from_the_panel() {
        let ws = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: only `Eco::load` reads it, through std.
        unsafe { std::env::set_var("HAL_ECO_DIR", dir.path()) };
        let p = CliPanels::new(
            ws.path().to_path_buf(),
            FileConfig::default(),
            Access::individual(),
            Default::default(),
        );
        let form = |kind: &str, url: &str| -> Vec<String> {
            ["lab", kind, url, "s3cret", "", "GPU box", "json", "q", "a"]
                .map(String::from)
                .to_vec()
        };
        assert!(p.apply("eco", "add", form("agent", "")).await.is_err());
        p.apply("eco", "add", form("agent", "http://lab/chat?token=t0p"))
            .await
            .unwrap();
        assert!(
            p.apply("eco", "add", form("agent", "http://x"))
                .await
                .is_err()
        );
        let shown = format!("{:?}", p.panel("eco", None).await);
        assert!(shown.contains("GPU box") && shown.contains("http://lab/chat"));
        assert!(!shown.contains("s3cret") && !shown.contains("t0p"));
        let eco = crate::eco::Eco::load().unwrap();
        assert_eq!(eco.key("lab").as_deref(), Some("s3cret"));
        assert_eq!(eco.file.adapter["lab"].request_field.as_deref(), Some("q"));
        p.apply("eco", "conn\tlab", vec!["remove it".into()])
            .await
            .unwrap();
        let eco = crate::eco::Eco::load().unwrap();
        assert!(eco.file.adapter.is_empty() && eco.key("lab").is_none());
        // Model servers only: other kinds don't keep an agent's fields.
        p.apply("eco", "add", form("openai", "http://lab/v1"))
            .await
            .unwrap();
        let eco = crate::eco::Eco::load().unwrap();
        assert_eq!(eco.file.adapter["lab"].protocol, None);
        unsafe { std::env::remove_var("HAL_ECO_DIR") };
    }

    #[tokio::test]
    async fn every_panel_renders_without_panicking() {
        let ws = tempfile::tempdir().unwrap();
        let p = CliPanels::new(
            ws.path().to_path_buf(),
            FileConfig::default(),
            Access::individual(),
            Default::default(),
        );
        let (servers, now) = helper_servers(&crate::config::HelpersCfg {
            provider: Some("removed".into()),
            ..Default::default()
        });
        assert!(servers.contains(&now) && now == "connection: removed");
        for name in [
            "skills", "settings", "commons", "mcp", "eco", "research", "improve", "study", "chiya",
            "admin", "verify",
        ] {
            let panel = p.panel(name, None).await;
            assert!(!panel.sections.is_empty(), "{name} is empty");
            let mut v = hal_tui::panels::View::new(name);
            v.panel = Some(panel);
            let mut t = hal_ui::term::Term::new(110, 40);
            v.draw(&mut t);
            if std::env::var_os("SHOW_PANELS").is_some() {
                for y in 0..40 {
                    println!("{}", t.row_text(y));
                }
            }
        }
    }
}
