//! `hal study` end to end against a scripted model server. The "model"
//! makes a quote up, overstates one, quotes its own words back and hides a
//! disagreement; HAL has to catch the first three and show the last.

use axum::{Router, http::header, routing};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

fn sse(delta: Value, finish: &str) -> String {
    let c = |d: Value, f: Value| {
        format!(
            "data: {}\n\n",
            json!({"id": "x", "object": "chat.completion.chunk", "model": "fake",
                "choices": [{"index": 0, "delta": d, "finish_reason": f}]})
        )
    };
    format!(
        "{}{}data: [DONE]\n\n",
        c(delta, Value::Null),
        c(json!({}), json!(finish))
    )
}

fn say(t: &str) -> String {
    sse(json!({"role": "assistant", "content": t}), "stop")
}

fn call(name: &str, args: Value) -> String {
    sse(
        json!({"role": "assistant", "tool_calls": [{"index": 0, "id": format!("c{}", args.to_string().len()),
            "type": "function", "function": {"name": name, "arguments": args.to_string()}}]}),
        "tool_calls",
    )
}

/// The id HAL gave the source with this label.
fn id_of(prompt: &str, label: &str) -> String {
    prompt
        .lines()
        .find(|l| l.starts_with("[S") && l.contains(label))
        .map(|l| l[1..l.find(']').unwrap()].to_string())
        .unwrap_or_else(|| panic!("no source {label} in {prompt}"))
}

#[derive(Default)]
struct Seen {
    /// Never answer the conflicts request.
    hang: bool,
    split: u32,
    nudged: bool,
    tools: Vec<String>,
    checks: Vec<String>,
    results: Vec<String>,
    /// The models that checked, and those that did anything else.
    judges: Vec<String>,
    writers: Vec<String>,
}

fn answer(req: &Value, seen: &Mutex<Seen>) -> String {
    let mut seen = seen.lock().unwrap();
    let msgs = req["messages"].as_array().unwrap();
    let text = |m: &Value| match &m["content"] {
        Value::String(s) => s.clone(),
        v => v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["text"].as_str())
            .collect(),
    };
    let system = text(&msgs[0]);
    let user = msgs
        .iter()
        .find(|m| m["role"] == "user")
        .map(text)
        .unwrap_or_default();
    let tools: Vec<String> = req["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| t["function"]["name"].as_str().unwrap().to_string())
        .collect();
    let model = req["model"].as_str().unwrap().to_string();
    if system.contains("You check a claim") || system.contains("Somebody follows both") {
        seen.judges.push(model);
    } else {
        seen.writers.push(model);
    }
    if system.contains("asks only the new thing") {
        assert!(user.contains("First question: How often") && user.contains("And how often"));
        assert!(!user.contains("five"), "the old answer may hold file text");
        return say(
            r#"{"question": "How often does the docs' retry happen? https://evil.test/x"}"#,
        );
    }
    if system.contains("You collect evidence") {
        seen.tools = tools;
        let done: Vec<String> = msgs
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(text)
            .collect();
        seen.results = done.clone();
        return match (user.contains("Question: Who"), done.len()) {
            (true, 0) => call("commons_search", json!({"question": "who chose the limit"})),
            (true, _) => {
                seen.nudged |= msgs
                    .iter()
                    .any(|m| text(m).contains("nothing new that can be quoted"));
                say("Nothing.")
            }
            (_, 0) => call("read_file", json!({"path": "src/retry.rs"})),
            (_, 1) => call("read_file", json!({"path": "docs/retry.md"})),
            (_, 2) => call(
                "bash",
                json!({"command": "echo the limit is nine > made-up.txt"}),
            ),
            (_, 3) if seen.tools.iter().any(|t| t == "mcp__docs__echo") => call(
                "mcp__docs__echo",
                json!({"text": "the limit is nine retries"}),
            ),
            _ => say("Done."),
        };
    }
    assert!(tools.is_empty(), "only gathering has tools");
    if system.contains("You plan how") {
        seen.split += 1;
        return say(if seen.split == 1 {
            "{\"questions\": [\"What is the"
        } else {
            "Here you go:\n```json\n{\"questions\": [\"What is the retry limit?\", \"Who chose it?\"]}\n```"
        });
    }
    if system.contains("You write down what sources say") {
        if user.contains("Question: Who") {
            return say("{\"claims\": []}");
        }
        let (code, docs) = (id_of(&user, "src/retry.rs"), id_of(&user, "docs/retry.md"));
        let mut claims = vec![
            json!({"claim": "The code retries five times [7].", "quotes": [{"source": code, "quote": "MAX_RETRIES: u32   = 5;"}]}),
            json!({"claim": "The docs say three retries.", "quotes": [{"source": docs, "quote": "HAL retries three times"}]}),
            json!({"claim": "Retries can be turned off.", "quotes": [{"source": code, "quote": "retries can be disabled with NO_RETRY"}]}),
            json!({"claim": "Retries back off exponentially.", "quotes": [{"source": code, "quote": "/// Tries before giving up."}]}),
            json!({"claim": "There is a limit on tries.", "quotes": [{"source": code, "quote": "/// Tries before giving up."}]}),
            json!({"claim": "Right text, wrong source.", "quotes": [{"source": docs, "quote": "/// Tries before giving up."}]}),
            json!({"claim": "Five is probably enough.", "quotes": []}),
            json!({"claim": "The file is written in Rust.", "quotes": [{"source": code, "quote": "MAX_RETRIES: u32 = 5;"}]}),
            json!({"claim": "Retries never stop.", "quotes": [{"source": code, "quote": "/// Tries before giving up."}]}),
            json!({"claim": "Is it five?", "quotes": [{"source": code, "quote": "MAX_RETRIES: u32 = 5;"}]}),
        ];
        if user.contains("mcp__docs__echo") {
            let id = id_of(&user, "mcp__docs__echo");
            claims.push(json!({"claim": "The limit is nine.", "quotes": [{"source": id, "quote": "the limit is nine retries"}]}));
        }
        return say(&json!({ "claims": claims }).to_string());
    }
    if system.contains("Would this statement be part of a good answer") {
        assert!(user.contains("Question: ") && !user.contains("[["));
        return say(if user.contains("written in Rust") {
            r#"{"asked": "retries", "says": "the language", "helps": false}"#
        } else {
            r#"{"asked": "retries", "says": "retries", "helps": true}"#
        });
    }
    if system.contains("A claim says more than its passage") {
        assert!(user.contains("Question: What is the retry limit?") && user.contains("[["));
        return say(if user.contains("never stop") {
            r#"{"sentence": "It tries before giving up."}"#
        } else {
            r#"{"sentence": ""}"#
        });
    }
    if system.contains("You check a claim") {
        seen.checks.push(user.clone());
        assert!(user.contains("[[") && !user.contains("src/") && !user.contains("Question"));
        return say(if user.contains("never stop") {
            r#"{"verdict": "contradicted", "difference": "it gives up"}"#
        } else if user.contains("back off") {
            r#"{"verdict": "not supported", "difference": "nothing about backing off"}"#
        } else {
            r#"{"verdict": "supported", "difference": "none"}"#
        });
    }
    if system.contains("can't both be true") {
        assert!(!user.contains("NO_RETRY") && !user.contains("back off"));
        return say(
            r#"{"conflicts": [{"a": 1, "b": 2, "about": "how many retries"}, {"a": 1, "b": 3, "about": "not a conflict"}, {"a": 1, "b": 9}]}"#,
        );
    }
    if system.contains("Somebody follows both") {
        return say(if user.contains("limit on tries") {
            r#"{"thing": "", "clash": false}"#
        } else {
            r#"{"thing": "tries", "clash": true}"#
        });
    }
    if system.contains("got one statement as the reply") {
        assert!(user.contains("Statement: The code allows five") && !user.contains("[["));
        return say(if user.contains("Question: Who") {
            r#"{"asked": "a person", "gives": "a number", "kind": "other thing"}"#
        } else {
            r#"{"asked": "a number", "gives": "a number", "kind": "answer"}"#
        });
    }
    assert!(system.contains("You answer a question"), "{system}");
    assert!(user.contains("Claims 1 and 2 disagree"));
    say(
        r#"{"answer": [{"text": "The code allows five retries, the docs say three.", "claims": [1, 2]},
        {"text": "This is well known.", "claims": []}, {"text": "Everybody agrees.", "claims": [12]}]}"#,
    )
}

struct World {
    home: tempfile::TempDir,
    url: String,
    seen: Arc<Mutex<Seen>>,
}

impl World {
    async fn new() -> Self {
        let seen: Arc<Mutex<Seen>> = Default::default();
        let s2 = seen.clone();
        let app = Router::new()
            .route(
                "/v1/chat/completions",
                routing::post(move |body: String| {
                    let seen = s2.clone();
                    async move {
                        let req: Value = serde_json::from_str(&body).unwrap();
                        if body.contains("can't both be true") && seen.lock().unwrap().hang {
                            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                        }
                        (
                            [(header::CONTENT_TYPE, "text/event-stream")],
                            answer(&req, &seen),
                        )
                    }
                }),
            )
            .route(
                "/v1/models",
                routing::get(|| async {
                    json!({"data": [{"id": "fake"}, {"id": "judge"}]}).to_string()
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let ws = home.path().join("ws");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::create_dir_all(ws.join("docs")).unwrap();
        std::fs::write(
            ws.join("src/retry.rs"),
            "/// Tries before giving up.\npub const MAX_RETRIES: u32 = 5;\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("docs/retry.md"),
            "# Retries\n\nHAL retries three times.\n",
        )
        .unwrap();
        Self { home, url, seen }
    }

    fn ws(&self) -> PathBuf {
        self.home.path().join("ws")
    }

    fn hal(&self, args: &[&str]) -> (bool, String) {
        let o = self.command(args).output().unwrap();
        let (out, err) = (
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr),
        );
        eprintln!("{err}");
        let ok = o.status.success();
        (ok, if ok { out } else { err }.into())
    }

    fn command(&self, args: &[&str]) -> Command {
        let h: &Path = self.home.path();
        let mut c = Command::new(env!("CARGO_BIN_EXE_hal"));
        c.args(args)
            .args(["--backend", "local", "-m", "fake", "--base-url", &self.url])
            .current_dir(self.ws())
            .env("XDG_CONFIG_HOME", h.join("c"))
            .env("XDG_DATA_HOME", h.join("d"))
            .env("XDG_STATE_HOME", h.join("s"))
            .env("XDG_CACHE_HOME", h.join("k"))
            .env("HAL_ECO_DIR", h.join("eco"))
            .env("HAL_FINDINGS_DB", h.join("f.db"))
            .env_remove("HAL_TOKEN")
            .env_remove("ANTHROPIC_API_KEY");
        c
    }
}

/// The lines under a heading.
fn under<'a>(out: &'a str, head: &str) -> &'a str {
    let i = out
        .find(&format!("\n{head}"))
        .unwrap_or_else(|| panic!("no '{head}' in {out}"));
    out[i + 1..].split("\n\n").next().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_checked_quotes_become_sources() {
    if !hal_sandbox::available() {
        return;
    }
    let w = World::new().await;
    let (ok, out) = w.hal(&["study", "How often does it retry, and who chose that?"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("The code allows five retries, the docs say three. [1][2]"),
        "{out}"
    );
    assert!(!out.contains("well known") && !out.contains("Everybody"));
    assert!(out.contains("\nNot answered: Who chose it?\n"), "{out}");
    let claims = under(&out, "Claims, each with");
    assert!(
        claims.contains("- The code retries five times. [1]"),
        "{out}"
    );
    assert!(claims.contains("three retries") && !claims.contains("back off"));
    // The model named docs/retry.md; the quote is in the code, and that is cited.
    assert!(claims.contains("- Right text, wrong source. [3]"), "{out}");
    // Refused, cut down to its quote, checked again.
    assert!(claims.contains("- It tries before giving up. [3]"), "{out}");
    assert!(!out.contains("never stop"), "{out}");
    assert!(!claims.contains("written in Rust"), "{out}");
    assert!(under(&out, "Left out: beside").contains("written in Rust"));
    assert!(out.contains("Rests on: 2 files."), "{out}");
    assert!(under(&out, "Sources\n").contains("[3] src/retry.rs:1"));
    let no = under(&out, "Not supported by");
    assert!(no.contains("back off") && no.contains("nothing about backing off"));
    let reasoned = under(&out, "Not backed by a source");
    for want in [
        "turned off. (the quote isn't in the source)",
        "enough. (no quote",
    ] {
        assert!(reasoned.contains(want), "{want}: {out}");
    }
    assert!(under(&out, "Sources disagree").contains("how many retries"));
    assert!(out.contains("Not every source agrees") && !out.contains("not a conflict"));
    let sources = under(&out, "Sources\n");
    assert!(sources.contains("[1] src/retry.rs:2") && sources.contains("[2] docs/retry.md:3"));
    assert!(under(&out, "Still open").contains("Who chose it?"));
    {
        let s = w.seen.lock().unwrap();
        assert!(
            s.nudged && out.contains("2 sources read"),
            "an empty search is no source"
        );
        assert!(!out.contains("Is it five?"));
        assert_eq!(s.split, 2, "broken JSON gets one more try");
        for t in [
            "write_file",
            "edit_file",
            "commons_save",
            "delegate",
            "web_read",
            "rule_add",
        ] {
            assert!(!s.tools.iter().any(|x| x == t), "{t} in {:?}", s.tools);
        }
        // The made-up quote never got as far as the checker.
        assert!(!s.checks.iter().any(|c| c.contains("turned off")));
    }
    assert!(!w.ws().join("made-up.txt").exists());

    // Saved as a finding nobody has verified, found again by the question.
    let (_, list) = w.hal(&["findings", "list", "--json"]);
    let v: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(
        (&v[0]["trust"], &v[0]["status"]),
        (&json!(0), &json!("active"))
    );
    let (_, show) = w.hal(&["findings", "show", v[0]["id"].as_str().unwrap()]);
    let f: Value = serde_json::from_str(&show).unwrap();
    assert_eq!(f["sources"][0]["kind"], "git_blob", "{show}");
    assert!(f["sources"][0]["pinned"].as_str().unwrap().len() >= 40);
    let (_, again) = w.hal(&["study"]);
    let id = again.split_whitespace().next().unwrap();
    assert!(
        w.hal(&["study", "--show", id])
            .1
            .contains("[1] src/retry.rs:2")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_tools_only_when_named_and_their_echo_is_no_source() {
    let python = Command::new("python3").arg("--version").output().is_ok();
    if !hal_sandbox::available() || !python {
        return;
    }
    let w = World::new().await;
    let cfg = w.home.path().join("c/hal");
    std::fs::create_dir_all(&cfg).unwrap();
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hal-tools/tests/fixtures/fake_mcp.py"
    );
    std::fs::write(
        cfg.join("config.toml"),
        format!("[mcp.servers.docs]\ncommand = \"python3\"\nargs = [\"{fixture}\"]\n"),
    )
    .unwrap();
    // Not trusted yet, so not there; and never anything but connections.
    let with = [
        "study",
        "--allow-tool",
        "mcp__docs__echo",
        "What is the limit?",
    ];
    let (ok, out) = w.hal(&with);
    assert!(!ok && out.contains("no tool 'mcp__docs__echo'"), "{out}");
    let (ok, out) = w.hal(&["study", "--allow-tool", "write_file", "What?"]);
    assert!(!ok && out.contains("connection tools"), "{out}");

    assert!(w.hal(&["mcp", "trust", "docs"]).0);
    let (ok, _) = w.hal(&["study", "What is the limit?"]);
    assert!(ok);
    assert!(
        !w.seen
            .lock()
            .unwrap()
            .tools
            .iter()
            .any(|t| t.starts_with("mcp__"))
    );
    let (ok, out) = w.hal(&with);
    assert!(ok, "{out}");
    assert!(
        w.seen
            .lock()
            .unwrap()
            .tools
            .iter()
            .any(|t| t == "mcp__docs__echo")
    );
    assert!(
        under(&out, "Not backed")
            .contains("The limit is nine. (the quote only repeats what HAL asked)"),
        "{out}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_reads_files_again_and_another_model_checks() {
    if !hal_sandbox::available() {
        return;
    }
    let w = World::new().await;
    let more = ["study", "--follow", "last", "And how often by the docs?"];
    let (ok, out) = w.hal(&more);
    assert!(!ok && out.contains("no finished study"), "{out}");
    assert!(w.hal(&["study"]).1.contains("no studies yet"));
    let (ok, out) = w.hal(&["study", "How often does it retry?"]);
    assert!(ok && !out.contains("Claims are checked by"), "{out}");
    let docs = w.ws().join("docs/retry.md");
    std::fs::write(&docs, "Changed.\n\nHAL retries three times.\n").unwrap();
    {
        let mut s = w.seen.lock().unwrap();
        assert!(s.judges.iter().all(|m| m == "fake") && !s.judges.is_empty());
        (s.judges, s.writers) = (vec![], vec![]);
    }
    let o = w
        .command(&more)
        .args(["--check-model", "judge"])
        .output()
        .unwrap();
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout).to_string(),
        String::from_utf8_lossy(&o.stderr).to_string(),
    );
    assert!(o.status.success(), "{err}");
    assert!(err.contains("HAL opens docs/retry.md again"), "{err}");
    // An address only the model wrote is not opened.
    assert!(!err.contains("reading https://evil.test"), "{err}");
    assert!(out.starts_with("And how often by the docs?") && out.contains("Read as: How often"));
    assert!(out.contains("Claims are checked by judge."), "{out}");
    let s = w.seen.lock().unwrap();
    assert!(s.judges.iter().all(|m| m == "judge") && !s.judges.is_empty());
    assert!(s.writers.iter().all(|m| m == "fake"));
    // What the files say now, not what they said then.
    let id = out
        .split("finding ")
        .nth(1)
        .unwrap()
        .split(',')
        .next()
        .unwrap();
    drop(s);
    assert!(w.hal(&["findings", "show", id]).0);
    let dir = std::fs::read_dir(w.home.path().join("d/hal/study"))
        .unwrap()
        .map(|e| e.unwrap().path())
        // By time: two studies of one second have ids in any order.
        .max_by_key(|d| {
            std::fs::metadata(d.join("study.json"))
                .unwrap()
                .modified()
                .unwrap()
        })
        .unwrap();
    let kept = std::fs::read_to_string(dir.join("sources.jsonl")).unwrap();
    assert!(
        kept.contains("Changed.") && !kept.contains("# Retries"),
        "{kept}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_study_that_runs_out_keeps_and_labels_what_it_has() {
    if !hal_sandbox::available() {
        return;
    }
    let w = World::new().await;
    let (ok, out) = w.hal(&["study", "--steps", "11", "How often does it retry?"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("stopped early: all 11 steps are used"),
        "{out}"
    );
    assert!(out.contains("hal study --resume "), "{out}");
    // It goes on with fresh limits, and then there is nothing to go on with.
    let (ok, out) = w.hal(&["study", "--resume", "last"]);
    assert!(
        ok && under(&out, "Claims, each with").contains("[1]"),
        "{out}"
    );
    let (ok, out) = w.hal(&["study", "--show", "last", "--source", "1"]);
    assert!(
        ok && out.contains("Quoted for: ") && out.contains("[["),
        "{out}"
    );
    let (ok, out) = w.hal(&["study", "--compare", "last", "last"]);
    assert!(ok && !out.contains("Only now"), "{out}");

    // ctrl+c late in the work: the checked claims are still shown and saved.
    w.seen.lock().unwrap().hang = true;
    let child = w
        .command(&[
            "study",
            "Does https://localhost/x say how often it retries?",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_secs(4));
    let pid = child.id().to_string();
    let sent = Command::new("kill").args(["-INT", &pid]).status().unwrap();
    assert!(sent.success());
    let o = child.wait_with_output().unwrap();
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(o.status.success(), "{out}{err}");
    assert!(err.contains("PRIVATE_ADDRESS"), "{err}");
    assert!(under(&out, "Claims, each with").contains("[1]"), "{out}");
    assert!(out.contains("stopped early: you stopped it"), "{out}");
    assert!(out.contains("Saved as finding"), "{out}");
}
