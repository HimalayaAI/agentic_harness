//! The user's ecosystem: model servers, other agent harnesses, HTTP agents
//! and data services HAL can use (findings/10 R1, R6, R7).
//!
//! Each plan keeps its own connections, never mixed:
//!   `~/.config/hal/individual/eco.toml`, `~/.config/hal/orgs/<server>/eco.toml`
//! with keys beside them in `eco.keys` (0600, masked from the sandbox), or
//! named by `key_env` so the key stays in the environment.
//!
//! `hal eco test NAME` probes a connection and records what it learned
//! (models, latency, protocol) as a verdict pinned to the connection's config
//! hash; on the individual plan the same goes into the findings store, so the
//! agent knows how to use the connection next time. A changed config makes
//! the old verdict "unverified" until it's tested again.

use anyhow::{Context, Result, bail};
use hal_proto::verdict::{Check, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// An OpenAI-compatible model server (vLLM, LM Studio, llama.cpp, OpenRouter, ...).
    Openai,
    /// The Anthropic API (or a compatible gateway).
    Anthropic,
    /// An Ollama server.
    Ollama,
    /// The Claude Code CLI, run read-only.
    ClaudeCode,
    /// The Codex CLI, run read-only.
    Codex,
    /// An agent behind HTTP: OpenAI chat-compatible, or plain JSON in/out.
    Agent,
    /// A read-only HTTP data service (GET under its base URL).
    Data,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Openai => "openai",
            Kind::Anthropic => "anthropic",
            Kind::Ollama => "ollama",
            Kind::ClaudeCode => "claude-code",
            Kind::Codex => "codex",
            Kind::Agent => "agent",
            Kind::Data => "data",
        }
    }
    /// Kinds that serve models HAL itself can run on (the model picker).
    pub fn is_model_server(self) -> bool {
        matches!(self, Kind::Openai | Kind::Anthropic | Kind::Ollama)
    }
    fn needs_url(self) -> bool {
        !matches!(self, Kind::ClaudeCode | Kind::Codex)
    }
    fn default_url(self) -> Option<&'static str> {
        match self {
            Kind::Anthropic => Some("https://api.anthropic.com"),
            Kind::Ollama => Some("http://127.0.0.1:11434"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Read the key from this environment variable instead of eco.keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Agents: "openai-chat" (POST {url}/chat/completions) or "json"
    /// (POST {url} with {request_field: prompt}, answer at response_field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_field: Option<String>,
    /// What it's for, in your words (shown to the agent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EcoFile {
    #[serde(default)]
    pub adapter: BTreeMap<String, Adapter>,
}

/// What `hal eco test` learned about one connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Learned {
    pub check: Check,
    pub config_hash: String,
    pub tested_at: String,
    pub models: Vec<String>,
    pub usage: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<String>,
}

pub fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 32
        && n.starts_with(|c: char| c.is_ascii_lowercase())
        && n.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

// ------------------------------------------------------------------ files

fn config_dir(plan: &hal_ui::profile::Deployment) -> Option<PathBuf> {
    std::env::var_os("HAL_ECO_DIR")
        .map(PathBuf::from)
        .or_else(|| crate::profile::config_dir(plan))
}

/// Where this plan's connections are listed.
pub fn file_path(plan: &hal_ui::profile::Deployment) -> Option<PathBuf> {
    config_dir(plan).map(|d| d.join("eco.toml"))
}

pub struct Eco {
    pub plan: hal_ui::profile::Deployment,
    pub file: EcoFile,
    dir: PathBuf,
    state_path: PathBuf,
}

impl Eco {
    pub fn load() -> Result<Self> {
        Self::load_for(crate::profile::current())
    }

    pub fn load_for(plan: hal_ui::profile::Deployment) -> Result<Self> {
        let dir = config_dir(&plan).context("no config directory")?;
        let state_path = std::env::var_os("HAL_ECO_DIR")
            .map(|d| PathBuf::from(d).join("eco-state.json"))
            .or_else(|| crate::profile::data_dir(&plan).map(|d| d.join("eco-state.json")))
            .context("no data directory")?;
        let file = match std::fs::read_to_string(dir.join("eco.toml")) {
            Ok(s) => {
                toml::from_str(&s).with_context(|| format!("{}", dir.join("eco.toml").display()))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => EcoFile::default(),
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            plan,
            file,
            dir,
            state_path,
        })
    }

    fn write_private(path: &std::path::Path, text: &str) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("tmp");
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn save(&self) -> Result<()> {
        let mut s = String::from(
            "# HAL connections for this plan (`hal eco`). Keys are in eco.keys, never here.\n",
        );
        s.push_str(&toml::to_string(&self.file)?);
        Self::write_private(&self.dir.join("eco.toml"), &s)
    }

    fn keys(&self) -> BTreeMap<String, String> {
        std::fs::read_to_string(self.dir.join("eco.keys"))
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn set_key(&self, name: &str, key: Option<&str>) -> Result<()> {
        let mut k = self.keys();
        match key {
            Some(v) => k.insert(name.into(), v.into()),
            None => k.remove(name),
        };
        Self::write_private(&self.dir.join("eco.keys"), &toml::to_string(&k)?)
    }

    pub fn key(&self, name: &str) -> Option<String> {
        let a = self.file.adapter.get(name)?;
        match &a.key_env {
            Some(v) => std::env::var(v).ok(),
            None => self.keys().get(name).cloned(),
        }
        .filter(|k| !k.is_empty())
    }

    pub fn url(&self, name: &str) -> Option<String> {
        let a = self.file.adapter.get(name)?;
        a.url
            .clone()
            .or_else(|| a.kind.default_url().map(str::to_string))
            .map(|u| u.trim_end_matches('/').to_string())
    }

    /// Add or replace a connection, after checking its settings.
    pub fn add(&mut self, name: &str, a: Adapter, key: Option<&str>) -> Result<()> {
        if !valid_name(name) || crate::models::RESERVED.contains(&name) {
            bail!(
                "connection names are lowercase letters, digits, - and _ (max 32), and not claude or local"
            );
        }
        if a.kind.needs_url() && a.url.is_none() && a.kind.default_url().is_none() {
            bail!("a {} connection needs its URL", a.kind.label());
        }
        if let Some(u) = &a.url
            && !(u.starts_with("http://") || u.starts_with("https://"))
        {
            bail!("the URL must start with http:// or https://");
        }
        if let Some(p) = &a.protocol
            && !["openai-chat", "json"].contains(&p.as_str())
        {
            bail!("the protocol is openai-chat or json");
        }
        // A saved key belongs to the address it was given for.
        let moved = self
            .file
            .adapter
            .get(name)
            .is_none_or(|old| old.kind != a.kind || old.url != a.url);
        if key.is_some() || moved {
            self.set_key(name, key)?;
        }
        self.file.adapter.insert(name.into(), a);
        self.save()
    }

    pub fn remove(&mut self, name: &str) -> Result<()> {
        if self.file.adapter.remove(name).is_none() {
            bail!("no connection {name}");
        }
        self.save()?;
        self.set_key(name, None)?;
        self.save_learned(name, None)
    }

    /// Probe a connection and keep the verdict. On the individual plan what
    /// was learned also becomes a finding (t2 when the probe passed).
    pub async fn test_and_record(
        &self,
        name: &str,
        cfg: &crate::config::FileConfig,
    ) -> Result<Learned> {
        if !self.file.adapter.contains_key(name) {
            bail!("no connection {name}");
        }
        let mut l = test(self, name).await;
        if !self.plan.is_org()
            && let Ok(st) = crate::findings::open_default(cfg, "").await
        {
            l.finding = st.record_adapter(name, &l).await.ok();
        }
        self.record(name, l.clone())?;
        Ok(l)
    }

    pub fn learned(&self) -> BTreeMap<String, Learned> {
        std::fs::read(&self.state_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Keep what a test learned about a connection.
    pub fn record(&self, name: &str, l: Learned) -> Result<()> {
        self.save_learned(name, Some(l))
    }

    fn save_learned(&self, name: &str, l: Option<Learned>) -> Result<()> {
        let mut all = self.learned();
        match l {
            Some(l) => all.insert(name.into(), l),
            None => all.remove(name),
        };
        Self::write_private(&self.state_path, &serde_json::to_string_pretty(&all)?)
    }

    /// sha256 over the connection's settings (and whether it has a key), so
    /// a verdict stays tied to exactly what was tested.
    pub fn config_hash(&self, name: &str) -> String {
        use sha2::{Digest, Sha256};
        let a = self.file.adapter.get(name);
        let v = json!({"adapter": a, "url": self.url(name), "has_key": self.key(name).is_some()});
        let h = Sha256::digest(hal_findings::ident::canonical_json(&v).as_bytes());
        hal_findings::ident::hex(&h[..6])
    }

    /// The last verdict, as it stands now: a changed config makes it unverified.
    pub fn status(&self, name: &str) -> (Verdict, String) {
        match self.learned().get(name) {
            None => (Verdict::Unverified, "never tested".into()),
            Some(l) if l.config_hash != self.config_hash(name) => (
                Verdict::Unverified,
                format!(
                    "config changed since it was tested ({})",
                    &l.tested_at[..10]
                ),
            ),
            Some(l) => (l.check.verdict, format!("tested {}", &l.tested_at[..10])),
        }
    }
}

// ----------------------------------------------------------------- probes

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_default()
}

/// Model ids a model server offers.
pub async fn list_models(eco: &Eco, name: &str) -> Result<Vec<String>, String> {
    let a = eco.file.adapter.get(name).ok_or("no such connection")?;
    let url = eco.url(name).ok_or("no URL")?;
    let key = eco.key(name);
    let c = http();
    let v: Value = match a.kind {
        Kind::Openai => {
            let mut r = c.get(format!("{url}/models"));
            if let Some(k) = &key {
                r = r.bearer_auth(k);
            }
            send_json(r).await?
        }
        Kind::Anthropic => {
            let r = c
                .get(format!("{url}/v1/models?limit=100"))
                .header("x-api-key", key.as_deref().unwrap_or(""))
                .header("anthropic-version", "2023-06-01");
            send_json(r).await?
        }
        Kind::Ollama => send_json(c.get(format!("{url}/api/tags"))).await?,
        _ => return Ok(a.model.iter().cloned().collect()),
    };
    let mut ids: Vec<String> = v["data"]
        .as_array()
        .or_else(|| v["models"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|m| {
            m["id"]
                .as_str()
                .or_else(|| m["name"].as_str())
                .map(str::to_string)
        })
        .collect();
    ids.sort();
    Ok(ids)
}

async fn send_json(r: reqwest::RequestBuilder) -> Result<Value, String> {
    let resp = r.send().await.map_err(|e| format!("unreachable: {e}"))?;
    let st = resp.status();
    if st.as_u16() == 401 || st.as_u16() == 403 {
        return Err(format!("auth refused ({st}): check the key"));
    }
    if !st.is_success() {
        return Err(format!("{st}"));
    }
    resp.json().await.map_err(|e| format!("not JSON: {e}"))
}

/// Ask a connection one question and return its answer text.
pub async fn ask(
    eco: &Eco,
    name: &str,
    prompt: &str,
    model: Option<&str>,
    workspace: &std::path::Path,
) -> Result<String, String> {
    let a = eco.file.adapter.get(name).ok_or("no such connection")?;
    let key = eco.key(name);
    let model = model.map(str::to_string).or_else(|| a.model.clone());
    let c = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .unwrap_or_default();
    let openai_chat = matches!(a.kind, Kind::Openai | Kind::Ollama)
        || (a.kind == Kind::Agent && a.protocol.as_deref() != Some("json"));
    if openai_chat {
        let base = eco.url(name).ok_or("no URL")?;
        let base = if a.kind == Kind::Ollama {
            format!("{base}/v1")
        } else {
            base
        };
        let model = match model {
            Some(m) => m,
            None if a.kind == Kind::Agent => "default".into(),
            None => list_models(eco, name)
                .await?
                .into_iter()
                .next()
                .ok_or("the server lists no models; set one with --model")?,
        };
        let mut r = c.post(format!("{base}/chat/completions")).json(&json!({
            "model": model,
            "messages": [{"role": "user", "content": prompt}],
            "stream": false,
        }));
        if let Some(k) = &key {
            r = r.bearer_auth(k);
        }
        let v = send_json(r).await?;
        return v["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("unexpected reply: {}", trunc(&v.to_string(), 300)));
    }
    match a.kind {
        Kind::Openai | Kind::Ollama => unreachable!("handled above"),
        Kind::Agent => {
            let url = eco.url(name).ok_or("no URL")?;
            let req = a.request_field.as_deref().unwrap_or("message");
            let resp = a.response_field.as_deref().unwrap_or("response");
            let mut body = json!({});
            body[req] = json!(prompt);
            let mut r = c.post(url).json(&body);
            if let Some(k) = &key {
                r = r.bearer_auth(k);
            }
            let v = send_json(r).await?;
            let mut cur = &v;
            for part in resp.split('.') {
                cur = &cur[part];
            }
            cur.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("no `{resp}` in the reply: {}", trunc(&v.to_string(), 300)))
        }
        Kind::Anthropic => {
            let url = eco.url(name).ok_or("no URL")?;
            let model = model.ok_or("set a model for this connection (hal eco add ... --model)")?;
            let r = c
                .post(format!("{url}/v1/messages"))
                .header("x-api-key", key.as_deref().unwrap_or(""))
                .header("anthropic-version", "2023-06-01")
                .json(&json!({"model": model, "max_tokens": 4096,
                              "messages": [{"role": "user", "content": prompt}]}));
            let v = send_json(r).await?;
            Ok(v["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join(""))
        }
        Kind::ClaudeCode | Kind::Codex => {
            // Read-only: these harnesses run outside HAL's sandbox, so they
            // only ever get their own read-only mode.
            let (prog, args): (&str, Vec<String>) = if a.kind == Kind::ClaudeCode {
                (
                    "claude",
                    vec![
                        "-p".into(),
                        prompt.into(),
                        "--permission-mode".into(),
                        "plan".into(),
                        "--output-format".into(),
                        "text".into(),
                    ],
                )
            } else {
                (
                    "codex",
                    vec![
                        "exec".into(),
                        "--sandbox".into(),
                        "read-only".into(),
                        prompt.into(),
                    ],
                )
            };
            let out = tokio::time::timeout(
                Duration::from_secs(600),
                tokio::process::Command::new(prog)
                    .args(&args)
                    .current_dir(workspace)
                    .stdin(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .output(),
            )
            .await
            .map_err(|_| format!("{prog} timed out"))?
            .map_err(|e| format!("{prog} couldn't start: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "{prog} exited {}: {}",
                    out.status.code().unwrap_or(-1),
                    trunc(&String::from_utf8_lossy(&out.stderr), 500)
                ));
            }
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        }
        Kind::Data => Err("a data service is read with eco_fetch, not asked".into()),
    }
}

/// GET a path under a data service's base URL.
pub async fn fetch(eco: &Eco, name: &str, path: &str) -> Result<String, String> {
    let a = eco.file.adapter.get(name).ok_or("no such connection")?;
    if a.kind != Kind::Data {
        return Err(format!(
            "{name} is a {}, not a data service",
            a.kind.label()
        ));
    }
    if path.contains("://") || path.starts_with("//") || path.split(['/', '?']).any(|p| p == "..") {
        return Err("give a path under the service's base URL".into());
    }
    let url = format!(
        "{}/{}",
        eco.url(name).ok_or("no URL")?,
        path.trim_start_matches('/')
    );
    let mut r = http().get(url);
    if let Some(k) = eco.key(name) {
        r = r.bearer_auth(k);
    }
    let resp = r.send().await.map_err(|e| format!("unreachable: {e}"))?;
    let st = resp.status();
    let body = resp.text().await.map_err(|e| e.to_string())?;
    if !st.is_success() {
        return Err(format!("{st}: {}", trunc(&body, 300)));
    }
    Ok(body)
}

pub fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

async fn which(prog: &str) -> Option<String> {
    let o = tokio::process::Command::new(prog)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Probe a connection: a verdict with evidence, the models it offers, and
/// how to use it, in words the agent can follow next time.
pub async fn test(eco: &Eco, name: &str) -> Learned {
    let a = eco.file.adapter[name].clone();
    let url = eco.url(name);
    let t0 = Instant::now();
    let mut models = vec![];
    let (verdict, evidence, usage) = match a.kind {
        Kind::ClaudeCode | Kind::Codex => {
            let prog = if a.kind == Kind::ClaudeCode {
                "claude"
            } else {
                "codex"
            };
            match which(prog).await {
                Some(v) => (
                    Verdict::Pass,
                    format!("`{prog} --version`: {v}"),
                    format!("{prog} CLI {v}; HAL runs it read-only in the workspace (eco_ask)."),
                ),
                None => (
                    Verdict::Blocked,
                    format!("`{prog}` isn't on PATH"),
                    format!("install the {prog} CLI to use this connection"),
                ),
            }
        }
        Kind::Data => match fetch(eco, name, "").await {
            Ok(body) => (
                Verdict::Pass,
                format!(
                    "GET {} → 200, {} bytes",
                    url.clone().unwrap_or_default(),
                    body.len()
                ),
                format!(
                    "Read-only data service at {}; fetch paths under it with eco_fetch. The base returned: {}",
                    url.clone().unwrap_or_default(),
                    trunc(&body.replace('\n', " "), 200)
                ),
            ),
            Err(e) if e.contains("auth") => (Verdict::Blocked, e.clone(), e),
            Err(e) => (Verdict::Fail, e.clone(), e),
        },
        Kind::Agent => {
            let t = Instant::now();
            match ask(
                eco,
                name,
                "Reply with the single word OK.",
                None,
                &std::env::temp_dir(),
            )
            .await
            {
                Ok(r) => (
                    Verdict::Pass,
                    format!(
                        "round trip {} ms, replied {:?}",
                        t.elapsed().as_millis(),
                        trunc(r.trim(), 60)
                    ),
                    format!(
                        "HTTP agent at {} ({}); a test question came back in {} ms.",
                        url.clone().unwrap_or_default(),
                        a.protocol.as_deref().unwrap_or("openai-chat"),
                        t.elapsed().as_millis()
                    ),
                ),
                Err(e) if e.contains("auth") => (Verdict::Blocked, e.clone(), e),
                Err(e) => (Verdict::Fail, e.clone(), e),
            }
        }
        Kind::Openai | Kind::Anthropic | Kind::Ollama => match list_models(eco, name).await {
            Err(e) if e.contains("auth") => (Verdict::Blocked, e.clone(), e),
            Err(e) => (Verdict::Fail, e.clone(), e),
            Ok(ms) => {
                models = ms;
                let listed = format!(
                    "{} model(s): {}{}",
                    models.len(),
                    models
                        .iter()
                        .take(12)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                    if models.len() > 12 { ", …" } else { "" }
                );
                // A tiny round trip on servers where it's cheap; the
                // Anthropic API is only listed (a call costs money).
                let want = a.model.clone().or_else(|| models.first().cloned());
                if a.kind != Kind::Anthropic
                    && let Some(m) = want
                {
                    let t = Instant::now();
                    match ask(
                        eco,
                        name,
                        "Reply with the single word OK.",
                        Some(&m),
                        &std::env::temp_dir(),
                    )
                    .await
                    {
                        Ok(_) => (
                            Verdict::Pass,
                            format!("{listed}; chat with {m}: {} ms", t.elapsed().as_millis()),
                            format!(
                                "{} server at {}; {listed}. A one-line chat with {m} took {} ms. Pick it with `hal --provider {name} --model <id>` or /model.",
                                a.kind.label(),
                                url.clone().unwrap_or_default(),
                                t.elapsed().as_millis()
                            ),
                        ),
                        Err(e) => (
                            Verdict::Unverified,
                            format!("{listed}; but chat with {m} failed: {e}"),
                            format!("lists models but a chat with {m} failed ({e})"),
                        ),
                    }
                } else if models.is_empty() {
                    (
                        Verdict::Unverified,
                        "reachable, but no models listed".into(),
                        "reachable, but no models listed".into(),
                    )
                } else {
                    (
                        Verdict::Pass,
                        listed.clone(),
                        format!(
                            "{} at {}; {listed}.",
                            a.kind.label(),
                            url.clone().unwrap_or_default()
                        ),
                    )
                }
            }
        },
    };
    let hash = eco.config_hash(name);
    Learned {
        check: Check {
            name: format!("eco:{name}"),
            verdict,
            pinned: Some(format!("config:{hash}")),
            evidence: format!("{evidence} ({} ms)", t0.elapsed().as_millis()),
        },
        config_hash: hash,
        tested_at: chrono::Utc::now().to_rfc3339(),
        models,
        usage: match &a.note {
            Some(n) => format!("{usage} Owner's note: {n}"),
            None => usage,
        },
        finding: None,
    }
}

// -------------------------------------------------------------- providers

/// A provider for a model-server connection, for `--provider` and /model.
pub async fn provider(
    eco: &Eco,
    name: &str,
    model: Option<String>,
    cfg: &crate::config::FileConfig,
    verbose: bool,
) -> Result<(std::sync::Arc<dyn hal_providers::Provider>, String)> {
    let a = eco
        .file
        .adapter
        .get(name)
        .with_context(|| format!("no connection {name} (see `hal eco list`)"))?;
    if !a.kind.is_model_server() {
        bail!(
            "{name} is a {} connection, not a model server (ask it with eco_ask instead)",
            a.kind.label()
        );
    }
    let url = eco.url(name).context("this connection has no URL")?;
    let model = match model.or_else(|| a.model.clone()) {
        Some(m) => m,
        None => list_models(eco, name)
            .await
            .map_err(|e| anyhow::anyhow!("{name}: {e}"))?
            .into_iter()
            .next()
            .with_context(|| format!("{name} lists no models; pass --model"))?,
    };
    match a.kind {
        Kind::Anthropic => {
            let key = eco.key(name).context("this connection has no API key")?;
            Ok((
                std::sync::Arc::new(hal_providers::anthropic::Anthropic::new(
                    url,
                    hal_providers::anthropic::Auth::ApiKey(key),
                )),
                model,
            ))
        }
        Kind::Ollama => {
            crate::local_provider(&format!("{url}/v1"), None, model, cfg, verbose, name).await
        }
        Kind::Openai => crate::local_provider(&url, eco.key(name), model, cfg, verbose, name).await,
        _ => unreachable!("checked above"),
    }
}

// -------------------------------------------------------------------- CLI

#[derive(clap::Subcommand, Debug)]
pub enum EcoCmd {
    /// Connections for this plan, with their last verdict.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Add or replace a connection. The key is read from stdin (`--key -`)
    /// or named by `--key-env`; it's never taken as an argument.
    Add {
        name: String,
        #[arg(long, value_enum)]
        kind: Kind,
        #[arg(long)]
        url: Option<String>,
        /// `-` reads the API key from stdin.
        #[arg(long)]
        key: Option<String>,
        /// Read the key from this environment variable at use time.
        #[arg(long)]
        key_env: Option<String>,
        #[arg(long)]
        model: Option<String>,
        /// Agents: openai-chat (default) or json.
        #[arg(long)]
        protocol: Option<String>,
        #[arg(long)]
        request_field: Option<String>,
        #[arg(long)]
        response_field: Option<String>,
        /// What it's for (shown to the agent).
        #[arg(long)]
        note: Option<String>,
    },
    /// Probe it, and record what was learned with a verdict.
    Test {
        name: String,
    },
    /// The models a model server offers.
    Models {
        name: String,
    },
    /// Ask a connection a question (as the agent's eco_ask would).
    Ask {
        name: String,
        prompt: String,
        #[arg(long)]
        model: Option<String>,
    },
    Remove {
        name: String,
    },
}

pub async fn cli(cmd: EcoCmd) -> Result<i32> {
    let access = crate::access::resolve(None).await?;
    access.require("eco", "connections (hal eco)")?;
    let mut eco = Eco::load()?;
    match cmd {
        EcoCmd::List { json } => {
            let learned = eco.learned();
            if json {
                let v: Vec<Value> = eco
                    .file
                    .adapter
                    .iter()
                    .map(|(n, a)| {
                        let (v, why) = eco.status(n);
                        json!({"name": n, "adapter": a, "url": eco.url(n), "has_key": eco.key(n).is_some(),
                               "verdict": v, "status": why, "learned": learned.get(n)})
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else if eco.file.adapter.is_empty() {
                println!(
                    "no connections yet: `hal eco add NAME --kind openai --url URL --key -` (see `hal eco add --help`)"
                );
            } else {
                for (n, a) in &eco.file.adapter {
                    let (v, why) = eco.status(n);
                    println!(
                        "{:<16} {:<12} {:<10} {}  {}",
                        n,
                        a.kind.label(),
                        v.as_str(),
                        eco.url(n).unwrap_or_else(|| "-".into()),
                        why
                    );
                }
            }
        }
        EcoCmd::Add {
            name,
            kind,
            url,
            key,
            key_env,
            model,
            protocol,
            request_field,
            response_field,
            note,
        } => {
            access.require("eco.manage", "adding connections")?;
            let secret = match key.as_deref() {
                Some("-") => {
                    let mut s = String::new();
                    std::io::stdin().read_line(&mut s)?;
                    Some(s.trim().to_string()).filter(|s| !s.is_empty())
                }
                Some(_) => bail!(
                    "pass the key on stdin (`--key -`) or by name (`--key-env VAR`), not as an argument: arguments end up in shell history"
                ),
                None => None,
            };
            eco.add(
                &name,
                Adapter {
                    kind,
                    url,
                    key_env,
                    model,
                    protocol,
                    request_field,
                    response_field,
                    note,
                },
                secret.as_deref(),
            )?;
            println!(
                "added {name} ({}) to the {} plan; `hal eco test {name}` checks it",
                kind.label(),
                if eco.plan.is_org() {
                    "organization"
                } else {
                    "individual"
                }
            );
        }
        EcoCmd::Remove { name } => {
            access.require("eco.manage", "removing connections")?;
            eco.remove(&name)?;
            println!("removed {name}");
        }
        EcoCmd::Models { name } => {
            for m in list_models(&eco, &name)
                .await
                .map_err(|e| anyhow::anyhow!("{name}: {e}"))?
            {
                println!("{m}");
            }
        }
        EcoCmd::Ask {
            name,
            prompt,
            model,
        } => {
            let ws = crate::workspace(&None)?;
            match ask(&eco, &name, &prompt, model.as_deref(), &ws).await {
                Ok(a) => println!("{a}"),
                Err(e) => bail!("{name}: {e}"),
            }
        }
        EcoCmd::Test { name } => {
            let cfg = crate::config::load(&crate::workspace(&None)?)?;
            let l = eco.test_and_record(&name, &cfg).await?;
            println!("{}: {}", l.check.verdict.as_str(), l.check.evidence);
            println!("learned: {}", l.usage);
            if let Some(f) = &l.finding {
                println!("saved as finding {f}");
            }
            return Ok(match l.check.verdict {
                Verdict::Pass => 0,
                Verdict::Fail => 1,
                _ => 2,
            });
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eco_in(dir: &std::path::Path) -> Eco {
        Eco {
            plan: hal_ui::profile::Deployment::Individual,
            file: EcoFile::default(),
            dir: dir.to_path_buf(),
            state_path: dir.join("state.json"),
        }
    }

    #[test]
    fn a_key_does_not_follow_the_name_to_another_address() {
        let d = tempfile::tempdir().unwrap();
        let mut e = eco_in(d.path());
        let at = |url: &str| Adapter {
            kind: Kind::Openai,
            url: Some(url.into()),
            key_env: None,
            model: None,
            protocol: None,
            request_field: None,
            response_field: None,
            note: None,
        };
        e.add("box", at("http://a/v1"), Some("k")).unwrap();
        e.add("box", at("http://a/v1"), None).unwrap();
        assert_eq!(e.key("box").as_deref(), Some("k"));
        e.add("box", at("http://b/v1"), None).unwrap();
        assert_eq!(e.key("box"), None);
        assert!(e.add("Box", at("http://a/v1"), None).is_err());
        assert!(e.add("box", at("b/v1"), None).is_err());
        e.remove("box").unwrap();
        assert!(e.remove("box").is_err());
    }

    #[test]
    fn files_are_private_and_a_changed_config_unverifies() {
        let d = tempfile::tempdir().unwrap();
        let mut e = eco_in(d.path());
        e.file.adapter.insert(
            "tarka".into(),
            Adapter {
                kind: Kind::Openai,
                url: Some("http://127.0.0.1:9/v1".into()),
                key_env: None,
                model: None,
                protocol: None,
                request_field: None,
                response_field: None,
                note: None,
            },
        );
        e.save().unwrap();
        e.set_key("tarka", Some("sk-test")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        for f in ["eco.toml", "eco.keys"] {
            let m = std::fs::metadata(d.path().join(f))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(m & 0o777, 0o600, "{f}");
        }
        assert!(
            !std::fs::read_to_string(d.path().join("eco.toml"))
                .unwrap()
                .contains("sk-test")
        );
        assert_eq!(e.key("tarka").as_deref(), Some("sk-test"));
        let h = e.config_hash("tarka");
        let l = Learned {
            check: Check {
                name: "eco:tarka".into(),
                verdict: Verdict::Pass,
                pinned: None,
                evidence: String::new(),
            },
            config_hash: h.clone(),
            tested_at: chrono::Utc::now().to_rfc3339(),
            models: vec![],
            usage: String::new(),
            finding: None,
        };
        e.save_learned("tarka", Some(l)).unwrap();
        assert_eq!(e.status("tarka").0, Verdict::Pass);
        e.file.adapter.get_mut("tarka").unwrap().model = Some("m2".into());
        assert_ne!(e.config_hash("tarka"), h);
        assert_eq!(e.status("tarka").0, Verdict::Unverified);
        assert!(e.status("tarka").1.contains("config changed"));
    }

    #[test]
    fn names_and_fetch_paths_are_checked() {
        assert!(valid_name("tarka") && valid_name("himmy-2"));
        assert!(!valid_name("Tarka") && !valid_name("../x") && !valid_name(""));
    }

    #[tokio::test]
    async fn probes_a_real_openai_compatible_server_and_a_json_agent() {
        use axum::{
            Json, Router,
            routing::{get, post},
        };
        let app = Router::new()
            .route("/v1/models", get(|| async { Json(json!({"data": [{"id": "m-small"}, {"id": "m-big"}]})) }))
            .route(
                "/v1/chat/completions",
                post(|Json(b): Json<Value>| async move {
                    Json(json!({"choices": [{"message": {"content": format!("OK from {}", b["model"].as_str().unwrap_or(""))}}]}))
                }),
            )
            .route(
                "/agent",
                post(|Json(b): Json<Value>| async move { Json(json!({"out": {"text": format!("agent got {}", b["q"])}})) }),
            )
            .route("/data/stats", get(|| async { "n=42" }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let d = tempfile::tempdir().unwrap();
        let mut e = eco_in(d.path());
        let ad = |kind, url: String| Adapter {
            kind,
            url: Some(url),
            key_env: None,
            model: None,
            protocol: None,
            request_field: None,
            response_field: None,
            note: None,
        };
        e.file
            .adapter
            .insert("srv".into(), ad(Kind::Openai, format!("{base}/v1")));
        let mut agent = ad(Kind::Agent, format!("{base}/agent"));
        agent.protocol = Some("json".into());
        agent.request_field = Some("q".into());
        agent.response_field = Some("out.text".into());
        e.file.adapter.insert("himmy".into(), agent);
        e.file
            .adapter
            .insert("stats".into(), ad(Kind::Data, format!("{base}/data")));
        e.file.adapter.insert(
            "down".into(),
            ad(Kind::Openai, "http://127.0.0.1:9/v1".into()),
        );

        let l = test(&e, "srv").await;
        assert_eq!(l.check.verdict, Verdict::Pass, "{}", l.check.evidence);
        assert_eq!(l.models, ["m-big", "m-small"]);
        assert!(l.usage.contains("--provider srv"));
        assert_eq!(
            l.check.pinned,
            Some(format!("config:{}", e.config_hash("srv")))
        );
        let a = ask(&e, "himmy", "hello", None, d.path()).await.unwrap();
        assert_eq!(a, "agent got \"hello\"");
        assert_eq!(test(&e, "himmy").await.check.verdict, Verdict::Pass);
        assert_eq!(fetch(&e, "stats", "stats").await.unwrap(), "n=42");
        assert!(fetch(&e, "stats", "../admin").await.is_err());
        assert!(fetch(&e, "stats", "http://evil/x").await.is_err());
        assert!(
            fetch(&e, "srv", "models").await.is_err(),
            "only data services fetch"
        );
        assert_eq!(test(&e, "down").await.check.verdict, Verdict::Fail);
    }
}
