//! Runs inside the sandbox as `hal __egress-bridge <socket> <port> -- cmd..`.
//! Listens on 127.0.0.1:<port> (the sandbox's own loopback), forwards each
//! connection to the egress proxy's Unix socket, and runs the command with
//! proxy variables set. Exits with the command's status.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;

pub const SANDBOX_SOCKET: &str = "/tmp/.hal-egress.sock";
pub const BRIDGE_PORT: u16 = 3128;

pub fn run(socket: &Path, port: u16, program: &str, args: &[String]) -> i32 {
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("hal egress bridge: cannot listen on 127.0.0.1:{port}: {e}");
            return 125;
        }
    };
    let sock = socket.to_path_buf();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let sock = sock.clone();
            std::thread::spawn(move || {
                if let Ok(up) = UnixStream::connect(&sock) {
                    pipe(conn, up);
                }
            });
        }
    });
    let proxy = format!("http://127.0.0.1:{port}");
    let status = Command::new(program)
        .args(args)
        .envs(
            [
                "HTTP_PROXY",
                "HTTPS_PROXY",
                "http_proxy",
                "https_proxy",
                "npm_config_proxy",
                "npm_config_https_proxy",
            ]
            .map(|k| (k, proxy.as_str())),
        )
        .env("NO_PROXY", "localhost,127.0.0.1,::1")
        .env("no_proxy", "localhost,127.0.0.1,::1")
        .env("HAL_EGRESS", "proxy")
        .status();
    match status {
        Ok(s) => s.code().unwrap_or(128),
        Err(e) => {
            eprintln!("hal egress bridge: {program}: {e}");
            127
        }
    }
}

fn pipe(tcp: TcpStream, unix: UnixStream) {
    let (mut t_r, mut u_w) = match (tcp.try_clone(), unix.try_clone()) {
        (Ok(t), Ok(u)) => (t, u),
        _ => return,
    };
    let (mut u_r, mut t_w) = (unix, tcp);
    let up = std::thread::spawn(move || {
        copy(&mut t_r, &mut u_w);
        let _ = u_w.shutdown(Shutdown::Write);
    });
    copy(&mut u_r, &mut t_w);
    let _ = t_w.shutdown(Shutdown::Write);
    let _ = up.join();
}

fn copy(r: &mut impl Read, w: &mut impl Write) {
    let mut buf = [0u8; 16 * 1024];
    loop {
        match r.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if w.write_all(&buf[..n]).is_err() {
                    return;
                }
            }
        }
    }
}
