# HAL — Himalaya AI Labs agentic harness

A terminal agent harness in Rust. HAL owns a small agent loop on the Claude Messages API, and the same loop drives local models (Ollama, llama-swap, vLLM) through an OpenAI-compatible adapter. The design and the research behind every decision are in [`findings/`](findings/README.md); start with [`findings/00-execution-playbook.md`](findings/00-execution-playbook.md).

## Status: week 1–2 slice of the 8-week plan

| Area | State |
|---|---|
| Agent loop | Streaming. Parallel read-only tools, serial writes. Approvals, doom-loop detection, todo re-injection, budget stop, refusal handling, escalation hint for local models |
| Claude client | Raw HTTP + SSE (there is no official Rust SDK), API `2026-10-21`. Adaptive thinking, explicit effort, 1h system cache + automatic transcript cache, eager tool streaming, server-side compaction, retries with jitter. Thinking and compaction blocks are replayed verbatim |
| Local client | **Ollama is auto-tuned**: HAL reads the model architecture and GPU memory, picks the largest context that stays fully on the GPU, sets it on each request, checks the real load (`/api/ps`), shrinks the context on CPU spill or out-of-memory, and remembers per model and GPU. Other OpenAI-compatible servers (llama.cpp, vLLM) report their context window, and HAL fits each request into it. Chat-only fallback for models without tool support |
| Tools | `bash` (sandboxed), `read_file`, `write_file`, `edit_file` (read-before-edit and staleness checks), `grep`, `glob`, `todo_write`. Results are capped, and overflow goes to `.hal/out/` |
| Sandbox | bubblewrap: read-only root, writable workspace, private `/tmp`, secrets masked, no network by default |
| Policy | ask / accept-edits / plan / auto. Hard denies (`rm -rf /`, `curl \| sh`, force push…), secret paths, session grants. Secrets files in the workspace (`.env`, `*.key`, `*.pem`…) always need a human. Headless runs turn every "ask" into a deny |
| Context fitting | For fixed-window backends, each request is trimmed to fit: old tool outputs are masked first, then old exchanges dropped, and the stored transcript is never changed |
| Sessions | Append-only JSONL per session. `--resume` rebuilds the transcript and answers dangling tool calls |
| TUI | ratatui. Streaming transcript, approval dialog (letters can never approve), mode cycling, queueing, right rail at ≥112 columns |
| Evals | `hal eval` runs a fresh workspace per trial, deterministic checks, pass@1 and pass^k, JSON results. 6 seed tasks |
| Not yet | `hald` server (auth, gateway, Commons, jobs), MCP, Claude Code bridge, egress proxy, web console. See the playbook §12 |

## Build and run

```bash
cargo build --release                # target/release/hal
hal doctor                           # backends, sandbox, paths

# Claude (direct key, or HAL gateway token once hald exists)
export ANTHROPIC_API_KEY=...         # or HAL_TOKEN=... with --base-url <gateway>
hal                                  # TUI
hal -p "fix the failing test"        # headless; answer on stdout, progress on stderr
hal -p "..." --json                  # one JSON event per line

# Local models
hal --backend local --model qwen3:8b   # default URL http://localhost:11434/v1

hal --resume                          # continue the latest session here
hal eval --backend anthropic          # run evals/tasks, results in evals/results/
```

Useful flags: `--mode ask|accept-edits|plan|auto`, `--effort low..max`, `--budget 2.00`, `--no-sandbox`, `--allow-network`, `-C <dir>`, `--yes` (headless: approve prompts once each; hard denies still apply).

Config files are layered, with later ones winning: `~/.config/hal/config.toml`, then `<workspace>/.hal/config.toml`.

```toml
backend = "anthropic"          # or "local"
mode = "accept-edits"
budget_usd = 5.0
[anthropic]
model = "claude-opus-5-5"
effort = "medium"
[local]
base_url = "http://gpu-01.lab:8080/v1"
model = "qwen3-coder"
# Optional; the context is auto-tuned to the GPU by default.
# num_ctx = 16384           # fix the context window
# max_ctx = 32768           # cap for auto-tuning (prefill time grows with context)
# kv_cache_type = "q8_0"    # match the server (OLLAMA_KV_CACHE_TYPE); ~2x the context of f16
# think = false             # turn off thinking for speed
```

`hal doctor` prints the local plan, e.g. `ctx 18432 (on GPU, f16 KV) · fits RTX 4070 Laptop 7 GiB, limited by memory`. What HAL learns about each model and GPU is stored in `~/.cache/hal/local-calibration.json`.

Project instructions: put `HAL.md` (or `AGENTS.md` / `CLAUDE.md`) at the repo root. It goes into the cached system prompt.

## TUI keys

`enter` sends; while working, `enter` queues the message. `\`+`enter`, `alt+enter` or `ctrl+j` inserts a newline. `esc` interrupts. `shift+tab` cycles the mode. `ctrl+o` expands tool output and thinking. `pgup`/`pgdn` scroll. `ctrl+c` twice, or `ctrl+d`, exits.

Approvals: `1` (or `enter`) allows once. `2` allows for this session, and the dialog shows the exact pattern being granted. `3` or `esc` declines; type first to tell HAL what to do instead.

## Layout

```
crates/
  hal-proto      message/event types; unknown blocks are kept verbatim
  hal-providers  Anthropic SSE client, OpenAI-compatible client, retry, pricing, mock
  hal-tools      tool registry and built-in tools, truncation, validation
  hal-sandbox    bubblewrap wrapper
  hal-policy     allow/ask/deny decisions, hard denies, grants, modes
  hal-core       agent loop, session log, prompts, events
  hal-tui        terminal UI
  hal-cli        `hal` binary: CLI, headless, eval runner, config
evals/tasks/     eval tasks (task.toml + repo/)
findings/        research and the execution playbook
```

## Tests

```bash
cargo test --workspace        # 69 tests: SSE parsing, replay fidelity, policy, sandbox, tools, agent loop, TUI rendering
cargo clippy --workspace --all-targets
```

The agent loop is tested against a scripted provider (`hal_providers::mock`). The real HTTP path was exercised end to end against a mock Messages API server: cache layout, thinking replay, append-only transcript, and 529 retry.
