//! T0 sandbox for member machines: bubblewrap (findings/00 §9, 04 §6.6).
//!
//! The root filesystem is read-only, the workspace is writable, `/tmp` is
//! private, secret directories are masked, and the network is cut unless
//! explicitly allowed. A sandboxed command can still read most of the
//! filesystem; the secret mask list is what keeps credentials out.
//! With an [`Egress`] set, the network stays cut but an allowlisting proxy
//! is reachable through a bridge (see `egress` and `bridge`).

pub mod bridge;
pub mod egress;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

/// Allowlisted network access for sandboxed commands.
#[derive(Debug, Clone)]
pub struct Egress {
    pub proxy: Arc<egress::EgressProxy>,
    /// The HAL binary, run inside the sandbox as `__egress-bridge`.
    pub bridge_exe: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SandboxConfig {
    pub enabled: bool,
    pub workspace: PathBuf,
    pub allow_network: bool,
    /// Mount the workspace read-only; only `extra_rw` paths stay writable
    /// (helper agents, which own just part of the repo).
    pub workspace_ro: bool,
    /// Extra writable paths (e.g. a cargo registry), opt-in.
    pub extra_rw: Vec<PathBuf>,
    /// Paths hidden from sandboxed processes.
    pub masked: Vec<PathBuf>,
    /// Hidden too, but may lie inside the workspace (held-out data).
    pub hidden: Vec<PathBuf>,
    /// Devices commands may use, e.g. /dev/nvidia0.
    pub devices: Vec<PathBuf>,
    /// Proxy for allowlisted domains when the network is otherwise cut.
    pub egress: Option<Egress>,
    /// The T1 tier for job runs (findings/00 §9): run the command under
    /// gVisor's `runsc` *inside* bubblewrap. bwrap keeps the file rules
    /// (read-only root, writable workspace, secrets masked, no network);
    /// gVisor adds its own kernel, so commands never make syscalls against
    /// the host kernel directly. Network-off only (no egress proxy yet).
    pub gvisor: Option<PathBuf>,
}

impl SandboxConfig {
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        Self {
            enabled: true,
            workspace: workspace.into(),
            allow_network: false,
            workspace_ro: false,
            extra_rw: vec![],
            masked: default_masked(),
            hidden: vec![],
            devices: vec![],
            egress: None,
            gvisor: None,
        }
    }
    pub fn disabled(workspace: impl Into<PathBuf>) -> Self {
        Self {
            enabled: false,
            ..Self::new(workspace)
        }
    }
    /// True when commands will actually run inside bubblewrap.
    pub fn active(&self) -> bool {
        self.enabled && available()
    }
}

/// Credentials and tokens that sandboxed commands must never read.
pub fn default_masked() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return vec![];
    };
    [
        ".ssh",
        ".aws",
        ".gnupg",
        ".config/gh",
        ".config/gcloud",
        ".azure",
        ".kube",
        ".docker",
        ".netrc",
        ".git-credentials",
        ".npmrc",
        ".pypirc",
        ".cargo/credentials.toml",
        ".claude",
        ".config/hal/credentials",
        ".config/hal/orgs",
        ".config/hal/individual",
        ".config/hal/mcp-auth",
        ".local/share/keyrings",
    ]
    .iter()
    .map(|p| home.join(p))
    .collect()
}

/// Whether bubblewrap exists and can create a namespace on this host.
pub fn available() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        Command::new("bwrap")
            .args([
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--unshare-net",
                "true",
            ])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    })
}

/// Build the argv for running `program args..` under bubblewrap.
pub fn wrap(cfg: &SandboxConfig, program: &str, args: &[String]) -> (String, Vec<String>) {
    let mut a: Vec<String> = Vec::new();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    push(&[
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
    ]);
    push(&[
        "--die-with-parent",
        "--new-session",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
    ]);
    let egress = cfg.egress.as_ref().filter(|_| !cfg.allow_network);
    if !cfg.allow_network {
        push(&["--unshare-net"]);
    }
    if let Some(e) = egress {
        // After `--tmpfs /tmp`, so the socket lands in the sandbox's /tmp.
        let sock = e.proxy.socket.to_string_lossy().to_string();
        a.extend(["--bind".into(), sock, bridge::SANDBOX_SOCKET.into()]);
        let exe = e.bridge_exe.to_string_lossy().to_string();
        a.extend(["--ro-bind".into(), exe.clone(), exe]);
    }
    for m in &cfg.masked {
        mask(&mut a, m);
    }
    let ws = cfg.workspace.to_string_lossy().to_string();
    let mount = if cfg.workspace_ro {
        "--ro-bind"
    } else {
        "--bind"
    };
    a.extend([mount.into(), ws.clone(), ws.clone()]);
    for p in &cfg.extra_rw {
        if p.exists() {
            let s = p.to_string_lossy().to_string();
            a.extend(["--bind".into(), s.clone(), s]);
        }
    }
    for m in &cfg.hidden {
        mask(&mut a, m);
    }
    for d in &cfg.devices {
        let s = d.to_string_lossy().to_string();
        a.extend(["--dev-bind-try".into(), s.clone(), s]);
    }
    a.extend(["--chdir".into(), ws, "--".into()]);
    if let Some(e) = egress {
        a.extend([
            e.bridge_exe.to_string_lossy().to_string(),
            "__egress-bridge".into(),
            bridge::SANDBOX_SOCKET.into(),
            bridge::BRIDGE_PORT.to_string(),
            "--".into(),
        ]);
    }
    if let Some(runsc) = cfg
        .gvisor
        .as_ref()
        .filter(|_| egress.is_none() && !cfg.allow_network)
    {
        // runsc do's own overlay is off: bwrap already made everything but
        // the workspace read-only, so writes land only where bwrap allows.
        let ws = cfg.workspace.to_string_lossy().to_string();
        a.extend([
            runsc.to_string_lossy().to_string(),
            "--rootless".into(),
            "--network=none".into(),
            "--ignore-cgroups".into(),
            "do".into(),
            "-force-overlay=false".into(),
            "-cwd".into(),
            ws,
        ]);
    }
    a.push(program.into());
    a.extend(args.iter().cloned());
    ("bwrap".into(), a)
}

/// Whether `runsc` works under bubblewrap on this host (rootless gVisor
/// needs user namespaces and its `gvisor-bin/` helpers next to it).
pub fn gvisor_available(runsc: &Path) -> bool {
    let d = std::env::temp_dir();
    let mut cfg = SandboxConfig::new(&d);
    cfg.gvisor = Some(runsc.to_path_buf());
    cfg.masked.clear();
    let (prog, args) = wrap(&cfg, "uname", &["-r".into()]);
    Command::new(prog)
        .args(args)
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("gvisor"))
        .unwrap_or(false)
}

fn mask(a: &mut Vec<String>, p: &Path) {
    let s = p.to_string_lossy().to_string();
    if p.is_dir() {
        a.extend(["--tmpfs".into(), s]);
    } else if p.exists() {
        a.extend(["--ro-bind".into(), "/dev/null".into(), s]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_shapes_argv() {
        let cfg = SandboxConfig {
            masked: vec![],
            hidden: vec![],
            devices: vec![],
            ..SandboxConfig::new("/work")
        };
        let (prog, argv) = wrap(&cfg, "bash", &["-c".into(), "ls".into()]);
        assert_eq!(prog, "bwrap");
        assert!(
            argv.windows(2).any(|w| w == ["--unshare-net", "--bind"])
                || argv.contains(&"--unshare-net".into())
        );
        let tail: Vec<_> = argv.iter().rev().take(4).rev().cloned().collect();
        assert_eq!(tail, vec!["--", "bash", "-c", "ls"]);
    }

    #[test]
    fn sandbox_blocks_network_and_masks_secrets() {
        if !available() {
            eprintln!("bwrap unavailable; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("hal-sbx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let secret_dir = dir.join("secret");
        std::fs::create_dir_all(&secret_dir).unwrap();
        std::fs::write(secret_dir.join("key"), "hunter2").unwrap();
        let ws = dir.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let cfg = SandboxConfig {
            masked: vec![secret_dir.clone()],
            hidden: vec![],
            devices: vec![],
            ..SandboxConfig::new(&ws)
        };
        let script = format!(
            "cat {}/key 2>/dev/null || echo masked; touch {}/ok && echo wrote; touch /etc/hal-x 2>/dev/null || echo ro",
            secret_dir.display(),
            ws.display()
        );
        let (p, argv) = wrap(&cfg, "bash", &["-c".into(), script]);
        let out = Command::new(p).args(argv).output().unwrap();
        let s = String::from_utf8_lossy(&out.stdout);
        assert!(s.contains("masked"), "{s}");
        assert!(s.contains("wrote"), "{s}");
        assert!(s.contains("ro"), "{s}");
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod gvisor_tests {
    use super::*;

    fn runsc() -> Option<PathBuf> {
        let p = dirs::home_dir()?.join(".local/bin/runsc");
        (p.is_file() && available() && gvisor_available(&p)).then_some(p)
    }

    /// bwrap outside, gVisor inside: gVisor's kernel, the workspace
    /// writable and persisted, the root read-only, secrets hidden, no network.
    #[test]
    fn gvisor_tier_keeps_the_file_rules_and_adds_a_kernel() {
        let Some(runsc) = runsc() else {
            eprintln!("runsc not usable here; skipping");
            return;
        };
        let d = tempfile::tempdir().unwrap();
        let ws = d.path().canonicalize().unwrap();
        let secret = tempfile::tempdir().unwrap();
        std::fs::write(secret.path().join("id_ed25519"), "PRIVATE").unwrap();
        let mut cfg = SandboxConfig::new(&ws);
        cfg.gvisor = Some(runsc);
        cfg.masked = vec![secret.path().to_path_buf()];
        let script = format!(
            "uname -r; echo ok > out.txt; cat {}/id_ed25519 2>/dev/null || echo hidden; \
             echo x > /etc/hal-gvisor-test 2>/dev/null && echo root-writable || echo root-ro; \
             (exec 3<>/dev/tcp/1.1.1.1/53) 2>/dev/null && echo net-yes || echo net-no",
            secret.path().display()
        );
        let (prog, args) = wrap(&cfg, "bash", &["-c".into(), script]);
        let o = Command::new(prog).args(args).output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(out.contains("gvisor"), "{out}");
        assert!(out.contains("hidden") && !out.contains("PRIVATE"), "{out}");
        assert!(out.contains("root-ro") && out.contains("net-no"), "{out}");
        assert_eq!(std::fs::read_to_string(ws.join("out.txt")).unwrap(), "ok\n");
        assert!(!Path::new("/etc/hal-gvisor-test").exists());
    }
}
