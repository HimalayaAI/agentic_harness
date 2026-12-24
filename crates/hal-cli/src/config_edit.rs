//! Changes to your user config (`~/.config/hal/config.toml`) made from the
//! TUI's panels. Comments and layout are kept, and the result must still
//! load before it's written, so a panel can't leave a broken file behind.

use anyhow::{Context, Result, bail};
use hal_tools::mcp::ServerCfg;
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, Item, Table, value};

fn path() -> Result<PathBuf> {
    crate::config::user_config_path().context("no config directory")
}

fn read(p: &Path) -> Result<DocumentMut> {
    let s = match std::fs::read_to_string(p) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    s.parse::<DocumentMut>()
        .map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))
}

fn write(p: &Path, doc: &DocumentMut) -> Result<()> {
    let s = doc.to_string();
    toml::from_str::<crate::config::FileConfig>(&s)
        .map_err(|e| anyhow::anyhow!("that would make the config invalid: {e}"))?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("toml.tmp");
    std::fs::write(&tmp, s)?;
    std::fs::rename(&tmp, p)?;
    Ok(())
}

/// The table at `path`, created (as a `[section]`) when missing.
fn table<'a>(doc: &'a mut DocumentMut, path: &[&str]) -> Result<&'a mut Table> {
    let mut t = doc.as_table_mut();
    for k in path {
        let e = t.entry(k).or_insert_with(|| {
            let mut n = Table::new();
            n.set_implicit(true);
            Item::Table(n)
        });
        t = e
            .as_table_mut()
            .with_context(|| format!("`{k}` in your config isn't a table"))?;
    }
    Ok(t)
}

/// Set (Some) or remove (None) the key at `path`, e.g. ["local", "base_url"].
pub fn set(key: &[&str], v: Option<Item>) -> Result<()> {
    set_at(&path()?, key, v)
}

fn set_at(p: &Path, key: &[&str], v: Option<Item>) -> Result<()> {
    let (last, parents) = key.split_last().context("empty key")?;
    let mut doc = read(p)?;
    let t = table(&mut doc, parents)?;
    match v {
        Some(v) => {
            t.insert(last, v);
        }
        None => {
            t.remove(last);
        }
    }
    write(p, &doc)
}

pub fn set_str(path: &[&str], v: Option<&str>) -> Result<()> {
    set(path, v.map(value))
}

pub fn set_bool(path: &[&str], v: bool) -> Result<()> {
    set(path, Some(value(v)))
}

/// Add `[mcp.servers.NAME]`. Refuses to replace one that exists.
pub fn add_mcp_server(name: &str, cfg: &ServerCfg) -> Result<()> {
    add_mcp_at(&path()?, name, cfg)
}

fn add_mcp_at(p: &Path, name: &str, cfg: &ServerCfg) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("name it with letters, digits, - or _");
    }
    match &cfg.url {
        Some(u) => {
            hal_tools::mcp_auth::check_url(u).map_err(anyhow::Error::msg)?;
        }
        None if cfg.command.trim().is_empty() => {
            bail!("give the command that starts the server, or a remote server's URL")
        }
        None => {}
    }
    let mut doc = read(p)?;
    let servers = table(&mut doc, &["mcp", "servers"])?;
    if servers.contains_key(name) {
        bail!("there's already a server named {name}");
    }
    let mut t = Table::new();
    if let Some(u) = &cfg.url {
        t.insert("url", value(u.as_str()));
        if let Some(k) = &cfg.key_env {
            t.insert("key_env", value(k.as_str()));
        }
        if let Some(c) = &cfg.client_id {
            t.insert("client_id", value(c.as_str()));
        }
        if let Some(p) = cfg.callback_port {
            t.insert("callback_port", value(i64::from(p)));
        }
    } else {
        t.insert("command", value(cfg.command.trim()));
        let mut a = Array::new();
        for x in &cfg.args {
            a.push(x.as_str());
        }
        t.insert("args", value(a));
    }
    servers.insert(name, Item::Table(t));
    write(p, &doc)
}

pub fn remove_mcp_server(name: &str) -> Result<()> {
    remove_mcp_at(&path()?, name)
}

fn remove_mcp_at(p: &Path, name: &str) -> Result<()> {
    let mut doc = read(p)?;
    let servers = table(&mut doc, &["mcp", "servers"])?;
    if servers.remove(name).is_none() {
        bail!("no server named {name} in your config");
    }
    write(p, &doc)
}

/// Split a command line on spaces, keeping "quoted parts" together.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut any = false;
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() || any {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            (None, c) => cur.push(c),
        }
    }
    if !cur.is_empty() || any {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_quoted_args() {
        assert_eq!(
            split_args(r#"npx -y "@scope/pkg" --dir 'a b'"#),
            ["npx", "-y", "@scope/pkg", "--dir", "a b"]
        );
        assert!(split_args("  ").is_empty());
    }

    #[test]
    fn edits_keep_comments_and_refuse_invalid_results() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hal/config.toml");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            &p,
            "backend = \"local\"\n\n# my GPU box\n[local]\nmodel = \"qwen3:8b\"\n",
        )
        .unwrap();
        set_at(
            &p,
            &["local", "base_url"],
            Some(value("http://box:8000/v1")),
        )
        .unwrap();
        set_at(&p, &["sandbox"], Some(value(true))).unwrap();
        set_at(&p, &["backend"], None).unwrap();
        set_at(&p, &["helpers", "provider"], None).unwrap();
        set_at(&p, &["helpers", "model"], Some(value("small"))).unwrap();
        let docs = ServerCfg {
            command: "docs-mcp".into(),
            args: vec!["--stdio".into()],
            ..Default::default()
        };
        add_mcp_at(&p, "docs", &docs).unwrap();
        assert!(add_mcp_at(&p, "docs", &docs).is_err());
        assert!(add_mcp_at(&p, "none", &ServerCfg::default()).is_err());
        let remote = ServerCfg {
            url: Some("https://mcp.example.com/mcp".into()),
            key_env: Some("EXAMPLE_KEY".into()),
            callback_port: Some(8123),
            ..Default::default()
        };
        add_mcp_at(&p, "remote", &remote).unwrap();
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(s.contains("# my GPU box\n[local]"), "{s}");
        assert!(!s.contains("backend"), "{s}");
        let c: crate::config::FileConfig = toml::from_str(&s).unwrap();
        assert_eq!(c.local.base_url.as_deref(), Some("http://box:8000/v1"));
        assert_eq!(c.local.model.as_deref(), Some("qwen3:8b"));
        assert_eq!(c.sandbox, Some(true));
        assert_eq!(c.helpers.model.as_deref(), Some("small"));
        assert!(c.helpers.follows_main());
        let servers = c.mcp.servers.unwrap();
        assert_eq!(servers["docs"], docs);
        assert_eq!(servers["remote"], remote);
        // A wrong type is refused and the file is left as it was.
        assert!(set_at(&p, &["sandbox"], Some(value("maybe"))).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), s);
        remove_mcp_at(&p, "docs").unwrap();
        assert!(remove_mcp_at(&p, "docs").is_err());
    }
}
