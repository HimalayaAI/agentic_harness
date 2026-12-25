//! Signing in to remote MCP servers: API keys and OAuth (browser sign-in).
//!
//! Each server's secret is one private file (0600) in
//! `~/.config/hal/mcp-auth/`, hidden from the sandbox. It's tied to the URL
//! it was made for: point the server somewhere else and the old key or
//! token is not sent there.
//!
//! OAuth is the MCP authorization flow, done by rmcp: discovery, dynamic
//! client registration, PKCE, and a one-time listener on 127.0.0.1 that the
//! browser returns to.

use crate::mcp::{self, ServerCfg};
use async_trait::async_trait;
use reqwest::Url;
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession,
    CredentialRefreshGuard, CredentialStore, StoredCredentials,
};
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// How long a sign-in waits for the browser.
pub const LOGIN_WAIT: Duration = Duration::from_secs(300);

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Secret {
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oauth: Option<StoredCredentials>,
    /// New with every sign-in, kept when its tokens are refreshed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    login: Option<String>,
}

/// Where the secrets are kept.
#[derive(Clone)]
pub struct Secrets {
    dir: PathBuf,
}

/// What a connection signs in with.
pub(crate) enum Auth {
    None,
    Key(String),
    SignIn(Box<AuthorizationManager>),
}

impl Secrets {
    pub fn user() -> Option<Self> {
        Some(Self::at(dirs::config_dir()?.join("hal").join("mcp-auth")))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path(&self, server: &str) -> PathBuf {
        // Names come from the config file: keep them inside the directory.
        let safe: String = server
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                    (b as char).to_string()
                } else {
                    format!("%{b:02x}")
                }
            })
            .collect();
        self.dir.join(format!("{safe}.json"))
    }

    /// The server's secret, if it was made for this URL.
    fn load(&self, server: &str, url: &str) -> Option<Secret> {
        let s: Secret = serde_json::from_slice(&std::fs::read(self.path(server)).ok()?).ok()?;
        (s.url == url).then_some(s)
    }

    fn save(&self, server: &str, s: &Secret) -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let p = self.path(server);
        let tmp = p.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&serde_json::to_vec(s)?)?;
        f.sync_all()?;
        std::fs::rename(tmp, p)
    }

    /// Keep an API key for this server (sent as a bearer token).
    pub fn set_key(&self, server: &str, url: &str, key: &str) -> Result<(), String> {
        check_private(url)?;
        self.save(
            server,
            &Secret {
                url: url.into(),
                key: Some(key.into()),
                oauth: None,
                login: None,
            },
        )
        .map_err(|e| format!("can't save the key: {e}"))
    }

    /// Forget the server's key or sign-in. True if there was one.
    pub fn forget(&self, server: &str) -> bool {
        let _ = std::fs::remove_file(self.path(server).with_extension("lock"));
        std::fs::remove_file(self.path(server)).is_ok()
    }

    /// "API key", "signed in", or None.
    pub fn describe(&self, server: &str, cfg: &ServerCfg) -> Option<&'static str> {
        if cfg.key_env.is_some() {
            return Some("API key");
        }
        let s = self.load(server, cfg.url.as_deref()?)?;
        if s.key.is_some() {
            Some("API key")
        } else {
            s.oauth.map(|_| "signed in")
        }
    }

    /// Tells one key or sign-in from another, without giving it away.
    pub(crate) fn identity(&self, server: &str, cfg: &ServerCfg) -> Option<String> {
        let key = match &cfg.key_env {
            Some(v) => std::env::var(v).ok()?,
            None => {
                let s = self.load(server, cfg.url.as_deref()?)?;
                s.key.or(s.login).unwrap_or_else(|| "signed in".into())
            }
        };
        Some(mcp::hex(&key))
    }

    pub(crate) async fn auth(&self, server: &str, cfg: &ServerCfg) -> Result<Auth, String> {
        let url = cfg.url.as_deref().unwrap_or_default();
        if let Some(var) = &cfg.key_env {
            check_private(url)?;
            return match std::env::var(var) {
                Ok(k) if !k.trim().is_empty() => Ok(Auth::Key(k.trim().into())),
                _ => Err(format!("its key is read from ${var}, which isn't set")),
            };
        }
        let Some(s) = self.load(server, url) else {
            return Ok(Auth::None);
        };
        check_private(url)?;
        if let Some(k) = s.key {
            return Ok(Auth::Key(k));
        }
        if s.oauth.is_none() {
            return Ok(Auth::None);
        }
        let mut m = manager(url).await.map_err(|e| e.to_string())?;
        m.set_credential_store(self.store(server, url));
        match m.initialize_from_store().await {
            Ok(true) => Ok(Auth::SignIn(Box::new(m))),
            Ok(false) => Ok(Auth::None),
            Err(e) => Err(format!("can't use the saved sign-in: {e}")),
        }
    }

    fn store(&self, server: &str, url: &str) -> Store {
        Store {
            secrets: self.clone(),
            server: server.into(),
            url: url.into(),
            login: None,
        }
    }
}

/// rmcp's view of one server's file: refreshed tokens are written back.
struct Store {
    secrets: Secrets,
    server: String,
    url: String,
    /// Set while signing in: marks what is saved as a new sign-in.
    login: Option<String>,
}

fn store_err(e: impl std::fmt::Display) -> AuthError {
    AuthError::CredentialStoreError(e.to_string())
}

#[async_trait]
impl CredentialStore for Store {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        Ok(self
            .secrets
            .load(&self.server, &self.url)
            .and_then(|s| s.oauth))
    }
    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let login = self.login.clone().or_else(|| {
            let s = self.secrets.load(&self.server, &self.url)?;
            s.login
        });
        self.secrets
            .save(
                &self.server,
                &Secret {
                    url: self.url.clone(),
                    key: None,
                    oauth: Some(credentials),
                    login,
                },
            )
            .map_err(store_err)
    }
    async fn clear(&self) -> Result<(), AuthError> {
        let _ = std::fs::remove_file(self.secrets.path(&self.server));
        Ok(())
    }
    /// Two HAL sessions must not both spend a single-use refresh token.
    async fn acquire_refresh_guard(&self) -> Result<Option<CredentialRefreshGuard>, AuthError> {
        let p = self.secrets.path(&self.server).with_extension("lock");
        let f = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
            let f = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(p)?;
            f.lock()?;
            Ok(f)
        })
        .await
        .map_err(store_err)?
        .map_err(store_err)?;
        Ok(Some(CredentialRefreshGuard::new(f)))
    }
}

// ------------------------------------------------------------------ URLs

fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_private(),
        IpAddr::V6(v) => v.is_loopback() || v.is_unique_local(),
    }
}

/// A server URL HAL accepts: http(s), with no password in it.
pub fn check_url(url: &str) -> Result<Url, String> {
    let u = Url::parse(url).map_err(|e| format!("{url} isn't a URL: {e}"))?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return Err("the URL must start with http:// or https://".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("leave the user name and password out of the URL; use a key".into());
    }
    Ok(u)
}

/// Keys and tokens go over plain http only inside your own network.
fn check_private(url: &str) -> Result<(), String> {
    let u = check_url(url)?;
    let host = u
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_string();
    let local = match host.parse::<IpAddr>() {
        Ok(ip) => private_ip(ip),
        Err(_) => {
            !host.contains('.')
                || [".local", ".lan", ".internal", ".home.arpa", ".localhost"]
                    .iter()
                    .any(|s| host.ends_with(s))
        }
    };
    if u.scheme() == "https" || local {
        Ok(())
    } else {
        Err(format!(
            "HAL won't send a key or sign-in to {host} over plain http; use https"
        ))
    }
}

async fn manager(url: &str) -> Result<AuthorizationManager, AuthError> {
    // An on-prem server's sign-in page is usually on the private network
    // too; a public server must not point HAL at one.
    let on_prem = match Url::parse(url) {
        Ok(u) => {
            let host = u.host_str().unwrap_or_default().to_string();
            let port = u.port_or_known_default().unwrap_or(443);
            match tokio::net::lookup_host((host.trim_matches(['[', ']']), port)).await {
                Ok(a) => {
                    let ips: Vec<IpAddr> = a.map(|a| a.ip()).collect();
                    !ips.is_empty() && ips.iter().all(|i| private_ip(*i))
                }
                Err(_) => false,
            }
        }
        Err(_) => false,
    };
    if on_prem {
        AuthorizationManager::new_allowing_private_addresses(url).await
    } else {
        AuthorizationManager::new(url).await
    }
}

// --------------------------------------------------------------- sign-in

/// Sign in to a server in the browser and keep the tokens. `show` gets the
/// page to open (an error stops the sign-in). `pasted` can deliver the
/// address the browser ended on, for when it runs on another machine.
pub async fn login(
    secrets: &Secrets,
    server: &str,
    cfg: &ServerCfg,
    show: impl FnOnce(&str) -> Result<(), String>,
    pasted: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
) -> Result<(), String> {
    let Some(url) = cfg.url.as_deref() else {
        return Err(format!(
            "{server} runs on this machine, so there's nothing to sign in to"
        ));
    };
    if let Some(v) = &cfg.key_env {
        return Err(format!("{server} uses the key in ${v}, not a sign-in"));
    }
    check_private(url)?;
    // Ask without credentials: the refusal says where to sign in.
    let (challenge, refused) = match mcp::connect_with(server, cfg, Auth::None).await {
        Ok(_) => (None, false),
        Err(e) if e.needs_login => (e.challenge, true),
        Err(e) => return Err(e.to_string()),
    };
    let mut m = manager(url).await.map_err(|e| e.to_string())?;
    let found = m
        .resolve_metadata_from_challenge(challenge.as_deref())
        .await
        .map_err(|e| format!("can't find {server}'s sign-in page: {e}"))?;
    if !refused && !found.source.is_discovered() {
        return Err(format!("{server} works without signing in"));
    }
    m.set_metadata(found.metadata);
    m.set_credential_store(Store {
        login: Some(uuid::Uuid::new_v4().to_string()),
        ..secrets.store(server, url)
    });

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", cfg.callback_port.unwrap_or(0)))
        .await
        .map_err(|e| format!("can't listen for the browser: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let mut req = AuthorizationRequest::new(format!("http://127.0.0.1:{port}/callback"))
        .with_client_name("HAL")
        .with_initial_scope_selection();
    if let Some(id) = &cfg.client_id {
        req = req.with_preregistered_client(id);
    }
    let session = AuthorizationSession::new(m, req)
        .await
        .map_err(|(_, e)| match cfg.client_id {
            Some(_) => e.to_string(),
            None => format!(
                "{e}. If {server} doesn't let apps register themselves, use an API key, or register an app there and set its client_id"
            ),
        })?;
    let page = session.get_authorization_url().to_string();
    let parsed = check_url(&page).map_err(|_| "the server gave a bad sign-in address")?;
    let state = parsed
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .ok_or("the sign-in address has no state")?;
    show(&page)?;
    let back = tokio::time::timeout(LOGIN_WAIT, wait_for_browser(listener, port, state, pasted))
        .await
        .map_err(|_| "no sign-in within 5 minutes; try again")??;
    session
        .handle_callback_url(&back)
        .await
        .map_err(|e| format!("sign-in failed: {e}"))?;
    Ok(())
}

/// None: not an answer to this sign-in.
fn answer(url: &str, state: &str) -> Option<Result<String, String>> {
    let u = Url::parse(url.trim()).ok()?;
    let get = |k: &str| {
        u.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    if u.path() != "/callback" || get("state").as_deref() != Some(state) {
        return None;
    }
    if let Some(e) = get("error") {
        let why: String = get("error_description")
            .unwrap_or(e)
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        return Some(Err(format!("the server refused the sign-in: {why}")));
    }
    get("code").map(|_| Ok(u.to_string()))
}

async fn wait_for_browser(
    listener: tokio::net::TcpListener,
    port: u16,
    state: String,
    mut pasted: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
) -> Result<String, String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    loop {
        tokio::select! {
            Some(r) = rx.recv() => return r,
            line = async { match pasted.as_mut() {
                Some(p) => p.recv().await,
                None => std::future::pending().await,
            }} => match line {
                Some(l) => if let Some(r) = answer(&l, &state) { return r },
                None => pasted = None,
            },
            c = listener.accept() => {
                let Ok((sock, _)) = c else { continue };
                let (tx, state) = (tx.clone(), state.clone());
                // Browsers open spare connections: serve each on its own.
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(10),
                        serve_callback(sock, port, &state, tx),
                    ).await;
                });
            }
        }
    }
}

async fn serve_callback(
    mut sock: tokio::net::TcpStream,
    port: u16,
    state: &str,
    tx: tokio::sync::mpsc::UnboundedSender<Result<String, String>>,
) -> std::io::Result<()> {
    let mut buf = vec![];
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 32 * 1024 {
        let n = sock.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf);
    let mut line = head.lines().next().unwrap_or("").split(' ');
    let r = match (line.next(), line.next()) {
        (Some("GET"), Some(t)) => answer(&format!("http://127.0.0.1:{port}{t}"), state),
        _ => None,
    };
    let (status, text) = match &r {
        Some(Ok(_)) => (
            "200 OK",
            "Signed in. You can close this tab and go back to HAL.",
        ),
        Some(Err(_)) => (
            "200 OK",
            "The sign-in was refused. Go back to HAL to see why.",
        ),
        None => ("404 Not Found", "Not a HAL sign-in."),
    };
    let body = format!("<!doctype html><meta charset=utf-8><title>HAL</title><p>{text}</p>");
    sock.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await?;
    sock.shutdown().await?;
    if let Some(r) = r {
        let _ = tx.send(r);
    }
    Ok(())
}

/// Open a page in the user's browser. False when there isn't one here.
pub fn open_browser(url: &str) -> bool {
    if check_url(url).is_err() {
        return false;
    }
    let mac = cfg!(target_os = "macos");
    if !mac
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
    {
        return false;
    }
    let null = std::process::Stdio::null;
    std::process::Command::new(if mac { "open" } else { "xdg-open" })
        .arg(url)
        .stdin(null())
        .stdout(null())
        .stderr(null())
        .spawn()
        .map(|mut c| {
            std::thread::spawn(move || c.wait());
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Form, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Redirect, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Fake {
        base: String,
        /// Access tokens that work now.
        good: Arc<Mutex<Vec<String>>>,
        grants: Arc<Mutex<Vec<String>>>,
    }

    async fn rpc(State(f): State<Fake>, h: HeaderMap, Json(m): Json<Value>) -> Response {
        let tok = h
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if !f.good.lock().unwrap().iter().any(|g| g == tok) {
            return (
                StatusCode::UNAUTHORIZED,
                [(
                    "www-authenticate",
                    format!(
                        "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
                        f.base
                    ),
                )],
            )
                .into_response();
        }
        let result = match m["method"].as_str().unwrap_or("") {
            "initialize" => json!({"protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1"}}),
            "tools/list" => json!({"tools": [{"name": "echo", "description": "Say it back",
                "inputSchema": {"type": "object"}}]}),
            "tools/call" => json!({"content": [{"type": "text",
                "text": format!("you said {}", m["params"]["arguments"]["x"])}]}),
            _ if m.get("id").is_none() => return StatusCode::ACCEPTED.into_response(),
            _ => {
                return Json(json!({"jsonrpc": "2.0", "id": m["id"],
                    "error": {"code": -32601, "message": "method not found"}}))
                .into_response();
            }
        };
        Json(json!({"jsonrpc": "2.0", "id": m["id"], "result": result})).into_response()
    }

    async fn token(State(f): State<Fake>, Form(q): Form<HashMap<String, String>>) -> Json<Value> {
        let kind = q["grant_type"].clone();
        if kind == "authorization_code" {
            assert_eq!(q["code"], "c0de");
            assert!(q.contains_key("code_verifier"), "PKCE");
        }
        f.grants.lock().unwrap().push(kind);
        let t = format!("tok{}", f.grants.lock().unwrap().len());
        *f.good.lock().unwrap() = vec![t.clone()];
        Json(
            json!({"access_token": t, "token_type": "Bearer", "expires_in": 3600, "refresh_token": "r"}),
        )
    }

    async fn fake() -> Fake {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let f = Fake {
            base: format!("http://{}", l.local_addr().unwrap()),
            ..Default::default()
        };
        let b = f.base.clone();
        let resource = json!({"resource": format!("{b}/mcp"), "authorization_servers": [b]});
        let server = json!({"issuer": b, "authorization_endpoint": format!("{b}/authorize"),
            "token_endpoint": format!("{b}/token"), "registration_endpoint": format!("{b}/register"),
            "response_types_supported": ["code"], "code_challenge_methods_supported": ["S256"]});
        let app = Router::new()
            .route("/mcp", post(rpc))
            .route(
                "/.well-known/oauth-protected-resource",
                get(move || async move { Json(resource) }),
            )
            .route(
                "/.well-known/oauth-authorization-server",
                get(move || async move { Json(server) }),
            )
            .route(
                "/register",
                post(|Json(m): Json<Value>| async move {
                    (
                        StatusCode::CREATED,
                        Json(json!({"client_id": "hal-1", "redirect_uris": m["redirect_uris"]})),
                    )
                }),
            )
            .route(
                "/authorize",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    Redirect::to(&format!(
                        "{}?code=c0de&state={}",
                        q["redirect_uri"], q["state"]
                    ))
                }),
            )
            .route("/token", post(token))
            .with_state(f.clone());
        tokio::spawn(async move { axum::serve(l, app).await });
        f
    }

    fn cfg(url: String) -> ServerCfg {
        ServerCfg {
            url: Some(url),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn signs_in_with_the_browser_then_uses_and_refreshes_the_token() {
        let f = fake().await;
        let d = tempfile::tempdir().unwrap();
        let s = Secrets::at(d.path().join("auth"));
        let c = cfg(format!("{}/mcp", f.base));
        let e = mcp::connect_in(&s, "docs", &c).await.err().unwrap();
        assert!(e.needs_login, "{e}");
        assert!(e.to_string().contains("hal mcp login docs"), "{e}");

        login(
            &s,
            "docs",
            &c,
            |page| {
                let page = page.to_string();
                tokio::spawn(async move { reqwest::get(page).await.unwrap() });
                Ok(())
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(s.describe("docs", &c), Some("signed in"));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(s.path("docs"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        let conn = mcp::connect_in(&s, "docs", &c).await.unwrap();
        let tools = mcp::list_tools(&conn).await.unwrap();
        assert_eq!(tools[0]["name"], "echo");
        use crate::Tool;
        let t = mcp::McpTool::new(conn, &tools[0]);
        let ctx = crate::ToolCtx::new(
            d.path(),
            d.path().join("out"),
            hal_sandbox::SandboxConfig::new(d.path()),
        );
        let info = t.describe(&json!({"x": 1}), &ctx);
        assert!(info.summary.contains("sends to 127.0.0.1"));
        let out = t.run(json!({"x": 7}), &ctx).await;
        assert!(format!("{out:?}").contains("you said 7"), "{out:?}");

        // An expired token is refreshed, and the new one is kept.
        let mut sec = s.load("docs", c.url.as_deref().unwrap()).unwrap();
        sec.oauth.as_mut().unwrap().token_received_at = Some(1);
        s.save("docs", &sec).unwrap();
        mcp::connect_in(&s, "docs", &c).await.unwrap();
        assert_eq!(
            *f.grants.lock().unwrap(),
            ["authorization_code", "refresh_token"]
        );

        // Another URL under the same name gets nothing.
        let other = fake().await;
        let e = mcp::connect_in(&s, "docs", &cfg(format!("{}/mcp", other.base)))
            .await
            .err()
            .unwrap();
        assert!(e.needs_login);
        assert!(s.forget("docs"));
        assert!(
            mcp::connect_in(&s, "docs", &c)
                .await
                .err()
                .unwrap()
                .needs_login
        );
    }

    #[tokio::test]
    async fn an_api_key_is_sent_as_a_bearer_token() {
        let f = fake().await;
        f.good.lock().unwrap().push("k3y".into());
        let d = tempfile::tempdir().unwrap();
        let s = Secrets::at(d.path().into());
        let c = cfg(format!("{}/mcp", f.base));
        s.set_key("docs", c.url.as_deref().unwrap(), "k3y").unwrap();
        mcp::connect_in(&s, "docs", &c).await.unwrap();
        let missing = ServerCfg {
            key_env: Some("HAL_TEST_NO_SUCH_KEY".into()),
            ..c
        };
        let e = mcp::connect_in(&s, "docs", &missing).await.err().unwrap();
        assert!(e.to_string().contains("$HAL_TEST_NO_SUCH_KEY"), "{e}");
    }

    #[test]
    fn only_this_sign_ins_answer_counts() {
        let u = |q: &str| format!("http://127.0.0.1:1/callback?{q}");
        assert!(answer(&u("code=a&state=x"), "x").unwrap().is_ok());
        assert!(answer(&u("code=a&state=y"), "x").is_none());
        assert!(answer(&u("code=a"), "x").is_none());
        assert!(answer("http://127.0.0.1:1/other?code=a&state=x", "x").is_none());
        let e = answer(&u("error=access_denied&state=x"), "x").unwrap();
        assert!(e.unwrap_err().contains("access_denied"));
    }

    #[test]
    fn secrets_need_https_outside_the_private_network() {
        for ok in [
            "https://mcp.example.com/mcp",
            "http://localhost:3000/mcp",
            "http://192.168.1.5/mcp",
            "http://box:8000/mcp",
            "http://[::1]:9/mcp",
            "http://mcp.internal/mcp",
        ] {
            assert!(check_private(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://mcp.example.com/mcp",
            "http://8.8.8.8/mcp",
            "ftp://box/x",
            "https://me:pw@example.com/mcp",
        ] {
            assert!(check_private(bad).is_err(), "{bad}");
        }
    }
}
