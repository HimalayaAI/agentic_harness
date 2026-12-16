//! `hal login` and `hal admin …`: the client side of `hald`.
//!
//! Credentials are per org server: ~/.config/hal/orgs/<host>/credentials
//! (0600), used only while the organization plan is active (the individual
//! plan has no connection). Before first boot (no profile) the older single
//! file ~/.config/hal/credentials still works. The sandbox masks both paths,
//! so sandboxed commands can't read the token.

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub gateway_url: String,
    pub token: String,
    /// The account's role at login (guests get the guest floor, §9).
    #[serde(default)]
    pub role: String,
}

/// Logged in as a guest (and not overriding the token with HAL_TOKEN).
pub fn is_guest() -> bool {
    std::env::var_os("HAL_TOKEN").is_none() && load_credentials().is_some_and(|c| c.role == "guest")
}

/// The active plan's credentials file: None on the individual plan.
pub fn credentials_path() -> Option<PathBuf> {
    use hal_ui::profile::Deployment;
    match crate::profile::load()
        .ok()
        .flatten()
        .map(|p| p.deployment())
    {
        None => dirs::config_dir().map(|d| d.join("hal").join("credentials")),
        Some(Deployment::Individual) | Some(Deployment::Organization { server: None }) => None,
        Some(Deployment::Organization { server: Some(s) }) => {
            crate::profile::org_credentials_path(&s)
        }
    }
}

pub fn load_credentials() -> Option<Credentials> {
    let s = std::fs::read_to_string(credentials_path()?).ok()?;
    toml::from_str(&s).ok()
}

/// Save a login under its org server and make that org the active plan.
fn save_credentials(c: &Credentials) -> Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let p = crate::profile::org_credentials_path(&c.gateway_url).context("no config directory")?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&p)?;
    f.write_all(toml::to_string(c)?.as_bytes())?;
    if let Some(note) = crate::profile::joined(&c.gateway_url)? {
        println!("{note}");
    }
    Ok(p)
}

struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Client {
    fn from_env() -> Result<Self> {
        let creds = load_credentials();
        let base = std::env::var("HAL_GATEWAY_URL")
            .ok()
            .or_else(|| creds.as_ref().map(|c| c.gateway_url.clone()))
            .context("not logged in: run `hal login <gateway-url> <token>`")?;
        let token = std::env::var("HAL_TOKEN")
            .ok()
            .or_else(|| creds.map(|c| c.token))
            .context("not logged in: run `hal login <gateway-url> <token>`")?;
        Ok(Self::new(base, token))
    }

    fn new(base: String, token: String) -> Self {
        Self {
            http: reqwest::Client::new(),
            base: base.trim_end_matches('/').to_string(),
            token,
        }
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let mut r = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("x-api-key", &self.token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let resp = r
            .send()
            .await
            .with_context(|| format!("reaching {}", self.base))?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let msg = v["error"]["message"].as_str().unwrap_or("request failed");
            bail!("{status}: {msg}");
        }
        Ok(v)
    }
}

/// GET an admin endpoint with your login (for the TUI's /admin panel).
/// Give someone a different role (admins only).
pub async fn admin_set_role(email: &str, role: &str) -> Result<()> {
    Client::from_env()?
        .call(
            reqwest::Method::PUT,
            "/admin/users/role",
            Some(serde_json::json!({"email": email, "role": role})),
        )
        .await?;
    Ok(())
}

pub async fn admin_get(path: &str) -> Result<Value> {
    Client::from_env()?
        .call(reqwest::Method::GET, path, None)
        .await
}

/// Upload a session log's new lines to the gateway's session store
/// (findings/00 §9). The count already sent is kept next to the log in
/// `<log>.synced`; the server's reply is authoritative, so a lost sidecar or
/// a retry costs a resend, never a gap or a duplicate.
pub async fn sync_session(log: &std::path::Path) -> Result<i64> {
    let creds = load_credentials().context("not logged in")?;
    if creds.role == "guest" {
        bail!("guest sessions stay on this machine");
    }
    let base = std::env::var("HAL_GATEWAY_URL").unwrap_or(creds.gateway_url);
    let token = std::env::var("HAL_TOKEN").unwrap_or(creds.token);
    let id = log
        .file_stem()
        .and_then(|s| s.to_str())
        .context("session file name")?
        .to_string();
    let side = log.with_extension("synced");
    let mut from: i64 = std::fs::read_to_string(&side)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let raw = std::fs::read_to_string(log)?;
    // Only whole lines: a line still being written ends without '\n'.
    let complete = raw.rfind('\n').map_or("", |i| &raw[..=i]);
    let lines: Vec<&str> = complete.lines().collect();
    let first: Value = lines
        .first()
        .and_then(|l| serde_json::from_str(l).ok())
        .unwrap_or(Value::Null);
    let workspace = first["workspace"]
        .as_str()
        .and_then(|w| std::path::Path::new(w).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let model = first["model"].as_str().unwrap_or("").to_string();
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;
    let url = format!("{}/v1/hal/sessions/{id}/events", base.trim_end_matches('/'));
    for _ in 0..100 {
        if from as usize >= lines.len() {
            break;
        }
        let end = (from as usize + 500).min(lines.len());
        // Unparsable lines (a torn write) are sent as a marker so line
        // numbers stay aligned with the local log.
        let records: Vec<Value> = lines[from as usize..end]
            .iter()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|_| json!({"type": "unparsable"})))
            .collect();
        let resp = http
            .post(&url)
            .header("x-api-key", &token)
            .json(
                &json!({"from": from, "records": records, "workspace": workspace, "model": model}),
            )
            .send()
            .await?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        match (status.as_u16(), v["stored"].as_i64()) {
            (200 | 409, Some(n)) => from = n,
            _ => bail!(
                "session sync: {}",
                v["error"]["message"].as_str().unwrap_or(status.as_str())
            ),
        }
        let _ = std::fs::write(&side, from.to_string());
    }
    Ok(from)
}

/// For the TUI: sync a session log after each turn (members logged in to a
/// gateway, unless `[sync] sessions = false`).
pub fn sync_source(enabled: bool) -> Option<hal_tui::SyncSource> {
    let creds = load_credentials()?;
    if !enabled || creds.role == "guest" {
        return None;
    }
    Some(std::sync::Arc::new(|path: std::path::PathBuf| {
        Box::pin(async move {
            if let Err(e) = sync_session(&path).await {
                tracing_note(&format!("session sync: {e}"));
            }
        })
    }))
}

/// Sync failures never interrupt work; they're noted for `hal doctor`.
fn tracing_note(msg: &str) {
    if let Some(d) = dirs::cache_dir() {
        let p = d.join("hal").join("sync.log");
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
        {
            let _ = writeln!(f, "{} {msg}", chrono::Utc::now().to_rfc3339());
        }
    }
}

/// The gateway's Commons for the agent's tools (findings/00 §7).
pub struct CommonsClient {
    http: reqwest::Client,
    base: String,
    token: String,
    model: String,
    /// Filled in once the session log exists.
    pub session: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl CommonsClient {
    /// When logged in to a gateway (HAL_TOKEN overrides the stored token).
    pub fn from_login(model: &str) -> Option<Self> {
        let creds = load_credentials()?;
        Some(Self {
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .ok()?,
            base: std::env::var("HAL_GATEWAY_URL")
                .unwrap_or(creds.gateway_url)
                .trim_end_matches('/')
                .to_string(),
            token: std::env::var("HAL_TOKEN").unwrap_or(creds.token),
            model: model.to_string(),
            session: Default::default(),
        })
    }

    async fn call(
        &self,
        m: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        let mut r = self
            .http
            .request(m, format!("{}{path}", self.base))
            .header("x-api-key", &self.token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let resp = r
            .send()
            .await
            .map_err(|e| format!("gateway unreachable: {e}"))?;
        let ok = resp.status().is_success();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if ok {
            Ok(v)
        } else {
            Err(v["error"]["message"]
                .as_str()
                .unwrap_or("the gateway refused the request")
                .to_string())
        }
    }
}

#[async_trait::async_trait]
impl hal_tools::commons::CommonsApi for CommonsClient {
    async fn search(&self, body: Value) -> Result<Value, String> {
        let mut body = body;
        if let Some(s) = self.session.lock().unwrap().clone() {
            body["session_id"] = json!(s);
        }
        self.call(reqwest::Method::POST, "/v1/hal/commons/search", Some(body))
            .await
    }
    async fn get(&self, id: &str) -> Result<Value, String> {
        if uuid_like(id) {
            self.call(
                reqwest::Method::GET,
                &format!("/v1/hal/commons/findings/{id}"),
                None,
            )
            .await
        } else {
            Err("not a finding id".into())
        }
    }
    async fn save(&self, body: Value) -> Result<Value, String> {
        self.call(
            reqwest::Method::POST,
            "/v1/hal/commons/findings",
            Some(body),
        )
        .await
    }
    async fn confirm(&self, id: &str) -> Result<Value, String> {
        if !uuid_like(id) {
            return Err("not a finding id".into());
        }
        let s = self.session.lock().unwrap().clone();
        self.call(
            reqwest::Method::POST,
            &format!("/v1/hal/commons/findings/{id}/confirm"),
            Some(json!({"visibility": "team", "session_id": s})),
        )
        .await
    }
    fn provenance(&self) -> Value {
        json!({
            "session_id": self.session.lock().unwrap().clone(),
            "model": self.model,
            "harness": format!("hal {}", env!("CARGO_PKG_VERSION")),
        })
    }
}

/// 8-4-4-4-12 hex: ids go into URL paths, so nothing else may.
fn uuid_like(s: &str) -> bool {
    s.len() == 36
        && s.chars().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// What the team has accepted (its playbook and routing switch), and what
/// the caller's org role may use.
#[derive(Debug, Clone, Default)]
pub struct TeamState {
    pub playbook: Vec<String>,
    pub routine_local: bool,
    pub role: Option<String>,
    /// None from servers that predate org roles.
    pub grants: Option<std::collections::BTreeMap<String, hal_proto::functions::Grant>>,
}

/// `/v1/hal/me` for the team state (None when not logged in or unreachable
/// within 3 s: work never waits on the gateway).
pub async fn team_state() -> Option<TeamState> {
    let creds = load_credentials();
    let base = std::env::var("HAL_GATEWAY_URL")
        .ok()
        .or_else(|| creds.as_ref().map(|c| c.gateway_url.clone()))?;
    let token = std::env::var("HAL_TOKEN")
        .ok()
        .or_else(|| creds.map(|c| c.token))?;
    team_state_with(&base, &token).await
}

/// The team state for a given token (a job run's token: the job's team).
pub async fn team_state_with(base: &str, token: &str) -> Option<TeamState> {
    let v: Value = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .ok()?
        .get(format!("{}/v1/hal/me", base.trim_end_matches('/')))
        .header("x-api-key", token)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    Some(TeamState {
        playbook: v["playbook"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|l| l.as_str().map(str::to_string))
                    .take(200)
                    .collect()
            })
            .unwrap_or_default(),
        routine_local: v["routine_local"] == true,
        role: v["role"].as_str().map(str::to_string),
        grants: serde_json::from_value(v["grants"].clone()).ok(),
    })
}

/// For the TUI: fetch this user's gateway budget (None when not logged in to
/// a gateway, or when it can't be reached within 3 s).
pub fn budget_source() -> Option<hal_tui::BudgetSource> {
    let creds = load_credentials()?;
    let base = std::env::var("HAL_GATEWAY_URL").unwrap_or(creds.gateway_url);
    let token = std::env::var("HAL_TOKEN").unwrap_or(creds.token);
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .ok()?;
    Some(std::sync::Arc::new(move || {
        let (http, base, token) = (http.clone(), base.clone(), token.clone());
        Box::pin(async move {
            let v: Value = http
                .get(format!("{}/v1/hal/me", base.trim_end_matches('/')))
                .header("x-api-key", token)
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?
                .json()
                .await
                .ok()?;
            let usd = |k: &str| v[k].as_i64().map(|m| m as f64 / 1e6);
            Some(hal_tui::Budget {
                team: v["team"].as_str().unwrap_or("").to_string(),
                email: v["email"].as_str().unwrap_or("").to_string(),
                role: v["role"].as_str().unwrap_or("").to_string(),
                user_spent: usd("user_spent_micros").unwrap_or(0.0),
                user_cap: usd("user_cap_micros"),
                team_spent: usd("team_spent_micros").unwrap_or(0.0),
                team_cap: usd("team_cap_micros"),
            })
        })
    }))
}

/// Check the token against the gateway, then store it.
pub async fn login(url: &str, token: &str) -> Result<i32> {
    let c = Client::new(url.to_string(), token.to_string());
    let me = c
        .call(reqwest::Method::GET, "/admin/whoami", None)
        .await
        .context("the gateway rejected this token")?;
    let p = save_credentials(&Credentials {
        gateway_url: c.base.clone(),
        token: token.to_string(),
        role: me["role"].as_str().unwrap_or("").to_string(),
    })?;
    println!(
        "logged in as {} ({}) in team {} · saved to {}",
        me["email"].as_str().unwrap_or("?"),
        me["role"].as_str().unwrap_or("?"),
        me["team"].as_str().unwrap_or("?"),
        p.display()
    );
    Ok(0)
}

fn host_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "cli".into())
}

/// Device login (RFC 8628): show a code, wait while a person approves it in
/// the console, then save the token minted for this machine.
pub async fn login_device(url: &str) -> Result<i32> {
    let base = url.trim_end_matches('/').to_string();
    let http = reqwest::Client::new();
    let name = format!("hal on {}", host_name());
    let start: Value = http
        .post(format!("{base}/auth/device"))
        .json(&json!({"client_name": name}))
        .send()
        .await
        .with_context(|| format!("reaching {base}"))?
        .error_for_status()
        .context("the gateway refused to start a device login")?
        .json()
        .await?;
    let device = start["device_code"].as_str().context("no device_code")?;
    let code = start["user_code"].as_str().unwrap_or("?");
    let uri = start["verification_uri"].as_str().unwrap_or("");
    let full = start["verification_uri_complete"].as_str().unwrap_or(uri);
    let mut interval = start["interval"].as_u64().unwrap_or(5).max(1);
    let expires = start["expires_in"].as_u64().unwrap_or(600);
    eprintln!("To sign in, open {full}");
    eprintln!("and approve the code  {code}");
    eprintln!("(or ask an admin to approve it for you). Waiting…");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(expires);
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
        if std::time::Instant::now() > deadline {
            bail!("the code expired; run `hal login {base}` again");
        }
        let resp = http
            .post(format!("{base}/auth/device/token"))
            .json(&json!({"device_code": device, "client_name": name}))
            .send()
            .await?;
        let ok = resp.status().is_success();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if ok {
            let token = v["token"].as_str().context("no token in the reply")?;
            let role = v["role"].as_str().unwrap_or("").to_string();
            let p = save_credentials(&Credentials {
                gateway_url: base.clone(),
                token: token.to_string(),
                role: role.clone(),
            })?;
            println!(
                "logged in as {} ({role}) in team {} · token {}… expires {} · saved to {}",
                v["email"].as_str().unwrap_or("?"),
                v["team"].as_str().unwrap_or("?"),
                v["handle"].as_str().unwrap_or("?"),
                v["expires_at"]
                    .as_str()
                    .unwrap_or("?")
                    .get(..10)
                    .unwrap_or("?"),
                p.display()
            );
            return Ok(0);
        }
        match v["error"].as_str().unwrap_or("") {
            "authorization_pending" => {}
            "slow_down" => interval += 5,
            "access_denied" => bail!("the login was denied in the console"),
            "expired_token" => bail!("the code expired; run `hal login {base}` again"),
            other => bail!("device login failed: {other}"),
        }
    }
}

/// Redeem an invite: the token is created for, and only ever seen by, this machine.
pub async fn login_invite(url: &str, code: &str) -> Result<i32> {
    let base = url.trim_end_matches('/').to_string();
    let host = host_name();
    let resp = reqwest::Client::new()
        .post(format!("{base}/auth/invite"))
        .json(&json!({"code": code, "name": host}))
        .send()
        .await
        .with_context(|| format!("reaching {base}"))?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!(
            "{}",
            v["error"]["message"]
                .as_str()
                .unwrap_or("the invite was refused")
        );
    }
    let token = v["token"].as_str().context("no token in the reply")?;
    let role = v["role"].as_str().unwrap_or("").to_string();
    let p = save_credentials(&Credentials {
        gateway_url: base,
        token: token.to_string(),
        role: role.clone(),
    })?;
    if role == "guest" {
        println!(
            "guest account: sessions run sandboxed, local models by default (or your own key, which stays on this machine); this login lasts 8 hours"
        );
    }
    println!(
        "logged in as {} in team {} · token {}… expires {} · saved to {}",
        v["email"].as_str().unwrap_or("?"),
        v["team"].as_str().unwrap_or("?"),
        v["handle"].as_str().unwrap_or("?"),
        v["expires_at"]
            .as_str()
            .unwrap_or("?")
            .get(..10)
            .unwrap_or("?"),
        p.display()
    );
    Ok(0)
}

#[derive(Subcommand, Debug)]
pub enum AdminCmd {
    /// Who the current token belongs to.
    Whoami,
    /// Create a one-time invite code (7 days) that a member redeems with `hal login --invite`.
    Invite {
        email: String,
        #[arg(long)]
        team: String,
        /// Lifetime of the token the invite becomes.
        #[arg(long, default_value_t = 90)]
        days: i32,
    },
    /// Manage users.
    #[command(subcommand)]
    User(UserCmd),
    /// Manage teams.
    #[command(subcommand)]
    Team(TeamCmd),
    /// Issue or revoke virtual tokens.
    #[command(subcommand)]
    Token(TokenCmd),
    /// Monthly budgets.
    #[command(subcommand)]
    Budget(BudgetCmd),
    /// This month's spend per user and team.
    Usage,
    /// Roles: what each role may use (every function on, off or hidden).
    #[command(subcommand)]
    Role(RoleCmd),
}

#[derive(Subcommand, Debug)]
pub enum RoleCmd {
    /// Every role, with how many people hold it.
    List,
    /// One role's grant for every function.
    Show { name: String },
    /// A new role, starting from another role's grants (default: member).
    Add {
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long)]
        from: Option<String>,
    },
    /// Remove a role nobody holds (built-in roles stay).
    Remove { name: String },
    /// Turn a function on, off or hidden for a role (`hal admin role functions` lists them).
    Set {
        name: String,
        function: String,
        #[arg(value_parser = ["on", "off", "hidden"])]
        state: String,
    },
    /// The functions a role can be granted.
    Functions,
}

#[derive(Subcommand, Debug)]
pub enum UserCmd {
    Add {
        email: String,
        /// Any role the org has (built in: admin, member, guest).
        #[arg(long, default_value = "member")]
        role: String,
        #[arg(long, default_value = "")]
        name: String,
        /// Account lifetime in days (guests: default 14; guests always end).
        #[arg(long)]
        days: Option<i64>,
    },
    List,
    /// Give a user another role (any role `hal admin role list` shows).
    Role {
        email: String,
        role: String,
    },
    /// Allow or stop a user's use of the org's Claude (guests start without it).
    Claude {
        email: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum TeamCmd {
    Add {
        name: String,
        /// Monthly budget in USD.
        #[arg(long)]
        budget: Option<f64>,
    },
    List,
    /// Add a user to a team.
    Member {
        team: String,
        email: String,
        #[arg(long)]
        lead: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum BudgetCmd {
    /// Set a monthly budget in USD for a user or a team ("none" removes it).
    Set {
        #[arg(long, conflicts_with = "team", required_unless_present = "team")]
        user: Option<String>,
        #[arg(long)]
        team: Option<String>,
        usd: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum TokenCmd {
    Issue {
        email: String,
        #[arg(long)]
        team: String,
        #[arg(long, default_value_t = 90)]
        days: i64,
        #[arg(long, default_value = "")]
        name: String,
    },
    Revoke {
        handle: String,
    },
}

pub async fn admin(cmd: AdminCmd) -> Result<i32> {
    use reqwest::Method as M;
    let c = Client::from_env()?;
    let usd = |m: &Value| {
        m.as_f64()
            .map(|v| format!("${v:.2}"))
            .unwrap_or_else(|| "-".into())
    };
    match cmd {
        AdminCmd::Whoami => {
            let v = c.call(M::GET, "/admin/whoami", None).await?;
            let f = |k: &str| v[k].as_str().unwrap_or("?").to_string();
            println!("{} · {} · team {}", f("email"), f("role"), f("team"));
        }
        AdminCmd::Invite { email, team, days } => {
            let v = c
                .call(
                    M::POST,
                    "/admin/invites",
                    Some(json!({"email": email, "team": team, "token_days": days})),
                )
                .await?;
            println!(
                "invite for {email} in {team} (single use, expires {}):",
                v["expires_at"]
                    .as_str()
                    .unwrap_or("?")
                    .get(..10)
                    .unwrap_or("?")
            );
            let code = v["code"].as_str().unwrap_or("");
            println!("  link:  {}/join/{code}", c.base);
            println!(
                "  they run `hal setup --invite {}/join/{code}` (or pick \"With my organization\" at first boot and paste the link)",
                c.base
            );
            println!("  or:    hal login {} --invite {code}", c.base);
        }
        AdminCmd::User(UserCmd::Claude { email, state }) => {
            let allow = state == "on";
            c.call(
                M::PUT,
                "/admin/users/claude",
                Some(json!({"email": email, "allow": allow})),
            )
            .await?;
            println!(
                "{email}: org Claude {}",
                if allow { "allowed" } else { "off" }
            );
        }
        AdminCmd::User(UserCmd::Add {
            email,
            role,
            name,
            days,
        }) => {
            c.call(
                M::POST,
                "/admin/users",
                Some(json!({"email": email, "role": role, "name": name, "days": days})),
            )
            .await?;
            if role == "guest" {
                println!(
                    "added {email} as a guest for {} days (8-hour logins, sandboxed, no org Claude unless `hal admin user claude {email} on`)",
                    days.unwrap_or(14)
                );
            } else {
                println!("added {email} as {role}");
            }
        }
        AdminCmd::User(UserCmd::Role { email, role }) => {
            c.call(
                M::PUT,
                "/admin/users/role",
                Some(json!({"email": email, "role": role})),
            )
            .await?;
            println!("{email} is now {role}");
        }
        AdminCmd::Role(cmd) => role_cmd(&c, cmd).await?,
        AdminCmd::User(UserCmd::List) => {
            let v = c.call(M::GET, "/admin/users", None).await?;
            println!("{:<32} {:<7} {:>10}  teams", "email", "role", "cap/month");
            for u in v.as_array().into_iter().flatten() {
                println!(
                    "{:<32} {:<7} {:>10}  {}{}",
                    u["email"].as_str().unwrap_or(""),
                    u["role"].as_str().unwrap_or(""),
                    usd(&u["monthly_cap_usd"]),
                    u["teams"].as_str().unwrap_or(""),
                    if u["disabled"].as_bool() == Some(true) {
                        "  (disabled)"
                    } else {
                        ""
                    }
                );
            }
        }
        AdminCmd::Team(TeamCmd::Add { name, budget }) => {
            c.call(
                M::POST,
                "/admin/teams",
                Some(json!({"name": name, "monthly_budget_usd": budget})),
            )
            .await?;
            println!("created team {name}");
        }
        AdminCmd::Team(TeamCmd::List) => {
            let v = c.call(M::GET, "/admin/teams", None).await?;
            println!("{:<24} {:>8} {:>10}", "team", "members", "cap/month");
            for t in v.as_array().into_iter().flatten() {
                println!(
                    "{:<24} {:>8} {:>10}",
                    t["name"].as_str().unwrap_or(""),
                    t["members"],
                    usd(&t["monthly_cap_usd"])
                );
            }
        }
        AdminCmd::Team(TeamCmd::Member { team, email, lead }) => {
            let role = if lead { "lead" } else { "member" };
            c.call(
                M::POST,
                &format!("/admin/teams/{team}/members"),
                Some(json!({"email": email, "role": role})),
            )
            .await?;
            println!("{email} is now a {role} of {team}");
        }
        AdminCmd::Token(TokenCmd::Issue {
            email,
            team,
            days,
            name,
        }) => {
            let v = c
                .call(
                    M::POST,
                    "/admin/tokens",
                    Some(json!({"email": email, "team": team, "expires_days": days, "name": name})),
                )
                .await?;
            println!(
                "token for {email} in {team} (shown once, expires {}):",
                v["expires_at"].as_str().unwrap_or("?")
            );
            println!("  {}", v["token"].as_str().unwrap_or(""));
            println!(
                "handle {} · they run: hal login {} <token>",
                v["handle"].as_str().unwrap_or(""),
                c.base
            );
        }
        AdminCmd::Token(TokenCmd::Revoke { handle }) => {
            c.call(M::DELETE, &format!("/admin/tokens/{handle}"), None)
                .await?;
            println!("revoked {handle}");
        }
        AdminCmd::Budget(BudgetCmd::Set {
            user,
            team,
            usd: amount,
        }) => {
            let monthly: Option<f64> = match amount.as_str() {
                "none" | "off" => None,
                a => Some(
                    a.trim_start_matches('$')
                        .parse()
                        .context("budget must be a number of USD or `none`")?,
                ),
            };
            c.call(
                M::PUT,
                "/admin/budgets",
                Some(json!({"user": user, "team": team, "monthly_usd": monthly})),
            )
            .await?;
            let who = user
                .map(|u| format!("user {u}"))
                .or(team.map(|t| format!("team {t}")))
                .unwrap_or_default();
            match monthly {
                Some(m) => println!("{who}: ${m:.2} per month"),
                None => println!("{who}: no cap"),
            }
        }
        AdminCmd::Usage => {
            let v = c.call(M::GET, "/admin/usage", None).await?;
            println!(
                "{:<32} {:<16} {:>8} {:>10} {:>12} {:>10}",
                "user", "team", "requests", "cost", "input tok", "output tok"
            );
            let mut total = 0i64;
            for r in v.as_array().into_iter().flatten() {
                let micros = r["cost_micros"].as_i64().unwrap_or(0);
                total += micros;
                println!(
                    "{:<32} {:<16} {:>8} {:>10} {:>12} {:>10}",
                    r["email"].as_str().unwrap_or(""),
                    r["team"].as_str().unwrap_or(""),
                    r["requests"],
                    format!("${:.4}", micros as f64 / 1e6),
                    r["input_tokens"],
                    r["output_tokens"]
                );
            }
            println!("total this month: ${:.4}", total as f64 / 1e6);
        }
    }
    Ok(0)
}

fn print_role(r: &Value) {
    use hal_proto::functions::FUNCTIONS;
    println!(
        "{}{}  ({} people){}",
        r["name"].as_str().unwrap_or("?"),
        if r["builtin"] == true {
            " [built in]"
        } else {
            ""
        },
        r["users"],
        r["description"]
            .as_str()
            .filter(|d| !d.is_empty())
            .map(|d| format!(" - {d}"))
            .unwrap_or_default()
    );
    let mut group = "";
    for f in FUNCTIONS {
        if f.group != group {
            group = f.group;
            println!("  {group}");
        }
        println!(
            "    {:<20} {:<7} {}",
            f.id,
            r["grants"][f.id].as_str().unwrap_or("?"),
            f.label
        );
    }
}

async fn role_cmd(c: &Client, cmd: RoleCmd) -> Result<()> {
    use reqwest::Method as M;
    // Role names go into URL paths.
    if let RoleCmd::Remove { name } | RoleCmd::Set { name, .. } = &cmd
        && !hal_proto::functions::valid_role_name(name)
    {
        bail!("{name:?} isn't a role name");
    }
    match cmd {
        RoleCmd::List => {
            let v = c.call(M::GET, "/admin/roles", None).await?;
            println!("{:<20} {:>6}  {:<9} description", "role", "people", "");
            for r in v["roles"].as_array().into_iter().flatten() {
                println!(
                    "{:<20} {:>6}  {:<9} {}",
                    r["name"].as_str().unwrap_or(""),
                    r["users"],
                    if r["builtin"] == true { "built in" } else { "" },
                    r["description"].as_str().unwrap_or("")
                );
            }
        }
        RoleCmd::Show { name } => {
            let v = c.call(M::GET, "/admin/roles", None).await?;
            let r = v["roles"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["name"] == name.as_str())
                .with_context(|| format!("no role {name} (see `hal admin role list`)"))?;
            print_role(r);
        }
        RoleCmd::Add {
            name,
            description,
            from,
        } => {
            let r = c
                .call(
                    M::POST,
                    "/admin/roles",
                    Some(json!({"name": name, "description": description, "from": from})),
                )
                .await?;
            print_role(&r);
        }
        RoleCmd::Remove { name } => {
            c.call(M::DELETE, &format!("/admin/roles/{name}"), None)
                .await?;
            println!("removed role {name}");
        }
        RoleCmd::Set {
            name,
            function,
            state,
        } => {
            let r = c
                .call(
                    M::PUT,
                    &format!("/admin/roles/{name}/grants"),
                    Some(json!({"function": function, "state": state})),
                )
                .await?;
            println!(
                "{name}: {function} is {}",
                r["grants"][function.as_str()].as_str().unwrap_or("?")
            );
        }
        RoleCmd::Functions => {
            for f in hal_proto::functions::FUNCTIONS {
                println!(
                    "{:<20} {:<9} {} - {}",
                    f.id,
                    format!("{:?}", f.enforced).to_lowercase(),
                    f.label,
                    f.description
                );
            }
        }
    }
    Ok(())
}
