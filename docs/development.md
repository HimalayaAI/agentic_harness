# Working on HAL

## Layout

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/architecture-dark.svg">
  <img alt="How HAL fits together. On your machine: you, the agent loop, a local model, the policy that allows, asks or refuses, findings, the sandbox and the tools. Outside it, only when used: Claude, a team server, and sites you allow." src="images/architecture-light.svg" width="960">
</picture>

The diagrams are drawn by `python3 docs/images/draw.py`.

```
crates/
  hal-proto      message/event types; unknown blocks are kept verbatim
  hal-providers  Anthropic SSE client, OpenAI-compatible client, retry, pricing, mock
  hal-tools      tool registry and built-in tools, truncation, validation
  hal-sandbox    bubblewrap wrapper
  hal-policy     allow/ask/deny decisions, hard denies, grants, modes
  hal-core       agent loop, session log, prompts, events
  hal-tui        terminal UI
  hal-findings   what a finding is: identity hashes, reuse rules, secret/injection scan
  hal-cli        `hal` binary: CLI, headless, eval runner, config, login/admin, local findings store
  hald           control plane: tokens, budgets, ledger, gateway (axum + sqlx/Postgres)
deploy/          docker compose for hald (postgres, caddy)
evals/tasks/     eval tasks (task.toml + repo/ + hidden checks)
findings/        research and the execution playbook
```

## Tests

```bash
cargo test --workspace        # ~380 tests: SSE, replay, policy, sandbox + egress, tools, skills, findings, agent loop, TUI, gateway, roles
# Gateway tests need Postgres (they skip when HALD_TEST_DATABASE_URL is unset, and fail if it's set but down):
docker run -d --name hald-dev-pg -e POSTGRES_USER=hald -e POSTGRES_PASSWORD=hald -p 127.0.0.1:55432:5432 pgvector/pgvector:pg16
HALD_TEST_DATABASE_URL=postgres://hald:hald@127.0.0.1:55432/hald cargo test -p hald
cargo clippy --workspace --all-targets
```

The agent loop is tested against a scripted provider (`hal_providers::mock`). The real HTTP path was exercised end to end against a mock Messages API server: cache layout, thinking replay, append-only transcript, and 529 retry.

## Status: the MVP slice of every week in the build plan (findings/00 §12) is built

The table lists what exists; what each part deferred is in the playbook's status sections (§15–§25). Running it on-prem for an organization: [`docs/operations.md`](operations.md).

| Area | State |
|---|---|
| Agent loop | Streaming. Parallel read-only tools, serial writes. Approvals, doom-loop detection, todo re-injection, budget stop, refusal handling, escalation hint for local models |
| Claude client | Raw HTTP + SSE (there is no official Rust SDK), API `2026-10-21`. Adaptive thinking, explicit effort, 1h system cache + automatic transcript cache, eager tool streaming, server-side compaction, retries with jitter. Thinking and compaction blocks are replayed verbatim |
| Local client | **Ollama is auto-tuned**: HAL reads the model architecture and GPU memory, picks the largest context that stays fully on the GPU, sets it on each request, checks the real load (`/api/ps`), shrinks the context on CPU spill or out-of-memory, and remembers per model and GPU. Other OpenAI-compatible servers (llama.cpp, vLLM) report their context window, and HAL fits each request into it. Chat-only fallback for models without tool support |
| Tools | `bash` (sandboxed), `read_file`, `write_file`, `edit_file` (read-before-edit and staleness checks), `todo_write`, `delegate` (helper agents). Searching goes through bash (`rg`, `find`, `git`); `grep` and `glob` tools take over when bash is off or unsandboxed. Results are capped, and overflow goes to `.hal/out/` |
| Sandbox | bubblewrap: read-only root, writable workspace, private `/tmp`, secrets masked, no network. **Egress proxy:** allowlisted domains (`network.allow` in your user config or `--allow-domain`) reachable through HAL's proxy; private and metadata IPs refused after DNS; a repo's own config can't grant network access |
| Local-model reliability | Per-model recipes (Qwen3: thinking off, vendor sampling, thinking on while a check fails), tool-argument repair, verify-before-done, harness-run `test_cmd` gate, unattended mode with `NeedsInput`, run facts (what actually changed and ran) beside the model's claims. See playbook §16 |
| Gateway (`hald`) | Virtual tokens, users/teams, monthly budgets with reserve/settle, micro-dollar ledger, Anthropic passthrough that injects the org key, invite-code login and **device login** (`hal login <url>` shows a code; approve it at `/console/device`), `hal admin`, a web console (askama + vendored htmx; CSRF on every change), **Cedar** policy decisions (`policies/hal.cedar`, override with `HALD_POLICY`), **session sync** (each session's log, line-keyed and idempotent, team-scoped, 30-day retention; `[sync] sessions = false` opts out), and **OTel** spans per request when `OTEL_EXPORTER_OTLP_ENDPOINT` is set (metadata only). Not yet: passkeys/Rauthy, WIF |
| Policy | ask / accept-edits / plan / auto. Auto skips questions inside the boundary (workspace edits, sandboxed commands) but still asks before crossing it (writes outside the workspace, unsandboxed or destructive commands). Hard denies (`rm -rf /`, `curl \| sh`, force push…), secret paths, session grants. Secrets files in the workspace (`.env`, `*.key`, `*.pem`…) always need a human. Headless runs turn every "ask" into a deny |
| Hybrid routing | A local session with Claude credentials gets a Claude lane. Requests are classed trivial / routine / hard / bulk by fixed rules. Hard tasks, 2 malformed tool calls, the same check failing twice, a loop, context beyond the local window, or `/claude` bring up "route up to Claude?": the reason, both lanes with cost, what leaves the machine, and once / this session / keep local / never for this repo. Claude starts from a compact brief, not the local transcript, and the task stays on Claude until it ends. Every decision is logged. See playbook §19 |
| Context fitting | For fixed-window backends, each request is trimmed to fit: old tool outputs are masked first, then old exchanges dropped, and the stored transcript is never changed |
| Sessions | Append-only JSONL per session. `--resume` rebuilds the transcript and answers dangling tool calls |
| TUI | Matches the design in `UI/hal-cli-ui` character for character: `hal-ui` ports the reference renderer (character grid, widgets, the yeti's 19 poses, the 3D logo boot) and all 38 screens, each tested cell by cell against grids exported from the reference code. The live app maps the agent loop's events onto a typed UI event bus: transcript blocks, a stage panel with the pose for the current tool, the permission card, the end-of-task card. Reflows below 112 columns, truecolor → 256 colours → `NO_COLOR`, `/yeti off`, `HAL_REDUCE_MOTION=1` |
| Evals | `hal eval` runs a fresh workspace per trial, deterministic checks, pass@1 and pass^k, run facts per trial, JSON results. 10 tasks, each validated to fail untouched and pass a reference fix |
| Guests | `hal admin user add x@uni.edu --role guest --days 14`, then `hal admin invite`. Guest accounts always end, logins last 8 hours with no refresh, and the org's Claude is off unless `hal admin user claude <email> on`. On the guest's machine: always sandboxed, no network, local models by default, their own Anthropic key goes straight to Anthropic (never the org), and 3 denials in a row or 20 in total end the session. See playbook §20 |
| Commons | Team findings in Postgres + pgvector (`hald`), used by the agent's `commons_search` / `commons_get` / `commons_save` tools when logged in. Every finding has a UUIDv7 id, a byte-exact body with its sha256 (saving the same body again returns the same id), a documented `context_hash`, pinned sources, and embeddings stored per (finding, field, model). Retrieval: exact context tier, then English + Nepali full text, trigram and vectors fused with RRF; each hit is REUSE, VERIFY or MISS by the nine rules of findings/06 §5.4. Forced row-level security, guests see only the org-wide shelf, secrets refused, injection quarantined, hash-chained audit log. See playbook §22 |
| Jobs | `hal jobs add nightly-eval --prompt … --repo <git url> --cron "0 2 * * *" --budget 2`, `hal jobs run|list|disable|inbox`, `hal attach <run>`. Runner machines (`hal runner`, a `runner`-role token) claim runs from a `SKIP LOCKED` queue, clone the repo and run HAL headless and sandboxed with nobody to ask; each run spends through a short-lived token minted for the job's owner, so budgets apply; results go to the owner's inbox. See playbook §23 |
| MCP | Local servers (a command) and remote ones (a URL, with an API key or browser sign-in), from `hal mcp add`, `/mcp` or `[mcp.servers.<name>]` in your user config (a repo can't add servers). `hal mcp trust <name>` pins each tool's name, description and schema; a tool whose definition later changes is blocked. Calls ask, and results are fenced as data |
| Claude Code bridge | `hal --engine claude-code` runs turns on the `claude` CLI: `--bare`, an empty strict MCP config, a per-session config dir, routed through the gateway (key from `apiKeyHelper` = `hal token`), with HAL's policy answering Claude Code's permission requests and the stream mirrored into HAL's UI and log. See playbook §24 |
| Self-improving loop | Sessions record structured outcomes; each team's nightly dream proposes playbook lines (checks that confirmed work in 3+ sessions), routing changes (routine tasks local at ≥80% over ≥30 tasks, automatic rollback under 70%) and Commons re-verifications. Admins accept them on the console's Review page; accepted lines go into the team's next sessions' cached system prompt |
| Releases | CI on every push (fmt, clippy as errors, the full suite on Postgres + bubblewrap); nightly capability evals when an API key secret is set; tagged releases build and minisign-sign `hal`/`hald` with a `latest.json` you can mirror; `install.sh` builds from source in a checkout, otherwise it and `hal update` install only from the manifest URL you configure (there is no built-in release server), and only binaries whose sha256 and signature match the key pinned in your config |
