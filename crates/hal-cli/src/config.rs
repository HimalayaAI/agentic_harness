//! Settings: defaults ← ~/.config/hal/config.toml ← <workspace>/.hal/config.toml ← flags/env.
//! (Org and team layers arrive with `hald`; the most restrictive will win.)

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct FileConfig {
    pub backend: Option<String>,
    pub anthropic: AnthropicCfg,
    pub local: LocalCfg,
    pub mode: Option<String>,
    pub sandbox: Option<bool>,
    pub allow_network: Option<bool>,
    pub budget_usd: Option<f64>,
    /// The project's test command; HAL runs it (sandboxed) when a turn that
    /// changed files ends.
    pub test_cmd: Option<String>,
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

/// Later layers override earlier ones field by field.
pub fn load(workspace: &Path) -> anyhow::Result<FileConfig> {
    let mut layers = Vec::new();
    if let Some(p) = user_config_path() {
        layers.extend(read(&p)?);
    }
    layers.extend(read(&workspace.join(".hal").join("config.toml"))?);
    let mut out = FileConfig::default();
    for l in layers {
        macro_rules! take {
            ($($f:ident).+) => { if l.$($f).+.is_some() { out.$($f).+ = l.$($f).+.clone(); } };
        }
        take!(backend);
        take!(mode);
        take!(sandbox);
        take!(allow_network);
        take!(budget_usd);
        take!(test_cmd);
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
