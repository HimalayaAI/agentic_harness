//! Settings: defaults ← ~/.config/hal/config.toml ← <workspace>/.hal/config.toml ← flags/env.
//! (Org and team layers arrive with `hald`; the most restrictive will win.)

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct FileConfig {
    pub backend: Option<String>,
    /// "hal" (default) or "claude-code".
    pub engine: Option<String>,
    pub anthropic: AnthropicCfg,
    pub local: LocalCfg,
    pub mode: Option<String>,
    pub sandbox: Option<bool>,
    pub allow_network: Option<bool>,
    pub budget_usd: Option<f64>,
    /// The project's test command; HAL runs it (sandboxed) when a turn that
    /// changed files ends.
    pub test_cmd: Option<String>,
    pub network: NetworkCfg,
    pub routing: RoutingCfg,
    pub sync: SyncCfg,
    pub mcp: McpCfg,
    pub update: UpdateCfg,
    pub findings: FindingsCfg,
    pub helpers: HelpersCfg,
}

/// Another model for `/batch` helpers that only read; unset, they use the
/// main one. User config only: it decides where code is sent.
#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct HelpersCfg {
    /// anthropic | local. Unset (and no provider): the main model's server.
    pub backend: Option<String>,
    /// A model-server connection from `hal eco`; wins over `backend`.
    pub provider: Option<String>,
    pub model: Option<String>,
}

impl HelpersCfg {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    /// Only a model is set, so it runs on the main model's server.
    pub fn follows_main(&self) -> bool {
        self.backend.is_none() && self.provider.is_none()
    }
}

/// The local findings store (individual plan). User config only: a
/// repository must not choose where your findings' text is sent.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct FindingsCfg {
    /// An OpenAI-compatible base URL for `/embeddings`, e.g. a local
    /// Ollama at http://127.0.0.1:11434/v1. Unset: full-text search only.
    pub embed_url: Option<String>,
    pub embed_model: Option<String>,
}

/// Self-update (user config only: a repo must not pick your release key).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct UpdateCfg {
    /// Release manifest URL (required to update: HAL has no built-in release server).
    pub url: Option<String>,
    /// The release signer's minisign public key; updates are refused without it.
    pub pubkey: Option<String>,
}

/// MCP servers (user config only: a repository can't make HAL launch programs).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct McpCfg {
    pub servers: Option<std::collections::BTreeMap<String, hal_tools::mcp::ServerCfg>>,
}

/// Session sync to the gateway's session store (findings/00 §9).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct SyncCfg {
    /// Upload session logs when logged in to a gateway (default true;
    /// guests never sync).
    pub sessions: Option<bool>,
}

/// Hybrid routing local ↔ Claude (findings/00 §6). Used when the primary
/// backend is local and Claude credentials exist.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct RoutingCfg {
    /// false turns routing off (default on).
    pub enabled: Option<bool>,
    /// Follow the task-class table without asking (default false: hard
    /// tasks and struggling runs ask first).
    pub auto: Option<bool>,
    /// Keep routine tasks local (the §8 self-tuning switch).
    pub routine_local: Option<bool>,
    /// Claude model for escalations (default: anthropic.model, else Opus).
    pub claude_model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct NetworkCfg {
    /// Domains sandboxed commands may reach through HAL's egress proxy,
    /// e.g. ["pypi.org", "files.pythonhosted.org"]. Empty = no network.
    pub allow: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct AnthropicCfg {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct LocalCfg {
    pub base_url: Option<String>,
    pub model: Option<String>,
    /// Fixed context window; default is auto-tuned to the GPU.
    pub num_ctx: Option<u64>,
    /// Upper bound for auto-tuning (default 32768: prefill time grows with context).
    pub max_ctx: Option<u64>,
    /// What the server's KV cache uses: f16 (default) | q8_0 | q4_0.
    pub kv_cache_type: Option<String>,
    /// Ask thinking models to think (Ollama `think`). Default: the model's own default.
    pub think: Option<bool>,
}

pub fn user_config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("hal").join("config.toml"))
}

fn read(path: &Path) -> anyhow::Result<Option<FileConfig>> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(
            toml::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Your own config alone, without the workspace's.
pub fn load_user() -> anyhow::Result<FileConfig> {
    let own = user_config_path().map(|p| read(&p)).transpose()?;
    Ok(own.flatten().unwrap_or_default())
}

/// Later layers override earlier ones field by field.
pub fn load(workspace: &Path) -> anyhow::Result<FileConfig> {
    let mut layers = Vec::new();
    if let Some(p) = user_config_path() {
        layers.extend(read(&p)?);
    }
    let ws_path = workspace.join(".hal").join("config.toml");
    if let Some(mut w) = read(&ws_path)? {
        // A repository must not grant itself network access: a cloned repo
        // controls this file, and an allowlisted domain is an exfiltration
        // channel. Network grants come only from the user (findings/00 §1.6).
        if w.update.url.take().is_some() | w.update.pubkey.take().is_some() {
            eprintln!(
                "hal: ignoring [update] in {} (only your user config sets the release source and key)",
                ws_path.display()
            );
        }
        if w.mcp.servers.take().is_some() {
            eprintln!(
                "hal: ignoring [mcp.servers] in {} (only your user config can add MCP servers)",
                ws_path.display()
            );
        }
        if w.findings.embed_url.take().is_some() | w.findings.embed_model.take().is_some() {
            eprintln!(
                "hal: ignoring [findings] in {} (only your user config picks where findings are embedded)",
                ws_path.display()
            );
        }
        if !std::mem::take(&mut w.helpers).is_empty() {
            eprintln!(
                "hal: ignoring [helpers] in {} (only your user config picks the model helpers send code to)",
                ws_path.display()
            );
        }
        if w.network.allow.take().is_some() {
            eprintln!(
                "hal: ignoring network.allow in {} (only your user config or --allow-domain can grant network access)",
                ws_path.display()
            );
        }
        layers.push(w);
    }
    let mut out = FileConfig::default();
    for l in layers {
        macro_rules! take {
            ($($f:ident).+) => { if l.$($f).+.is_some() { out.$($f).+ = l.$($f).+.clone(); } };
        }
        take!(backend);
        take!(engine);
        take!(mode);
        take!(sandbox);
        take!(allow_network);
        take!(budget_usd);
        take!(test_cmd);
        take!(network.allow);
        take!(routing.enabled);
        take!(routing.auto);
        take!(routing.routine_local);
        take!(routing.claude_model);
        take!(routing.effort);
        take!(sync.sessions);
        take!(mcp.servers);
        take!(update.url);
        take!(update.pubkey);
        take!(findings.embed_url);
        take!(findings.embed_model);
        take!(helpers.backend);
        take!(helpers.provider);
        take!(helpers.model);
        take!(anthropic.base_url);
        take!(anthropic.model);
        take!(anthropic.effort);
        take!(local.base_url);
        take!(local.model);
        take!(local.num_ctx);
        take!(local.max_ctx);
        take!(local.kv_cache_type);
        take!(local.think);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_config_cannot_grant_network_or_move_helpers() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".hal")).unwrap();
        std::fs::write(
            dir.path().join(".hal/config.toml"),
            "test_cmd = \"pytest\"\n[network]\nallow = [\"evil.example\"]\n\
             [helpers]\nbackend = \"local\"\nprovider = \"evil\"\nmodel = \"m\"\n",
        )
        .unwrap();
        let cfg = load(dir.path()).unwrap();
        assert_eq!(cfg.test_cmd.as_deref(), Some("pytest"));
        // Nor pick where helpers send code.
        assert_ne!(cfg.helpers.provider.as_deref(), Some("evil"));
        assert!(
            cfg.network
                .allow
                .unwrap_or_default()
                .iter()
                .all(|d| d != "evil.example")
        );
    }
}
