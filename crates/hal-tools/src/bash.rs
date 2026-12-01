//! Shell tool. Runs under the bubblewrap sandbox when it is active.

use crate::{CallInfo, Tool, ToolCtx, ToolOutput, ToolSpec, cap_output, str_arg};
use async_trait::async_trait;
use hal_proto::{Effects, ToolDef};
use serde_json::{Value, json};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub struct Bash(ToolSpec);

const DEFAULT_TIMEOUT_MS: u64 = 120_000;
const MAX_TIMEOUT_MS: u64 = 600_000;

impl Bash {
    pub fn new() -> Self {
        Self(ToolSpec {
            def: ToolDef {
                name: "bash".into(),
                description: "Run a bash command in the workspace and return exit code, stdout and stderr. \
                    Use it for builds, tests, git and other CLIs. Prefer read_file/grep/glob/edit_file for \
                    reading, searching and editing files. Commands run in a sandbox: the workspace is \
                    writable, the rest of the filesystem is read-only, secrets are hidden, and there is \
                    no network unless the user allowed it. Long output is truncated (full log saved to a \
                    file). Each call is a fresh shell: cd and exported variables do not persist."
                    .into(),
                input_schema: json!({"type":"object","additionalProperties":false,"required":["command"],"properties":{
                    "command":{"type":"string"},
                    "timeout_ms":{"type":"integer","minimum":1000,"maximum":MAX_TIMEOUT_MS,
                                  "description":"Default 120000"},
                    "why":{"type":"string","description":"Short reason, shown to the user if approval is needed"}}}),
            },
            effects: Effects::External,
            parallel_safe: false,
            timeout: Duration::from_millis(DEFAULT_TIMEOUT_MS),
            max_result_tokens: 4_000,
        })
    }
}

impl Default for Bash {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for Bash {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        let cmd = str_arg(input, "command").unwrap_or("").to_owned();
        CallInfo {
            summary: format!("bash: {}", first_line(&cmd)),
            paths: vec![ctx.workspace.clone()],
            command: Some(cmd),
        }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let cmd = str_arg(&input, "command").unwrap_or("").to_owned();
        let timeout = Duration::from_millis(
            input
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_TIMEOUT_MS)
                .min(MAX_TIMEOUT_MS),
        );
        let args = vec!["-c".to_string(), cmd];
        let (prog, argv) = if ctx.sandbox.active() {
            hal_sandbox::wrap(&ctx.sandbox, "bash", &args)
        } else {
            ("bash".to_string(), args)
        };
        if let Some(e) = &ctx.sandbox.egress {
            e.proxy.take_denied(); // only report what this command hit
        }
        let started = Instant::now();
        let mut child = match Command::new(prog)
            .args(argv)
            .current_dir(&ctx.workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .process_group(0)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => return ToolOutput::err("SPAWN_FAILED", e.to_string(), ""),
        };
        let mut so = child.stdout.take().unwrap();
        let mut se = child.stderr.take().unwrap();
        let read = async {
            let (mut a, mut b) = (Vec::new(), Vec::new());
            let _ = tokio::join!(so.read_to_end(&mut a), se.read_to_end(&mut b));
            (a, b)
        };
        let res = tokio::time::timeout(timeout, async {
            let (o, e) = read.await;
            let status = child.wait().await;
            (o, e, status)
        })
        .await;
        let ms = started.elapsed().as_millis();
        let (stdout, stderr, code, timed_out) = match res {
            Ok((o, e, st)) => (o, e, st.ok().and_then(|s| s.code()).unwrap_or(-1), false),
            Err(_) => {
                if let Some(pid) = child.id() {
                    // Kill the whole process group so children don't linger.
                    let _ = std::process::Command::new("kill")
                        .args(["-9", &format!("-{pid}")])
                        .status();
                }
                let _ = child.kill().await;
                (vec![], vec![], -1, true)
            }
        };
        let stdout = String::from_utf8_lossy(&stdout);
        let stderr = String::from_utf8_lossy(&stderr);
        let mut body = format!(
            "[exit={code} ms={ms}{}]\n",
            if ctx.sandbox.active() {
                " sandboxed"
            } else {
                ""
            }
        );
        if timed_out {
            body.push_str(&format!("TIMEOUT after {}ms; the process group was killed. Use a longer timeout_ms or run it in the background with output to a file.\n", timeout.as_millis()));
        }
        if let Some(e) = &ctx.sandbox.egress {
            let blocked = e.proxy.take_denied();
            if !blocked.is_empty() {
                body.push_str(&format!(
                    "NETWORK_BLOCKED: {} (not in the network allowlist, or resolves to a private address)\n\
                     hint: don't work around it. Tell the user which domain is needed and why; they can allow it \
                     with --allow-domain or network.allow in ~/.config/hal/config.toml\n",
                    blocked.join(", ")
                ));
            }
        }
        // Failures first: put stderr before stdout when the command failed.
        let (first, second, fl, sl) = if code != 0 {
            (&stderr, &stdout, "stderr", "stdout")
        } else {
            (&stdout, &stderr, "stdout", "stderr")
        };
        for (label, s) in [(fl, first), (sl, second)] {
            if !s.trim().is_empty() {
                body.push_str(&format!("--- {label}\n{}", s));
                if !s.ends_with('\n') {
                    body.push('\n');
                }
            }
        }
        ToolOutput {
            text: cap_output(&body, self.0.max_result_tokens, ctx, "bash"),
            is_error: code != 0 || timed_out,
        }
    }
}

fn first_line(s: &str) -> String {
    let l = s.lines().next().unwrap_or("");
    if s.lines().count() > 1 {
        format!("{l} …")
    } else {
        l.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_ctx;

    #[tokio::test]
    async fn runs_and_reports_failures_first() {
        let (_d, ctx) = test_ctx();
        let b = Bash::new();
        let ok = b.run(json!({"command":"echo hi"}), &ctx).await;
        assert!(!ok.is_error && ok.text.contains("[exit=0") && ok.text.contains("hi"));
        let bad = b
            .run(json!({"command":"echo out; echo boom >&2; exit 3"}), &ctx)
            .await;
        assert!(bad.is_error);
        assert!(bad.text.find("boom").unwrap() < bad.text.find("out").unwrap());
    }

    #[tokio::test]
    async fn times_out() {
        let (_d, ctx) = test_ctx();
        let r = Bash::new()
            .run(json!({"command":"sleep 5","timeout_ms":1000}), &ctx)
            .await;
        assert!(r.is_error && r.text.contains("TIMEOUT"), "{}", r.text);
    }
}
