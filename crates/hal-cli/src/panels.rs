//! The TUI's live panels: `/skills`, `/settings`, `/commons`, `/mcp`,
//! `/chiya` and `/admin`, filled from the same places the `hal` commands
//! read. Org-only data says so on the individual plan instead of showing
//! anything made up.

use crate::access::Access;
use crate::config::FileConfig;
use async_trait::async_trait;
use hal_tui::panels::{Panel, PanelSource, Section, Tone, cell};
use serde_json::Value;
use std::path::PathBuf;

pub struct CliPanels {
    ws: PathBuf,
    cfg: FileConfig,
    access: Access,
}

impl CliPanels {
    pub fn new(ws: PathBuf, cfg: FileConfig, access: Access) -> Self {
        Self { ws, cfg, access }
    }
}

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
            "chiya" => self.chiya().await,
            "admin" => self.admin().await,
            "verify" => self.verify(),
            _ => Panel::default(),
        }
    }
}

impl CliPanels {
    fn verify(&self) -> Panel {
        use hal_tools::verify::Pipeline;
        let p = Pipeline::load(&self.ws, self.cfg.test_cmd.as_deref());
        let mut sections = vec![];
        if !p.problems.is_empty() {
            let mut s = Section::new("Couldn't read");
            for e in &p.problems {
                s = s.row(vec![cell(e, Tone::Bad)]);
            }
            sections.push(s);
        }
        if p.is_empty() {
            sections.push(Section::new("No checks yet").note(
                "Nothing verifies what HAL changes in this repo, so unattended runs are refused. `hal verify init` writes .hal/verify.toml from the lint and test setup it finds.",
            ));
        } else {
            let mut layers = Section::new(format!(
                "Run cheapest first, up to {} attempt(s) per turn",
                p.max_attempts
            ))
            .cols(&["layer", "check"]);
            let mut add = |layer: &str, check: String, tone: Tone| {
                layers = std::mem::take(&mut layers)
                    .row(vec![cell(layer, Tone::Accent), cell(check, tone)]);
            };
            for r in &p.rules.rule {
                add(
                    "rules",
                    format!("{} · /{}/ · {}", r.id, r.pattern, r.message),
                    Tone::Normal,
                );
            }
            for b in &p.rules.ban_import {
                add(
                    "rules",
                    format!("{} may not import /{}/ · {}", b.from, b.pattern, b.message),
                    Tone::Normal,
                );
            }
            if p.rules.comments.added.as_deref() == Some("deny") {
                add("rules", "no new comment lines".into(), Tone::Normal);
            }
            for c in &p.static_ {
                add("static", c.clone(), Tone::Normal);
            }
            for c in &p.tests {
                add("tests", c.clone(), Tone::Normal);
            }
            for f in &p.features {
                add(
                    "feature",
                    format!(
                        "{} · {} · when {} changes",
                        f.name,
                        f.proof,
                        f.paths.join(", ")
                    ),
                    Tone::Normal,
                );
            }
            for c in &p.runtime {
                add("runtime", c.clone(), Tone::Normal);
            }
            add(
                "you",
                "review, when a layer still fails after the attempts".into(),
                Tone::Dim,
            );
            sections.push(layers);
        }
        Panel {
            title: "verification".into(),
            subtitle: ".hal/ in this repo".into(),
            sections,
            hints: vec![
                hint("hal verify init", "set up checks from what the repo has"),
                hint("hal verify run", "run them on your uncommitted changes"),
                hint(
                    "hal verify rule ID --pattern … --message …",
                    "correct once, lint forever",
                ),
                hint(
                    ".hal/features.toml",
                    "the feature map: what proves each feature works",
                ),
            ],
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
        let prof = crate::profile::load().ok().flatten().unwrap_or_default();
        let dep = crate::profile::current();
        let org = dep.is_org();
        let accent = hal_ui::theme::ACCENTS
            .iter()
            .find(|(_, c)| *c == prof.theme.accent)
            .map(|(n, _)| n.to_string())
            .unwrap_or_else(|| "custom".into());
        let mut plan = Section::new("Plan").kv(
            "plan",
            if org {
                "organization"
            } else {
                "individual · no restrictions, data on this machine"
            },
            Tone::Strong,
        );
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
        let look = Section::new("Appearance")
            .kv("theme", prof.theme.shade.label(), Tone::Normal)
            .kv("accent", accent, Tone::Accent);
        let claude = if crate::claude_available() {
            ("available", Tone::Good)
        } else {
            (
                "not set up · add a key in /model (ctrl+a, kind anthropic) or set ANTHROPIC_API_KEY",
                Tone::Dim,
            )
        };
        let mut models = Section::new("Models")
            .kv(
                "backend",
                self.cfg.backend.clone().unwrap_or_else(|| "auto".into()),
                Tone::Normal,
            )
            .kv("Claude", claude.0, claude.1)
            .kv(
                "local server",
                self.cfg
                    .local
                    .base_url
                    .clone()
                    .unwrap_or_else(|| "http://localhost:11434/v1 (Ollama default)".into()),
                Tone::Normal,
            );
        if let Some(e) = self.cfg.anthropic.effort.clone() {
            models = models.kv("effort", e, Tone::Normal);
        }
        if let Ok(eco) = crate::eco::Eco::load() {
            models = models.kv(
                "connections",
                format!("{} (hal eco list)", eco.file.adapter.len()),
                Tone::Normal,
            );
        }
        let sync = self.cfg.sync.sessions.unwrap_or(true);
        let mut data = Section::new("Data and privacy")
            .kv(
                "sandbox",
                if self.cfg.sandbox.unwrap_or(true) {
                    "on"
                } else {
                    "off"
                },
                if self.cfg.sandbox.unwrap_or(true) {
                    Tone::Good
                } else {
                    Tone::Warn
                },
            )
            .kv(
                "network in sandbox",
                if self.cfg.allow_network.unwrap_or(false) {
                    "allowed"
                } else {
                    "off (domains you approve go through HAL's proxy)"
                },
                Tone::Normal,
            );
        if org {
            data = data.kv(
                "session sync",
                if sync {
                    "on: logs go to your org server"
                } else {
                    "off"
                },
                Tone::Normal,
            );
        } else {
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
                .kv(
                    "embeddings",
                    self.cfg
                        .findings
                        .embed_url
                        .clone()
                        .unwrap_or_else(|| "off (full-text search only)".into()),
                    Tone::Normal,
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
            subtitle: if org {
                "organization plan"
            } else {
                "individual plan"
            }
            .into(),
            sections: vec![plan, look, models, data, files],
            hints: vec![
                hint(
                    "hal setup",
                    "change plan, theme or accent (switch plans any time)",
                ),
                hint("/model", "pick a model or connect a provider"),
                hint("/effort low|medium|high|max", "how hard Claude thinks"),
                hint(
                    "config.toml",
                    "everything else: sandbox, network, routing, MCP servers",
                ),
            ],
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
            s = s.row(vec![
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
                cell(f["id"].as_str().unwrap_or(""), Tone::Dim),
            ]);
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
        let servers = crate::mcp_cmd::status(&self.cfg).await;
        let mut sections = vec![];
        if servers.is_empty() {
            sections.push(Section::new("No MCP servers").note(
                "Add one to ~/.config/hal/config.toml:\n[mcp.servers.docs]\ncommand = \"docs-mcp\"\nargs = [\"--stdio\"]\nThen `hal mcp trust docs` after reading what its tools do.",
            ));
        }
        for s in servers {
            let mut sec = Section::new(s.name.clone()).note(s.command.clone());
            match s.tools {
                Err(e) => sec = sec.row(vec![cell(format!("✗ can't start: {e}"), Tone::Bad)]),
                Ok(tools) => {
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
            sections.push(sec);
        }
        Panel {
            title: "MCP servers".into(),
            subtitle: "from your config".into(),
            sections,
            hints: vec![
                hint(
                    "hal mcp trust SERVER",
                    "pin a server's tool definitions (changes are blocked)",
                ),
                hint("hal mcp list", "the same, with each tool's description"),
            ],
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
                    s = s.row(vec![
                        cell(name, Tone::Strong),
                        cell(j["cron"].as_str().unwrap_or("on demand"), Tone::Normal),
                        cell(
                            format!("${:.2}", j["budget_usd"].as_f64().unwrap_or(0.0)),
                            Tone::Dim,
                        ),
                        cell(txt, tone),
                    ]);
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
        let mut users = Section::new("Users")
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
                    users = users.row(vec![
                        cell(u["email"].as_str().unwrap_or(""), Tone::Strong),
                        cell(u["role"].as_str().unwrap_or(""), Tone::Accent),
                        cell(u["teams"].as_str().unwrap_or(""), Tone::Normal),
                        cell(
                            if u["disabled"].as_bool() == Some(true) {
                                "disabled"
                            } else {
                                ""
                            },
                            Tone::Warn,
                        ),
                    ]);
                }
            }
        }
        let mut roles = Section::new("Roles").cols(&["role", "people", "", "description"]);
        if let Ok(v) = crate::gateway::admin_get("/admin/roles").await {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_panel_renders_without_panicking() {
        let ws = tempfile::tempdir().unwrap();
        let p = CliPanels::new(
            ws.path().to_path_buf(),
            FileConfig::default(),
            Access::individual(),
        );
        for name in [
            "skills", "settings", "commons", "mcp", "chiya", "admin", "verify",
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
