//! End to end: a sandboxed command reaches an allowlisted host only through
//! HAL's egress proxy, via the real `hal __egress-bridge`.

use hal_sandbox::egress::{Allowlist, EgressProxy};
use hal_sandbox::{Egress, SandboxConfig};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn http_server() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nhello\n",
                    )
                    .await;
            });
        }
    });
    port
}

#[tokio::test]
async fn sandboxed_command_reaches_only_allowlisted_hosts() {
    if !hal_sandbox::available()
        || std::process::Command::new("curl")
            .arg("--version")
            .output()
            .is_err()
    {
        eprintln!("bwrap or curl unavailable; skipping");
        return;
    }
    let port = http_server().await;
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let mut allow = Allowlist::new([format!("127.0.0.1:{port}")]);
    allow.allow_private = true; // the test server is on loopback
    let proxy = EgressProxy::start(&dir.path().join("egress.sock"), allow).unwrap();
    let proxy = Arc::new(proxy);
    let cfg = SandboxConfig {
        masked: vec![],
        egress: Some(Egress {
            proxy: proxy.clone(),
            bridge_exe: env!("CARGO_BIN_EXE_hal").into(),
        }),
        ..SandboxConfig::new(&ws)
    };
    let script = format!(
        "curl -s --noproxy '' -x \"$HTTP_PROXY\" http://127.0.0.1:{port}/ ; \
         curl -s -p --noproxy '' -x \"$HTTP_PROXY\" http://127.0.0.1:{port}/tunnel | sed 's/^/tunnel:/' ; \
         curl -s http://blocked.example/ ; \
         curl -s --noproxy '*' --max-time 3 http://1.1.1.1/ >/dev/null 2>&1 || echo direct-blocked"
    );
    let (prog, argv) = hal_sandbox::wrap(&cfg, "bash", &["-c".into(), script]);
    let out = tokio::process::Command::new(prog)
        .args(argv)
        .output()
        .await
        .unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    let e = String::from_utf8_lossy(&out.stderr);
    assert!(s.contains("hello"), "allowlisted host via proxy:\n{s}\n{e}");
    assert!(
        s.contains("tunnel:hello"),
        "CONNECT tunnel (the HTTPS path):\n{s}\n{e}"
    );
    assert!(
        s.contains("blocked.example:80 blocked: not in the network allowlist"),
        "proxy env is set and denies others:\n{s}\n{e}"
    );
    assert!(
        s.contains("direct-blocked"),
        "no direct route out:\n{s}\n{e}"
    );
    assert_eq!(proxy.take_denied(), vec!["blocked.example".to_string()]);
}
