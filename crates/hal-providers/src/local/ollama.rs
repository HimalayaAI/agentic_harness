//! Native Ollama provider (`/api/chat`). Unlike the OpenAI-compatible
//! endpoint it accepts `options.num_ctx`, so HAL sets the context window per
//! request instead of relying on the server default (4096).
//!
//! Closed loop:
//! 1. `probe` reads the model architecture, the GPU and any current load,
//!    then `tune::plan` picks a context window.
//! 2. After the first response, `/api/ps` shows what actually loaded. If the
//!    model spilled to CPU, the context shrinks and the result is remembered.
//!    If it fit, the measured fixed cost is saved to sharpen the next plan.
//! 3. Out-of-memory errors halve the context and retry once.

use super::memory;
use super::tune::{self, Calibration, Hardware, KvType, Loaded, ModelProfile, Plan, TuneOpts};
use crate::{
    DeltaSink, ErrorKind, ModelRequest, Provider, ProviderError, ProviderKind, classify_http,
};
use async_trait::async_trait;
use futures::StreamExt;
use hal_proto::{AssistantTurn, Block, KnownBlock, Message, Role, StopReason, StreamDelta, Usage};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub struct Ollama {
    http: reqwest::Client,
    /// Server root, e.g. `http://localhost:11434` (no `/v1`).
    root: String,
    model: String,
    num_ctx: AtomicU64,
    verified: AtomicBool,
    tools_ok: AtomicBool,
    think: Option<bool>,
    any_memory: bool,
    /// When the model was last loaded afresh to free memory.
    reset: tokio::sync::Mutex<Option<std::time::Instant>>,
    recipe: super::recipe::Recipe,
    thinking_capable: bool,
    profile: Option<ModelProfile>,
    hw: Hardware,
    kv: KvType,
    calib: Mutex<Calibration>,
    calib_key: String,
    pub plan: Plan,
}

/// Root URL from a base that may end in `/v1`.
pub fn root_of(base: &str) -> String {
    base.trim_end_matches('/')
        .trim_end_matches("/v1")
        .to_owned()
}

/// Is an Ollama server listening at `base`?
pub async fn detect(base: &str) -> bool {
    let c = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap();
    match c.get(format!("{}/api/version", root_of(base))).send().await {
        Ok(r) if r.status().is_success() => r
            .json::<Value>()
            .await
            .map(|v| v.get("version").is_some())
            .unwrap_or(false),
        _ => false,
    }
}

/// Model names the server has pulled (`GET /api/tags`); empty if unreachable.
async fn available_models(http: &reqwest::Client, root: &str) -> Vec<String> {
    let Ok(tags) = http.get(format!("{root}/api/tags")).send().await else {
        return vec![];
    };
    let Ok(tags) = tags.json::<Value>().await else {
        return vec![];
    };
    tags["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            m["name"]
                .as_str()
                .or_else(|| m["model"].as_str())
                .map(str::to_owned)
        })
        .collect()
}

/// "Not found" that says what to do instead: Ollama never downloads a model
/// named in a request, so the fix is a pull (or pick an installed model).
fn missing_model_message(model: &str, root: &str, available: &[String]) -> String {
    let have = if available.is_empty() {
        "no models pulled yet".to_owned()
    } else {
        format!("pulled: {}", available.join(", "))
    };
    format!(
        "model '{model}' not found on the Ollama server at {root} ({have}); \
         pull it with `ollama pull {model}`, or pass --model <pulled model>"
    )
}

pub async fn profile(
    http: &reqwest::Client,
    root: &str,
    model: &str,
) -> Result<ModelProfile, ProviderError> {
    let net = |e: reqwest::Error| ProviderError::new(ErrorKind::Network, e.to_string());
    let show: Value = http
        .post(format!("{root}/api/show"))
        .json(&json!({"model": model}))
        .send()
        .await
        .map_err(net)?
        .json()
        .await
        .map_err(net)?;
    if let Some(e) = show.get("error") {
        let msg = e.as_str().unwrap_or_default();
        if msg.contains("not found") {
            let available = available_models(http, root).await;
            return Err(ProviderError::new(
                ErrorKind::InvalidRequest,
                missing_model_message(model, root, &available),
            ));
        }
        return Err(ProviderError::new(
            ErrorKind::InvalidRequest,
            format!("{model}: {msg}"),
        ));
    }
    let mi = &show["model_info"];
    let arch = mi["general.architecture"].as_str().unwrap_or("").to_owned();
    let n = |k: &str| mi[format!("{arch}.{k}")].as_u64();
    let heads = n("attention.head_count").unwrap_or(0);
    let emb = n("embedding_length").unwrap_or(0);
    let head_dim = emb.checked_div(heads).unwrap_or(0);
    let caps: Vec<String> = show["capabilities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_owned))
        .collect();
    let tags: Value = http
        .get(format!("{root}/api/tags"))
        .send()
        .await
        .map_err(net)?
        .json()
        .await
        .map_err(net)?;
    let file_bytes = tags["models"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["name"] == model || m["model"] == model)
        .and_then(|m| m["size"].as_u64())
        .unwrap_or(0);
    Ok(ModelProfile {
        name: model.into(),
        max_ctx: n("context_length"),
        layers: n("block_count").unwrap_or(0),
        // Some GGUFs store per-layer arrays; fall back to MHA when absent.
        kv_heads: n("attention.head_count_kv").unwrap_or(heads),
        key_len: n("attention.key_length").unwrap_or(head_dim),
        value_len: n("attention.value_length").unwrap_or(head_dim),
        file_bytes,
        quant: show["details"]["quantization_level"]
            .as_str()
            .unwrap_or("")
            .into(),
        tools: caps.iter().any(|c| c == "tools"),
        thinking: caps.iter().any(|c| c == "thinking"),
        arch,
    })
}

pub async fn loaded(http: &reqwest::Client, root: &str, model: &str) -> Option<Loaded> {
    let ps: Value = http
        .get(format!("{root}/api/ps"))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    ps["models"]
        .as_array()?
        .iter()
        .find(|m| m["name"] == model || m["model"] == model)
        .map(|m| Loaded {
            size: m["size"].as_u64().unwrap_or(0),
            size_vram: m["size_vram"].as_u64().unwrap_or(0),
            ctx: m["context_length"].as_u64().unwrap_or(0),
        })
}

#[derive(Debug, Clone, Default)]
pub struct OllamaOpts {
    pub tune: TuneOpts,
    pub think: Option<bool>,
    /// Load a model however little memory is free.
    pub any_memory: bool,
}

impl Ollama {
    /// Probe the server, model and GPU, and plan the context window.
    pub async fn connect(base: &str, model: &str, opts: OllamaOpts) -> Result<Self, ProviderError> {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        let root = root_of(base);
        let prof = profile(&http, &root, model).await?;
        let hw = Hardware::probe();
        let key = tune::calib_key(model, &hw);
        let calib = tune::load_calibration(&key);
        let cur = loaded(&http, &root, model).await;
        let plan = if prof.sizable() {
            tune::plan(&prof, &hw, cur.as_ref(), &calib, &opts.tune)
        } else {
            let n = opts.tune.override_ctx.unwrap_or(8_192);
            Plan {
                num_ctx: n,
                on_gpu: false,
                kv_type: opts.tune.kv_type,
                kv_bytes_per_token: 0,
                fixed_bytes: 0,
                fit_ctx: n,
                reason: "architecture unknown; using a safe default".into(),
                warnings: vec![],
            }
        };
        Ok(Self {
            http,
            root,
            model: model.into(),
            num_ctx: AtomicU64::new(plan.num_ctx),
            verified: AtomicBool::new(false),
            tools_ok: AtomicBool::new(prof.tools),
            think: opts.think,
            any_memory: opts.any_memory,
            reset: Default::default(),
            recipe: super::recipe::for_model(model, prof.thinking),
            thinking_capable: prof.thinking,
            kv: opts.tune.kv_type,
            profile: Some(prof),
            hw,
            calib: Mutex::new(calib),
            calib_key: key,
            plan,
        })
    }

    pub fn num_ctx(&self) -> u64 {
        self.num_ctx.load(Ordering::Relaxed)
    }
    pub fn supports_tools(&self) -> bool {
        self.tools_ok.load(Ordering::Relaxed)
    }
    pub fn profile(&self) -> Option<&ModelProfile> {
        self.profile.as_ref()
    }

    /// Tokens reserved for the reply inside `num_ctx`.
    fn reserve(num_ctx: u64, max_tokens: u32) -> u64 {
        (max_tokens as u64).min((num_ctx / 4).max(1024))
    }

    /// The `think` value a request will carry: an explicit override, the
    /// user's setting, then the model recipe's default.
    fn effective_think(&self, over: Option<bool>, boost: bool) -> Option<bool> {
        // Adaptive: a model that defaults to not thinking thinks while the
        // agent is recovering from a failed check. An explicit setting wins.
        let boosted =
            (boost && self.thinking_capable && self.recipe.think == Some(false)).then_some(true);
        over.or(self.think).or(boosted).or(self.recipe.think)
    }

    pub fn build_body(&self, req: &ModelRequest, num_ctx: u64) -> Value {
        self.build_body_with(req, num_ctx, None)
    }

    fn build_body_with(&self, req: &ModelRequest, num_ctx: u64, think: Option<bool>) -> Value {
        let mut msgs: Vec<Value> = Vec::new();
        let sys: Vec<&str> = req.system.iter().map(|b| b.text.as_str()).collect();
        if !sys.is_empty() {
            msgs.push(json!({"role": "system", "content": sys.join("\n\n")}));
        }
        // tool_use_id → tool name, for the tool messages Ollama expects.
        let mut names: HashMap<String, String> = HashMap::new();
        for m in &req.messages {
            for c in m.tool_calls() {
                names.insert(c.id, c.name);
            }
        }
        let tools = self.supports_tools();
        for m in &req.messages {
            match m.role {
                Role::System => msgs.push(json!({"role": "system", "content": m.text()})),
                Role::Assistant => {
                    let mut o = json!({"role": "assistant", "content": m.text()});
                    let calls: Vec<Value> = m
                        .tool_calls()
                        .into_iter()
                        .map(|c| json!({"function": {"name": c.name, "arguments": c.input}}))
                        .collect();
                    if !calls.is_empty() && tools {
                        o["tool_calls"] = Value::Array(calls);
                    }
                    msgs.push(o);
                }
                Role::User => {
                    let mut text = Vec::new();
                    for b in &m.content {
                        match b {
                            Block::Known(KnownBlock::ToolResult {
                                tool_use_id,
                                content,
                                is_error,
                            }) => {
                                let c = if *is_error {
                                    format!("ERROR: {content}")
                                } else {
                                    content.clone()
                                };
                                if tools {
                                    let name = names.get(tool_use_id).cloned().unwrap_or_default();
                                    msgs.push(
                                        json!({"role": "tool", "content": c, "tool_name": name}),
                                    );
                                } else {
                                    text.push(format!("[tool result]\n{c}"));
                                }
                            }
                            Block::Known(KnownBlock::Text { text: t, .. }) => text.push(t.clone()),
                            _ => {}
                        }
                    }
                    if !text.is_empty() {
                        msgs.push(json!({"role": "user", "content": text.join("\n")}));
                    }
                }
            }
        }
        let mut body = json!({
            "model": self.model,
            "messages": msgs,
            "stream": true,
            "keep_alive": "30m",
            "options": {"num_ctx": num_ctx, "num_predict": Self::reserve(num_ctx, req.max_tokens)},
        });
        if tools && !req.tools.is_empty() {
            body["tools"] = Value::Array(
                req.tools
                    .iter()
                    .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.input_schema}}))
                    .collect(),
            );
        }
        let think = self.effective_think(think, req.think_boost);
        if let Some(t) = think {
            body["think"] = json!(t);
        }
        // Sampling for the mode the model will actually be in.
        let thinks = think.unwrap_or(self.thinking_capable);
        if let Some(s) = self.recipe.sampling(thinks) {
            let o = &mut body["options"];
            o["temperature"] = json!(s.temperature);
            o["top_p"] = json!(s.top_p);
            o["top_k"] = json!(s.top_k);
            o["min_p"] = json!(s.min_p);
            if let Some(r) = s.repeat_penalty {
                o["repeat_penalty"] = json!(r);
            }
        }
        if req.steady {
            body["options"]["temperature"] = json!(0.0);
        }
        body
    }

    async fn send_once(
        &self,
        req: &ModelRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<AssistantTurn, ProviderError> {
        let think = self.effective_think(None, req.think_boost);
        let turn = self.send_inner(req, on_delta, None).await?;
        // A reply spent entirely on thinking: no text, no tool call. Retry
        // once without thinking instead of handing the loop an empty turn.
        if turn.0.message.content.is_empty() && turn.1 > 0 && think != Some(false) {
            on_delta(StreamDelta::Info {
                text: format!(
                    "{} spent its reply thinking ({} chars) without answering; retrying without thinking",
                    self.model, turn.1
                ),
            });
            return Ok(self.send_inner(req, on_delta, Some(false)).await?.0);
        }
        Ok(turn.0)
    }

    /// One request. Returns the turn and how many thinking characters it streamed.
    async fn send_inner(
        &self,
        req: &ModelRequest,
        on_delta: DeltaSink<'_>,
        think: Option<bool>,
    ) -> Result<(AssistantTurn, usize), ProviderError> {
        let body = self.build_body_with(req, self.num_ctx(), think);
        let resp = self
            .http
            .post(format!("{}/api/chat", self.root))
            .json(&body)
            .send()
            .await
            .map_err(|e| ProviderError::new(ErrorKind::Network, e.to_string()))?;
        let status = resp.status().as_u16();
        if status != 200 {
            let text = resp.text().await.unwrap_or_default();
            let mut e = classify_http(status, &text, None, None);
            if let Some(m) = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_owned))
            {
                e.message = m;
            }
            return Err(e);
        }
        let mut acc = NdjsonAccumulator::new(self.model.clone());
        let mut buf: Vec<u8> = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|e| ProviderError::new(ErrorKind::StreamBroken, e.to_string()))?;
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line);
                if !line.trim().is_empty() {
                    acc.handle(line.trim(), on_delta)?;
                }
            }
        }
        if !buf.is_empty() {
            acc.handle(String::from_utf8_lossy(&buf).trim(), on_delta)?;
        }
        let thought = acc.thinking_chars;
        Ok((acc.finish()?, thought))
    }

    async fn unload(&self, model: &str) {
        let _ = self
            .http
            .post(format!("{}/api/generate", self.root))
            .json(&json!({"model": model, "keep_alive": 0}))
            .send()
            .await;
    }

    /// Before the model is loaded: is there memory for it? Frees idle models,
    /// then waits, then gives up.
    async fn make_room(&self, on_delta: DeltaSink<'_>) -> Result<(), ProviderError> {
        let here = ["127.0.0.1", "localhost", "[::1]"]
            .iter()
            .any(|h| self.root.contains(h));
        if self.any_memory || !here || self.plan.fixed_bytes == 0 {
            return Ok(());
        }
        let size = self.plan.fixed_bytes + self.num_ctx() * self.plan.kv_bytes_per_token;
        let need = memory::needed_mib(size, self.plan.on_gpu);
        let short = || memory::available_mib().filter(|a| *a < need);
        let Some(free) = memory::available_mib().filter(|a| *a < need.max(memory::LOW_MIB)) else {
            return Ok(());
        };
        let ps: Value = match self.http.get(format!("{}/api/ps", self.root)).send().await {
            Ok(r) => r.json().await.unwrap_or_default(),
            Err(_) => return Ok(()), // the request itself will say so
        };
        let mut others: Vec<String> = ps["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["name"].as_str().map(str::to_string))
            .collect();
        if others.contains(&self.model) {
            // The server keeps old prompts in RAM, gigabytes of them after a
            // while. Loading the model again takes seconds and frees that.
            let mut last = self.reset.lock().await;
            let lately = last.is_some_and(|t| t.elapsed().as_secs() < 300);
            if !lately && self.plan.on_gpu {
                *last = Some(std::time::Instant::now());
                on_delta(StreamDelta::Info {
                    text: format!(
                        "memory is short, so {} is loaded afresh to free what its server has cached",
                        self.model
                    ),
                });
                self.unload(&self.model).await;
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            return Ok(());
        }
        others.retain(|m| *m != self.model);
        if short().is_none() {
            return Ok(());
        }
        let gb = |mib: u64| mib as f64 / 1024.0;
        on_delta(StreamDelta::Info {
            text: format!(
                "memory is short: {:.1} GB is free and {} needs {:.1} GB. Waiting for it",
                gb(free),
                self.model,
                gb(need)
            ),
        });
        // Ollama finishes what a model is doing before it unloads it.
        for m in others {
            self.unload(&m).await;
        }
        let wait = std::env::var("HAL_MEMORY_WAIT_SECS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(120);
        for _ in 0..wait.div_ceil(2) {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            if short().is_none() {
                return Ok(());
            }
        }
        Err(ProviderError::new(
            ErrorKind::InvalidRequest,
            format!(
                "not enough memory for {}: it needs {:.1} GB free and {:.1} GB is. Close something, pick a smaller \
                 model, or set local.memory_check = false in your config to load it anyway",
                self.model,
                gb(need),
                gb(memory::available_mib().unwrap_or(0))
            ),
        ))
    }

    /// After a successful request, check what actually loaded and adapt.
    async fn verify(&self, on_delta: DeltaSink<'_>) {
        if self.verified.load(Ordering::Relaxed) {
            return;
        }
        let Some(l) = loaded(&self.http, &self.root, &self.model).await else {
            return;
        };
        let ctx = self.num_ctx();
        let mut calib = self.calib.lock().unwrap().clone();
        let has_gpu = !self.hw.gpus.is_empty();
        if has_gpu && !l.fully_on_gpu() {
            let pct = l.size_vram as f64 / l.size.max(1) as f64 * 100.0;
            let next = (ctx * 3 / 4 / 1024 * 1024).max(4096);
            calib.spilled_ctx = Some(calib.spilled_ctx.map_or(ctx, |s| s.min(ctx)));
            self.num_ctx.store(next, Ordering::Relaxed);
            on_delta(StreamDelta::Info {
                text: format!(
                    "local model is only {pct:.0}% on the GPU at context {ctx}; reducing to {next} for speed (remembered for next time)"
                ),
            });
        } else {
            self.verified.store(true, Ordering::Relaxed);
            if let Some(p) = &self.profile {
                let kv = p.kv_bytes_per_token(self.kv) * l.ctx.max(ctx);
                if l.size > kv {
                    calib.fixed_bytes = Some(l.size - kv);
                }
            }
            calib.ok_ctx = Some(calib.ok_ctx.map_or(ctx, |o| o.max(ctx)));
            on_delta(StreamDelta::Info {
                text: format!(
                    "local model loaded {}: context {ctx}, {:.1} GB",
                    if has_gpu { "fully on GPU" } else { "on CPU" },
                    l.size as f64 / 1e9
                ),
            });
        }
        *self.calib.lock().unwrap() = calib.clone();
        tune::save_calibration(&self.calib_key, &calib);
    }
}

fn is_oom(e: &ProviderError) -> bool {
    let m = e.message.to_ascii_lowercase();
    m.contains("out of memory")
        || m.contains("requires more system memory")
        || m.contains("cudamalloc")
        || m.contains("insufficient memory")
}

#[async_trait]
impl Provider for Ollama {
    fn kind(&self) -> ProviderKind {
        ProviderKind::OpenAiCompat
    }
    fn base_url(&self) -> Option<&str> {
        Some(&self.root)
    }
    fn label(&self) -> String {
        format!("ollama · ctx {}K", self.num_ctx() / 1024)
    }
    fn prompt_budget(&self, max_tokens: u32) -> Option<u64> {
        let n = self.num_ctx();
        Some(
            n.saturating_sub(Self::reserve(n, max_tokens))
                .saturating_sub(256),
        )
    }
    fn context_window(&self) -> Option<u64> {
        Some(self.num_ctx())
    }

    async fn send(
        &self,
        req: &ModelRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<AssistantTurn, ProviderError> {
        self.make_room(on_delta).await?;
        let r = match self.send_once(req, on_delta).await {
            Err(e)
                if e.kind == ErrorKind::InvalidRequest
                    && e.message.contains("does not support tools")
                    && self.supports_tools() =>
            {
                self.tools_ok.store(false, Ordering::Relaxed);
                on_delta(StreamDelta::Info {
                    text: format!("{} can't call tools; continuing as chat-only", self.model),
                });
                self.send_once(req, on_delta).await
            }
            Err(e) if is_oom(&e) && self.num_ctx() > 4096 => {
                let ctx = self.num_ctx();
                let next = (ctx / 2 / 1024 * 1024).max(4096);
                self.num_ctx.store(next, Ordering::Relaxed);
                {
                    let mut c = self.calib.lock().unwrap();
                    c.spilled_ctx = Some(c.spilled_ctx.map_or(ctx, |s| s.min(ctx)));
                    tune::save_calibration(&self.calib_key, &c);
                }
                on_delta(StreamDelta::Info {
                    text: format!("out of memory at context {ctx}; retrying at {next}"),
                });
                self.send_once(req, on_delta).await
            }
            r => r,
        };
        if r.is_ok() {
            self.verify(on_delta).await;
        }
        r
    }
}

/// `<tool_call>{"name": .., "arguments": {..}}</tool_call>` blocks in plain
/// text: returns the text without them and the parsed calls. Blocks that
/// don't parse stay in the text.
pub fn text_tool_calls(text: &str) -> (String, Vec<(String, Value)>) {
    const OPEN: &str = "<tool_call>";
    const CLOSE: &str = "</tool_call>";
    let mut rest = String::new();
    let mut calls = Vec::new();
    let mut cur = text;
    while let Some(start) = cur.find(OPEN) {
        let after = &cur[start + OPEN.len()..];
        let Some(end) = after.find(CLOSE) else { break };
        let parsed = serde_json::from_str::<Value>(after[..end].trim())
            .ok()
            .and_then(|v| {
                let name = v["name"].as_str()?.to_owned();
                let args = match &v["arguments"] {
                    Value::String(s) => serde_json::from_str(s).ok()?,
                    o @ Value::Object(_) => o.clone(),
                    _ => json!({}),
                };
                Some((name, args))
            });
        match parsed {
            Some(c) => {
                rest.push_str(&cur[..start]);
                calls.push(c);
            }
            None => rest.push_str(&cur[..start + OPEN.len() + end + CLOSE.len()]),
        }
        cur = &after[end + CLOSE.len()..];
    }
    rest.push_str(cur);
    (rest, calls)
}

/// Folds Ollama's NDJSON stream into an `AssistantTurn`.
pub struct NdjsonAccumulator {
    model: String,
    text: String,
    calls: Vec<(String, Value)>,
    done_reason: Option<String>,
    usage: Usage,
    done: bool,
    pub thinking_chars: usize,
}

impl NdjsonAccumulator {
    pub fn new(model: String) -> Self {
        Self {
            model,
            text: String::new(),
            calls: vec![],
            done_reason: None,
            usage: Usage::default(),
            done: false,
            thinking_chars: 0,
        }
    }

    pub fn handle(&mut self, line: &str, on_delta: DeltaSink<'_>) -> Result<(), ProviderError> {
        let v: Value = serde_json::from_str(line)
            .map_err(|e| ProviderError::new(ErrorKind::Parse, format!("bad ndjson: {e}")))?;
        if let Some(e) = v.get("error") {
            let msg = e
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| e.to_string());
            return Err(ProviderError::new(ErrorKind::StreamBroken, msg));
        }
        let m = &v["message"];
        if let Some(t) = m["thinking"].as_str().filter(|t| !t.is_empty()) {
            self.thinking_chars += t.len();
            on_delta(StreamDelta::Thinking { text: t.into() });
        }
        if let Some(t) = m["content"].as_str().filter(|t| !t.is_empty()) {
            self.text.push_str(t);
            on_delta(StreamDelta::Text { text: t.into() });
        }
        for tc in m["tool_calls"].as_array().into_iter().flatten() {
            let name = tc
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let args = match tc.pointer("/function/arguments") {
                Some(Value::String(s)) => serde_json::from_str::<Value>(s)
                    .ok()
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({ crate::anthropic::INVALID_JSON_KEY: s })),
                Some(o @ Value::Object(_)) => o.clone(),
                _ => json!({}),
            };
            let id = tc["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("call_{}", self.calls.len()));
            on_delta(StreamDelta::ToolStart {
                id: id.clone(),
                name: name.clone(),
            });
            self.calls.push((id, json!({"name": name, "input": args})));
        }
        if v["done"].as_bool() == Some(true) {
            self.done = true;
            self.done_reason = v["done_reason"].as_str().map(str::to_owned);
            self.usage.input_tokens = v["prompt_eval_count"].as_u64().unwrap_or(0);
            self.usage.output_tokens = v["eval_count"].as_u64().unwrap_or(0);
            if let Some(mm) = v["model"].as_str() {
                self.model = mm.into();
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<AssistantTurn, ProviderError> {
        if !self.done {
            return Err(ProviderError::new(
                ErrorKind::StreamBroken,
                "stream ended before done",
            ));
        }
        // Qwen's docs: the server's parser sometimes misses a call and it
        // arrives as Hermes-style text. Recover it rather than lose the step.
        if self.calls.is_empty() {
            let (rest, found) = text_tool_calls(&self.text);
            if !found.is_empty() {
                self.text = rest;
                for (i, (name, input)) in found.into_iter().enumerate() {
                    self.calls.push((
                        format!("call_text_{i}"),
                        json!({"name": name, "input": input}),
                    ));
                }
            }
        }
        let mut content = Vec::new();
        if !self.text.trim().is_empty() {
            content.push(Block::text(self.text));
        }
        let has_calls = !self.calls.is_empty();
        for (id, c) in self.calls {
            content.push(Block::Known(KnownBlock::ToolUse {
                id,
                name: c["name"].as_str().unwrap_or("").to_owned(),
                input: c["input"].clone(),
            }));
        }
        let stop_reason = match (has_calls, self.done_reason.as_deref()) {
            (true, _) => StopReason::ToolUse,
            (_, Some("length")) => StopReason::MaxTokens,
            _ => StopReason::EndTurn,
        };
        Ok(AssistantTurn {
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop_reason,
            usage: self.usage,
            model: self.model,
            refusal_category: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_strips_v1() {
        assert_eq!(
            root_of("http://localhost:11434/v1/"),
            "http://localhost:11434"
        );
        assert_eq!(root_of("http://gpu:11434"), "http://gpu:11434");
    }

    #[test]
    fn accumulates_native_stream() {
        let mut a = NdjsonAccumulator::new("qwen3:8b".into());
        let sink = |_d: StreamDelta| {};
        for l in [
            r#"{"model":"qwen3:8b","message":{"role":"assistant","content":"","thinking":"hmm"},"done":false}"#,
            r#"{"model":"qwen3:8b","message":{"role":"assistant","content":"Checking."},"done":false}"#,
            r#"{"model":"qwen3:8b","message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"read_file","arguments":{"path":"a.py"}}}]},"done":false}"#,
            r#"{"model":"qwen3:8b","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":3100,"eval_count":42}"#,
        ] {
            a.handle(l, &sink).unwrap();
        }
        let t = a.finish().unwrap();
        assert_eq!(t.stop_reason, StopReason::ToolUse);
        assert_eq!(t.message.tool_calls()[0].input, json!({"path":"a.py"}));
        assert_eq!(t.usage.input_tokens, 3100);
        assert_eq!(t.message.text(), "Checking.");
    }

    #[test]
    fn missing_model_message_lists_pulled_models_and_pull_command() {
        let m = missing_model_message(
            "qwen3:8b",
            "http://localhost:11434",
            &["llama3.2:1b".into()],
        );
        assert!(m.contains("model 'qwen3:8b' not found"), "{m}");
        assert!(m.contains("pulled: llama3.2:1b"), "{m}");
        assert!(m.contains("ollama pull qwen3:8b"), "{m}");

        let m = missing_model_message("qwen3:4b", "http://localhost:11434", &[]);
        assert!(m.contains("no models pulled yet"), "{m}");
        assert!(m.contains("ollama pull qwen3:4b"), "{m}");
    }

    #[test]
    fn oom_detection() {
        assert!(is_oom(&ProviderError::new(
            ErrorKind::Server,
            "CUDA error: out of memory"
        )));
        assert!(is_oom(&ProviderError::new(
            ErrorKind::Server,
            "model requires more system memory (9.1 GiB) than is available"
        )));
        assert!(!is_oom(&ProviderError::new(
            ErrorKind::Server,
            "bad request"
        )));
    }

    #[test]
    fn recovers_tool_calls_printed_as_text() {
        let t = "I'll read it.\n<tool_call>\n{\"name\": \"read_file\", \"arguments\": {\"path\": \"a.py\"}}\n</tool_call>";
        let (rest, calls) = text_tool_calls(t);
        assert_eq!(rest.trim(), "I'll read it.");
        assert_eq!(
            calls,
            vec![("read_file".to_string(), json!({"path":"a.py"}))]
        );
        // Garbage stays as text.
        let (rest, calls) = text_tool_calls("<tool_call>not json</tool_call> ok");
        assert!(calls.is_empty() && rest.contains("not json"));

        let mut acc = NdjsonAccumulator::new("qwen3:8b".into());
        let sink = |_d: StreamDelta| {};
        acc.handle(
            &json!({"message":{"role":"assistant","content":t},"done":true,"done_reason":"stop"})
                .to_string(),
            &sink,
        )
        .unwrap();
        let turn = acc.finish().unwrap();
        assert_eq!(turn.stop_reason, StopReason::ToolUse);
        assert_eq!(turn.message.tool_calls()[0].name, "read_file");
    }
}
