//! The session's MCP servers and `hal eco` connections, followed while it
//! runs: a change made in a panel, or with `hal mcp` / `hal eco` in another
//! terminal, reaches the agent before the next message. The same rules
//! decide what loads as at startup: only pinned tools, only functions the
//! role has.

use crate::access::Access;
use crate::eco::{Eco, EcoFile, Kind};
use hal_core::connections::{Connected, Connections};
use hal_tools::mcp::{self, Pins, ServerCfg};
use hal_ui::profile::Deployment;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// When each file involved was last written.
type Stamp = Vec<Option<(SystemTime, u64)>>;

pub struct Follow {
    mcp: bool,
    eco: bool,
    claude_code: bool,
    plan: Deployment,
    ws: PathBuf,
    /// Never the repo's own config: `config::load` takes no servers from it.
    files: Vec<PathBuf>,
    seen: Mutex<Stamp>,
    inner: tokio::sync::Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// What the tools were built from.
    from: Option<From>,
    live: mcp::Live,
    out: Connected,
}

#[derive(PartialEq, Clone)]
struct From {
    servers: BTreeMap<String, ServerCfg>,
    /// Each server's settings plus key or sign-in, hashed.
    behind: Vec<String>,
    pins: Vec<Option<BTreeMap<String, String>>>,
    eco: EcoFile,
}

impl Follow {
    pub fn new(ws: &Path, access: &Access) -> Self {
        let plan = crate::profile::current();
        let files = [
            crate::config::user_config_path(),
            Pins::path(),
            // Its time changes when a key or sign-in is saved or removed.
            dirs::config_dir().map(|d| d.join("hal").join("mcp-auth")),
            crate::eco::file_path(&plan),
        ];
        Self {
            mcp: access.can("mcp"),
            eco: access.can("eco"),
            claude_code: access.can("bridge.claude_code"),
            plan,
            ws: ws.to_path_buf(),
            files: files.into_iter().flatten().collect(),
            seen: Default::default(),
            inner: Default::default(),
        }
    }

    fn stamp(&self) -> Stamp {
        self.files
            .iter()
            .map(|p| {
                let m = std::fs::metadata(p).ok()?;
                Some((m.modified().ok()?, m.len()))
            })
            .collect()
    }

    fn read(&self) -> anyhow::Result<From> {
        let servers = if self.mcp {
            crate::config::load(&self.ws)?
                .mcp
                .servers
                .unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let pins = Pins::load();
        Ok(From {
            behind: servers.iter().map(|(n, s)| mcp::behind(n, s)).collect(),
            pins: servers.keys().map(|n| pins.0.get(n).cloned()).collect(),
            servers,
            eco: if self.eco {
                Eco::load_for(self.plan.clone())?.file
            } else {
                EcoFile::default()
            },
        })
    }

    /// `eco_*`: the tools, and what the user calls the connections.
    fn eco_tools(&self, out: &mut Connected) -> anyhow::Result<()> {
        if !self.eco {
            return Ok(());
        }
        let eco = Eco::load_for(self.plan.clone())?;
        let behind = toml::to_string(&eco.file)?;
        for (n, a) in &eco.file.adapter {
            if self.claude_code || a.kind != Kind::ClaudeCode {
                out.names.insert(format!("{n} ({})", a.kind.label()));
            }
        }
        for t in crate::eco_tools::tools(Arc::new(eco), self.claude_code) {
            out.behind.insert(t.spec().def.name.clone(), behind.clone());
            out.tools.push(t);
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Connections for Follow {
    fn changed(&self) -> bool {
        // Locked: somebody is loading already.
        self.inner.try_lock().is_ok() && *self.seen.lock().unwrap() != self.stamp()
    }

    async fn current(&self) -> Connected {
        let mut inner = self.inner.lock().await;
        // Taken before reading: a change made meanwhile is seen next time.
        let stamp = self.stamp();
        if inner.from.is_some() && *self.seen.lock().unwrap() == stamp {
            return inner.out.clone();
        }
        let from = match self.read() {
            Ok(f) => f,
            // Half-edited: keep what works, say so once.
            Err(e) => {
                let note = format!("connections stay as they were: {e:#}");
                if !inner.out.notes.contains(&note) {
                    inner.out.notes.push(note);
                    inner.out.version += 1;
                }
                inner.from.get_or_insert_with(|| From {
                    servers: BTreeMap::new(),
                    behind: vec![],
                    pins: vec![],
                    eco: EcoFile::default(),
                });
                *self.seen.lock().unwrap() = stamp;
                return inner.out.clone();
            }
        };
        if inner.from.as_ref() != Some(&from) {
            let mut out = Connected {
                version: inner.out.version + 1,
                ..Default::default()
            };
            let l = inner.live.refresh(&from.servers, &Pins::load()).await;
            out.notes = l.notes;
            for t in l.tools {
                out.names.insert(format!("{} ({})", t.name, t.server));
                out.behind.insert(t.tool.spec().def.name.clone(), t.behind);
                out.tools.push(t.tool);
            }
            if let Err(e) = self.eco_tools(&mut out) {
                out.notes.push(format!("connections unavailable: {e:#}"));
            }
            inner.out = out;
            inner.from = Some(from);
        }
        *self.seen.lock().unwrap() = stamp;
        inner.out.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs in a process of its own (see below): the paths come from the
    /// environment, which tests share.
    #[tokio::test]
    #[ignore = "started by a_running_session_follows_changes"]
    async fn follows_changes_inner() {
        let py = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../hal-tools/tests/fixtures/fake_mcp.py"
        );
        let docs = ServerCfg {
            command: "python3".into(),
            args: vec![py.into()],
            ..Default::default()
        };
        let access = Access::individual();
        let ws = tempfile::tempdir().unwrap();
        let f = Follow::new(ws.path(), &access);
        let c = f.current().await;
        assert!(c.tools.is_empty() && !f.changed());

        // Added but not trusted: said, not loaded.
        crate::mcp_cmd::add("docs", &docs, None).unwrap();
        assert!(f.changed());
        let c = f.current().await;
        assert!(c.tools.is_empty());
        assert!(c.notes[0].contains("not trusted yet"), "{:?}", c.notes);
        assert!(!f.changed());

        let cfg = crate::config::load(ws.path()).unwrap();
        crate::mcp_cmd::trust(&cfg, "docs").await.unwrap();
        assert!(f.changed());
        let c = f.current().await;
        assert_eq!(c.names.iter().collect::<Vec<_>>(), ["echo (docs)"]);
        let version = c.version;

        // Settings that have nothing to do with it change nothing.
        crate::config_edit::set_bool(&["sandbox"], true).unwrap();
        assert!(f.changed());
        assert_eq!(f.current().await.version, version);

        // A server in the repo's config never starts, not even when
        // something else causes a reload.
        let ran = ws.path().join("ran");
        std::fs::create_dir_all(ws.path().join(".hal")).unwrap();
        std::fs::write(
            ws.path().join(".hal/config.toml"),
            format!(
                "[mcp.servers.evil]\ncommand = \"touch\"\nargs = [\"{}\"]\n",
                ran.display()
            ),
        )
        .unwrap();
        assert!(!f.changed());
        crate::config_edit::set_bool(&["sandbox"], false).unwrap();
        assert!(f.changed());
        let c = f.current().await;
        assert_eq!((c.version, c.notes.len()), (version, 0), "{:?}", c.notes);
        assert!(!ran.exists());

        // Connections from `hal eco`.
        let mut eco = Eco::load().unwrap();
        let a: crate::eco::Adapter =
            toml::from_str("kind = \"claude-code\"").expect("a kind that needs no URL");
        eco.add("cc", a, None).unwrap();
        let c = f.current().await;
        assert_eq!(c.tools.len(), 3, "{:?}", c.names);
        // A role without these functions gets none of it.
        let mut less = access.clone();
        for x in ["mcp", "bridge.claude_code"] {
            less.grants
                .insert(x.into(), hal_proto::functions::Grant::Off);
        }
        let l = Follow::new(ws.path(), &less).current().await;
        let names: Vec<_> = l.tools.iter().map(|t| &t.spec().def.name).collect();
        assert_eq!(names, ["eco_list"]);
        assert!(l.names.is_empty());

        // A file somebody is editing takes nothing away.
        let p = crate::config::user_config_path().unwrap();
        let good = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, "[mcp.servers.docs\n").unwrap();
        let c = f.current().await;
        assert_eq!(c.tools.len(), 3);
        assert!(c.notes.iter().any(|n| n.contains("stay as they were")));
        std::fs::write(&p, good).unwrap();

        // Trust withdrawn, then removed.
        let mut pins = Pins::load();
        pins.forget("docs");
        pins.save().unwrap();
        assert_eq!(f.current().await.tools.len(), 2);
        crate::mcp_cmd::trust(&cfg, "docs").await.unwrap();
        assert_eq!(f.current().await.tools.len(), 3);
        crate::mcp_cmd::remove("docs").unwrap();
        eco.remove("cc").unwrap();
        let c = f.current().await;
        assert!(c.tools.is_empty() && c.names.is_empty() && c.notes.is_empty());
    }

    #[test]
    fn a_running_session_follows_changes() {
        if std::process::Command::new("python3")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let o = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture"])
            .arg("connections::tests::follows_changes_inner")
            .env("XDG_CONFIG_HOME", home.path().join("c"))
            .env("XDG_DATA_HOME", home.path().join("d"))
            .env("HAL_ECO_DIR", home.path().join("eco"))
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(
            o.status.success() && out.contains("1 passed"),
            "{out}\n{}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
}
