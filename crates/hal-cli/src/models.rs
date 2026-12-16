//! What `/model` offers: Claude (when there are Claude credentials and the
//! role allows it), the local model server, and this plan's model-server
//! connections (`hal eco`). Adding a provider from the picker is `hal eco add`
//! plus `hal eco test`: a provider that can't be reached isn't kept.

use crate::access::Access;
use crate::eco::{self, Eco, Kind};
use async_trait::async_trait;
use hal_proto::verdict::Verdict;
use hal_providers::Provider;
use hal_tui::models::{Group, ModelSource, NewProvider, Pick, Prefs};
use std::path::PathBuf;
use std::sync::Arc;

/// Claude models offered when Claude is available.
const CLAUDE_MODELS: [&str; 4] = [
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-haiku-5-5",
    "claude-fable-5-2",
];

/// Names the built-in groups use; connections can't take them.
pub const RESERVED: [&str; 2] = ["claude", "local"];

pub struct CliModels {
    cfg: crate::config::FileConfig,
    access: Access,
    prefs_path: Option<PathBuf>,
}

impl CliModels {
    pub fn new(cfg: crate::config::FileConfig, access: Access) -> Self {
        Self {
            cfg,
            access,
            prefs_path: crate::profile::data_dir(&crate::profile::current())
                .map(|d| d.join("models.json")),
        }
    }

    fn local_base(&self) -> String {
        self.cfg
            .local
            .base_url
            .clone()
            .or_else(|| std::env::var("HAL_LOCAL_URL").ok())
            .unwrap_or_else(|| "http://localhost:11434/v1".into())
    }
}

async fn local_models(base: &str) -> Result<Vec<String>, String> {
    let c = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap_or_default();
    let mut r = c.get(format!("{}/models", base.trim_end_matches('/')));
    if let Ok(k) = std::env::var("HAL_LOCAL_API_KEY") {
        r = r.bearer_auth(k);
    }
    let v: serde_json::Value = r
        .send()
        .await
        .map_err(|_| format!("nothing running at {base}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let mut ids: Vec<String> = v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str().map(str::to_string))
        .collect();
    ids.sort();
    Ok(ids)
}

#[async_trait]
impl ModelSource for CliModels {
    async fn groups(&self) -> Vec<Group> {
        let mut out = vec![];
        if self.access.can("claude") && crate::claude_available() {
            out.push(Group {
                provider: "claude".into(),
                label: "Claude".into(),
                models: CLAUDE_MODELS.iter().map(|m| m.to_string()).collect(),
                error: None,
            });
        }
        if self.access.can("local_models") {
            let base = self.local_base();
            let ollama = base.contains(":11434");
            let (models, error) = match local_models(&base).await {
                Ok(m) => (m, None),
                Err(e) => (vec![], Some(e)),
            };
            out.push(Group {
                provider: "local".into(),
                label: if ollama {
                    "Ollama (local)".into()
                } else {
                    "Local server".into()
                },
                models,
                error,
            });
        }
        if self.access.can("eco")
            && let Ok(e) = Eco::load()
        {
            let names: Vec<(String, Kind)> = e
                .file
                .adapter
                .iter()
                .filter(|(_, a)| a.kind.is_model_server())
                .map(|(n, a)| (n.clone(), a.kind))
                .collect();
            let lists =
                futures::future::join_all(names.iter().map(|(n, _)| eco::list_models(&e, n))).await;
            for ((n, k), r) in names.into_iter().zip(lists) {
                let (models, error) = match r {
                    Ok(m) => (m, None),
                    Err(err) => (vec![], Some(err)),
                };
                out.push(Group {
                    label: format!("{n} · {}", k.label()),
                    provider: n,
                    models,
                    error,
                });
            }
        }
        out
    }

    async fn connect(&self, pick: &Pick) -> Result<(Arc<dyn Provider>, String), String> {
        let e = |x: anyhow::Error| format!("{x:#}");
        match pick.provider.as_str() {
            "claude" => {
                self.access
                    .require("claude", "the org's Claude")
                    .map_err(e)?;
                let (p, _) = crate::claude_provider(None, &self.cfg).map_err(e)?;
                Ok((p, pick.model.clone()))
            }
            "local" => {
                self.access
                    .require("local_models", "local models")
                    .map_err(e)?;
                crate::local_provider(
                    &self.local_base(),
                    std::env::var("HAL_LOCAL_API_KEY").ok(),
                    pick.model.clone(),
                    &self.cfg,
                    false,
                    "local",
                )
                .await
                .map_err(e)
            }
            name => {
                self.access.require("eco", "connections").map_err(e)?;
                let eco = Eco::load().map_err(e)?;
                eco::provider(&eco, name, Some(pick.model.clone()), &self.cfg, false)
                    .await
                    .map_err(e)
            }
        }
    }

    async fn add(&self, p: NewProvider) -> Result<String, String> {
        if !self.can_add() {
            return Err("your org role can't add connections".into());
        }
        if !eco::valid_name(&p.name) || RESERVED.contains(&p.name.as_str()) {
            return Err(format!(
                "\"{}\" can't be used: lowercase letters, digits, - and _, and not claude or local",
                p.name
            ));
        }
        let kind = match p.kind.as_str() {
            "openai" => Kind::Openai,
            "anthropic" => Kind::Anthropic,
            "ollama" => Kind::Ollama,
            k => return Err(format!("unknown kind {k}")),
        };
        let mut eco = Eco::load().map_err(|e| e.to_string())?;
        if eco.file.adapter.contains_key(&p.name) {
            return Err(format!(
                "{} already exists (hal eco remove {} first)",
                p.name, p.name
            ));
        }
        eco.file.adapter.insert(
            p.name.clone(),
            eco::Adapter {
                kind,
                url: Some(p.url.trim_end_matches('/').to_string()).filter(|u| !u.is_empty()),
                key_env: None,
                model: None,
                protocol: None,
                request_field: None,
                response_field: None,
                note: None,
            },
        );
        eco.save().map_err(|e| e.to_string())?;
        if !p.key.is_empty() {
            eco.set_key(&p.name, Some(&p.key))
                .map_err(|e| e.to_string())?;
        }
        // Keep it only if it answers: the same probe as `hal eco test`.
        let mut learned = eco::test(&eco, &p.name).await;
        if matches!(learned.check.verdict, Verdict::Fail | Verdict::Blocked) {
            eco.file.adapter.remove(&p.name);
            let _ = eco.save();
            let _ = eco.set_key(&p.name, None);
            return Err(format!("not added: {}", learned.check.evidence));
        }
        if !eco.plan.is_org()
            && let Ok(st) = crate::findings::open_default(&self.cfg, "").await
        {
            learned.finding = st.record_adapter(&p.name, &learned).await.ok();
        }
        eco.record(&p.name, learned).map_err(|e| e.to_string())?;
        Ok(p.name)
    }

    fn can_add(&self) -> bool {
        self.access.can("eco") && self.access.can("eco.manage")
    }

    fn prefs(&self) -> Prefs {
        self.prefs_path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save_prefs(&self, p: &Prefs) {
        if let Some(path) = &self.prefs_path {
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(path, serde_json::to_vec_pretty(p).unwrap_or_default());
        }
    }
}
