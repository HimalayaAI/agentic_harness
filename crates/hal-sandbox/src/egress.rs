//! Egress proxy for sandboxed commands (findings/00 §9, 11 §6).
//!
//! The sandbox keeps `--unshare-net`: there is no route out. HAL runs this
//! proxy on a Unix socket on the host and bind-mounts only that socket into
//! the sandbox, where `hal __egress-bridge` exposes it as 127.0.0.1:3128 and
//! sets `HTTP(S)_PROXY` (the Codex / sandbox-runtime design).
//!
//! The proxy allows a request only if the host is on the allowlist AND every
//! address it connects to is public: loopback, private, link-local (cloud
//! metadata), CGNAT and ULA ranges are refused after DNS resolution, so an
//! allowlisted name can't be pointed at the LAN.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UnixListener, UnixStream};

/// Domains a sandboxed command may reach.
#[derive(Debug, Clone, Default)]
pub struct Allowlist {
    /// `example.com` (also matches subdomains, ports 80/443), `*.example.com`
    /// (subdomains only), or `host:port` for another port.
    pub entries: Vec<String>,
    /// Tests only: allow loopback/private targets.
    pub allow_private: bool,
}

impl Allowlist {
    pub fn new(entries: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            entries: entries
                .into_iter()
                .map(|e| e.into().trim().to_ascii_lowercase())
                .filter(|e| !e.is_empty())
                .collect(),
            allow_private: false,
        }
    }

    pub fn allows(&self, host: &str, port: u16) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.entries.iter().any(|e| {
            let (pat, want_port) = match e.rsplit_once(':') {
                Some((h, p)) if !h.contains(':') && p.parse::<u16>().is_ok() => {
                    (h, Some(p.parse::<u16>().unwrap()))
                }
                _ => (e.as_str(), None),
            };
            let port_ok = match want_port {
                Some(p) => p == port,
                None => port == 443 || port == 80,
            };
            let host_ok = if let Some(suffix) = pat.strip_prefix("*.") {
                host.ends_with(&format!(".{suffix}"))
            } else {
                host == pat || host.ends_with(&format!(".{pat}"))
            };
            port_ok && host_ok
        })
    }
}

/// Addresses a sandboxed command must never reach through the proxy.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public_v4(v4);
            }
            let seg = v6.segments();
            let v4 = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
            match (seg[0], seg[1]) {
                // An IPv4 address in another coat: NAT64 and 6to4.
                (0x64, 0xff9b) => seg[2..6] == [0; 4] && public_v4(v4(seg[6], seg[7])),
                (0x2002, _) => public_v4(v4(seg[1], seg[2])),
                // Teredo, and addresses for documentation.
                (0x2001, 0 | 0xdb8) => false,
                // Global unicast is 2000::/3; everything else (loopback,
                // unique local, link-local, multicast, ::a.b.c.d) isn't.
                _ => (seg[0] & 0xe000) == 0x2000,
            }
        }
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local() // 169.254/16: cloud metadata
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        || o[0] >= 240 // reserved
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // CGNAT 100.64/10
        || (o[0] == 198 && (o[1] & 0xfe) == 18)) // benchmarking 198.18/15
}

/// A running proxy. Dropping it stops the proxy and removes the socket.
pub struct EgressProxy {
    pub socket: PathBuf,
    denied: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for EgressProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EgressProxy")
            .field("socket", &self.socket)
            .finish()
    }
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.socket);
    }
}

impl EgressProxy {
    /// Listen on `socket` (its parent directory should be private to the user).
    pub fn start(socket: &Path, allow: Allowlist) -> std::io::Result<Self> {
        let _ = std::fs::remove_file(socket);
        let listener = UnixListener::bind(socket)?;
        let denied = Arc::new(Mutex::new(Vec::new()));
        let d2 = denied.clone();
        let allow = Arc::new(allow);
        let task = tokio::spawn(async move {
            while let Ok((conn, _)) = listener.accept().await {
                let (a, d) = (allow.clone(), d2.clone());
                tokio::spawn(async move {
                    let _ = handle(conn, &a, &d).await;
                });
            }
        });
        Ok(Self {
            socket: socket.to_path_buf(),
            denied,
            task,
        })
    }

    /// Hosts refused since the last call, deduplicated, for the tool result.
    pub fn take_denied(&self) -> Vec<String> {
        let mut d = std::mem::take(&mut *self.denied.lock().unwrap());
        d.sort();
        d.dedup();
        d
    }
}

/// A parsed proxy request head.
#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    /// CONNECT tunnel (HTTPS) vs plain HTTP forwarding.
    pub tunnel: bool,
    /// For plain HTTP: the request line rewritten to origin-form.
    pub request_line: String,
}

/// Parse the first line of a proxy request.
pub fn parse_request_line(line: &str) -> Option<Target> {
    let mut it = line.split_whitespace();
    let (method, uri, version) = (it.next()?, it.next()?, it.next()?);
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = split_host_port(uri, 443)?;
        return Some(Target {
            host,
            port,
            tunnel: true,
            request_line: String::new(),
        });
    }
    let rest = uri.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let authority = authority.rsplit('@').next()?; // drop userinfo
    let (host, port) = split_host_port(authority, 80)?;
    Some(Target {
        host,
        port,
        tunnel: false,
        request_line: format!("{method} {path} {version}"),
    })
}

fn split_host_port(s: &str, default: u16) -> Option<(String, u16)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None => default,
        };
        return Some((h.to_string(), port));
    }
    match s.rsplit_once(':') {
        Some((h, p)) => Some((h.to_string(), p.parse().ok()?)),
        None => Some((s.to_string(), default)),
    }
    .filter(|(h, _)| !h.is_empty())
}

const MAX_HEAD: usize = 16 * 1024;

async fn handle(
    mut conn: UnixStream,
    allow: &Allowlist,
    denied: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(1024);
    let head_end = loop {
        let mut chunk = [0u8; 2048];
        let n = conn.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_HEAD {
            return reply(&mut conn, 431, "request head too large").await;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let Some(t) = head.lines().next().and_then(parse_request_line) else {
        return reply(&mut conn, 400, "HAL egress proxy: unsupported request").await;
    };
    let addr = match authorize(&t, allow).await {
        Ok(a) => a,
        Err(why) => {
            denied.lock().unwrap().push(t.host.clone());
            let msg = format!("HAL egress proxy: {}:{} blocked: {why}", t.host, t.port);
            return reply(&mut conn, 403, &msg).await;
        }
    };
    let mut upstream = match TcpStream::connect(addr).await {
        Ok(s) => s,
        Err(e) => return reply(&mut conn, 502, &format!("HAL egress proxy: {e}")).await,
    };
    if t.tunnel {
        conn.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
        if buf.len() > head_end {
            upstream.write_all(&buf[head_end..]).await?;
        }
    } else {
        // Origin-form request line, no proxy headers, one request per
        // connection (so a reused connection can't switch hosts).
        let mut out = format!("{}\r\n", t.request_line);
        for line in head.lines().skip(1) {
            let lower = line.to_ascii_lowercase();
            if line.is_empty()
                || lower.starts_with("proxy-")
                || lower.starts_with("connection:")
                || lower.starts_with("keep-alive:")
            {
                continue;
            }
            out.push_str(line);
            out.push_str("\r\n");
        }
        out.push_str("Connection: close\r\n\r\n");
        upstream.write_all(out.as_bytes()).await?;
        upstream.write_all(&buf[head_end..]).await?;
    }
    let _ = tokio::io::copy_bidirectional(&mut conn, &mut upstream).await;
    Ok(())
}

async fn authorize(t: &Target, allow: &Allowlist) -> Result<SocketAddr, String> {
    if !allow.allows(&t.host, t.port) {
        return Err("not in the network allowlist".into());
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((t.host.as_str(), t.port))
        .await
        .map_err(|e| format!("DNS lookup failed: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err("DNS returned no addresses".into());
    }
    // Every address must be public, or a name could flip between a public
    // and a private answer (DNS rebinding).
    if !allow.allow_private && addrs.iter().any(|a| !is_public(a.ip())) {
        return Err("resolves to a private or local address".into());
    }
    Ok(addrs[0])
}

async fn reply(conn: &mut UnixStream, code: u16, msg: &str) -> std::io::Result<()> {
    let reason = match code {
        400 => "Bad Request",
        403 => "Forbidden",
        431 => "Request Header Fields Too Large",
        _ => "Bad Gateway",
    };
    let body = format!("{msg}\n");
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\nX-Hal-Egress: denied\r\n\r\n{body}",
        body.len()
    );
    conn.write_all(resp.as_bytes()).await?;
    conn.shutdown().await
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_matching() {
        let a = Allowlist::new(["pypi.org", "*.githubusercontent.com", "example.com:8443"]);
        assert!(a.allows("pypi.org", 443));
        assert!(a.allows("files.pypi.org", 443));
        assert!(a.allows("PyPI.org.", 80));
        assert!(!a.allows("pypi.org", 22));
        assert!(!a.allows("evilpypi.org", 443));
        assert!(!a.allows("pypi.org.evil.com", 443));
        assert!(a.allows("raw.githubusercontent.com", 443));
        assert!(!a.allows("githubusercontent.com", 443));
        assert!(a.allows("example.com", 8443));
        assert!(!a.allows("example.com", 443));
    }

    #[test]
    fn private_ranges_are_refused() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "::127.0.0.1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
            "2001:0:1::1",
            "240.0.0.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "151.101.0.223",
            "140.82.112.3",
            "2606:4700::6810:84e5",
            "64:ff9b::5db8:d822",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn parses_proxy_request_lines() {
        assert_eq!(
            parse_request_line("CONNECT pypi.org:443 HTTP/1.1"),
            Some(Target {
                host: "pypi.org".into(),
                port: 443,
                tunnel: true,
                request_line: String::new()
            })
        );
        let t = parse_request_line("GET http://user:pw@example.com:8080/a?b=1 HTTP/1.1").unwrap();
        assert_eq!(
            (t.host.as_str(), t.port, t.tunnel),
            ("example.com", 8080, false)
        );
        assert_eq!(t.request_line, "GET /a?b=1 HTTP/1.1");
        let t = parse_request_line("GET http://example.com HTTP/1.0").unwrap();
        assert_eq!((t.port, t.request_line.as_str()), (80, "GET / HTTP/1.0"));
        assert_eq!(parse_request_line("GET /relative HTTP/1.1"), None);
        let t = parse_request_line("CONNECT [2606:4700::1]:443 HTTP/1.1").unwrap();
        assert_eq!(t.host, "2606:4700::1");
    }
}
