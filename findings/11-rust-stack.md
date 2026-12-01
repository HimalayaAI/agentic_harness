# 11: Rust stack for HAL (pinned crates, with evidence)

Research date: **2026-12-01**. Scope: the Rust equivalents of the TypeScript picks in 04 §4/§6.7 and 08 "Recommended stack", now that the CLI/TUI **and** the control plane are in Rust.

Method:
- Versions, release dates, licenses and download counts come from the crates.io API (`/api/v1/crates/<name>`), fetched 2026-12-01.
- Stars, last push and license come from the GitHub API (`gh api repos/...`), also fetched 2026-12-01.
- Docs claims come from pages fetched today, cited inline.
- Anything not confirmed from a fetched page is marked **(unverified)**.
- "Last push" means the last commit to the default branch.

---

## 0. TL;DR picks

| # | Concern | Pick | Runner-up / note |
|---|---|---|---|
| 1 | Anthropic client | **Hand-roll** `hal-providers::anthropic` on `reqwest 0.12/0.13` + `eventsource-stream 0.2.3` | No official Rust SDK. Community crates lag the API (for example, the `2026-10-21` API version). |
| 2 | OpenAI-compatible / local | One `Provider` trait with two wire impls: Anthropic Messages (also serves llama.cpp, vLLM and llama-swap `/v1/messages`) and Chat Completions (hand-rolled, or `async-openai 0.43` with `byot`) | `genai 0.7.6` / `rig-core 0.47` only for throwaway tools |
| 3 | MCP | **`rmcp 3.12.0`** (official). Supports spec `2026-07-28` and `2025-11-25`, client and server, stdio and streamable HTTP, OAuth 2.1 | Pin an exact version; minors move fast. |
| 4 | TUI | **`ratatui 0.30.2`** + **`crossterm 0.29`**, `pulldown-cmark` (own markdown renderer), `syntect 5.3` + `two-face`, `similar 3.2` / `diffy`, `ratatui-textarea 0.9.5`, `ratatui-image 11.1` | Mirror codex-rs/tui (inline viewport + scrollback insertion) |
| 5 | Codex reuse | **Study, vendor selectively** (Apache-2.0). Nothing is on crates.io, and the crates are tightly coupled to `codex-core`/`codex-protocol`. | The linux-sandbox binary is the most reusable piece. |
| 6 | Sandbox | Local: **bubblewrap + `seccompiler 0.5` (+ `landlock 0.4.8` as defence in depth)**, the Codex/srt design. Runner: **Docker + gVisor `runsc`**. | `srt` (Anthropic sandbox-runtime) via subprocess is a fallback. It needs Node or Bun. |
| 7 | Server | **axum 0.8.9 / tower 0.5.3 / tower-http 0.7.1**, **sqlx 0.9.1 + pgvector 0.4.2**, a custom `SKIP LOCKED` job table + **croner 5**, `tracing` + `opentelemetry 0.33` | Job queue fallback: `graphile_worker 0.15` (sqlx 0.9, cron) or `apalis 1.3` |
| 8 | Auth (no IdP) | **Rauthy (Rust, Apache-2.0) as the human IdP sidecar on Postgres.** Passkeys, RFC 8628 device grant, upstream "login with". `hald` is an OIDC RP and resource server. **`hald-gateway` runs its own tiny ES256 issuer** for Anthropic WIF (inline JWKS). | Fallback: embed `webauthn-rs 0.6` + magic links (`lettre`) + a custom RFC 8628 implementation in `hald` |
| 9 | Secrets | `aws-lc-rs 1.19` AES-256-GCM envelope encryption in Postgres. `age 0.12` for files and backups. `keyring 4.2`/`keyring-core 1.1` in the CLI with a 0600 file fallback. | |
| 10 | Distribution | **`dist` (cargo-dist) 0.34.0** with `simple-download-url` pointing at `hald`, Homebrew tap and shell installer. **`self_update 1.3.4`** (manifest/S3 backend) | `axoupdater` supports only GitHub/Axo hosting |
| 11 | Embeddings and rerank | **TEI v1.10.0** containers: bge-m3 (`/embed`) + bge-reranker-v2-m3 (`/rerank`), called over HTTP | `fastembed 7.8` for CPU-only or offline |
| 12 | Token counting | Anthropic `count_tokens` (free, separate RPM) plus `usage` from responses. Local estimate for UI. `tokenizers 0.23` / `tiktoken-rs 0.12` for local models. | |
| 13 | Claude Code bridge | `tokio::process` driver around `claude -p --input-format stream-json --output-format stream-json …`, a HAL-hosted rmcp HTTP server for `--permission-prompt-tool`, and HTTP hooks into HAL | Unofficial Rust "agent SDK" crates: don't use |

---

## 1. Anthropic API client

**No official Rust SDK exists.** platform.claude.com lists seven official client SDKs: Python 2.15.0, TypeScript 1.15.0, C# 13.15.0, Go 2.16.0, Java 3.15.0, PHP 1.15.0 and Ruby 2.15.0, plus the `ant` CLI 2.14.1. Rust is not among them. https://platform.claude.com/docs/en/cli-sdks-libraries/overview (fetched 2026-12-01)

**An API change affects any client.** The current API version is **`2026-10-21`**. Compared with `2023-06-01`:
- `temperature`, `top_p` and `top_k` return 400.
- `document` blocks in assistant messages return 400.
- `citations` on user text blocks return 400.
- `MessageParam` becomes a union that includes a **`system` role** message, whose beta content adds `tool_addition` and `tool_removal` blocks.
- Client-side compaction is removed in favour of server-side compaction (`compact-2026-01-12` beta).

A hand-rolled client sets `anthropic-version: 2026-10-21` itself. https://platform.claude.com/docs/en/api/migration-2026-10-21

| Crate | Latest (date) | Activity | License | Notes |
|---|---|---|---|---|
| `async-anthropic` (bosun-ai) | 0.7.0 (2026-11-30) | 12★. Revived 2026-11-30 after a gap from 2025-05. | MIT | Builder API, streaming, tools, backoff. README says "Non-text messages" are unchecked. Thin. |
| `anthropic-ai-sdk` (katsuhirohonda) | 0.2.27 (2026-01-11) | 18★, last push 2026-01 | MIT | Unofficial. Predates 2026-10-21. |
| `anthropic_rust` | 0.1.3 (2025-09-04) | crates.io `repository` points at `github.com/anthropics/anthropic-sdk-rust`, which **returns 404**. Misleading metadata. | MIT | Avoid. |
| `misanthropy`, `clust`, `anthropic-sdk`, `anthropic` | 2024 to mid-2025 | stale | MIT | Avoid. |
| `rig-core` | 0.47.1 (2026-11-25) | 9.3k★, very active | MIT | Multi-provider agent framework. Heavy abstraction, 0.x churn. Depth of beta/cache/server-tool coverage is unverified. |
| `genai` | 0.7.6 (2026-11-28) | 957★ | MIT/Apache | Multi-provider chat. Same concern. |

**Pick: hand-roll** about 1.5–2.5k LOC in `hal-providers::anthropic`:
- **Transport.** `reqwest` (0.12.x like Codex, or 0.13.5 from 2026-09-08) with `stream` + `rustls` plus `eventsource-stream 0.2.3`. That crate is old (2022) but small, stable, and what Codex uses. `sse-stream 0.3.0`, the parser rmcp uses, is an alternative.
- **Avoid `reqwest-eventsource 0.6.0`.** Its last release was 2024-03, and it ties you to its own retry semantics.
- **Types.** Serde types for the Messages request/response, all content blocks (text, image, document, tool_use/tool_result, thinking/redacted_thinking, server tool blocks, search_result) and SSE events (`message_start`, `content_block_start/delta/stop` with `text_delta`/`input_json_delta`/`thinking_delta`/`signature_delta`, `message_delta`, `message_stop`, `ping`, `error`).
- **Forward compatibility.** Every enum gets an `Unknown(serde_json::Value)` catch-all. Pass `anthropic-beta` through as an open `Vec<String>`. Allow `extra: serde_json::Map` on requests so new body fields need no release.
- **Prompt caching.** Support top-level automatic `cache_control` and block-level breakpoints with `ttl` `5m`/`1h`. https://platform.claude.com/docs/en/build-with-claude/prompt-caching
- **Retries.** 429/529/5xx with `retry-after`. Read the rate-limit headers.
- **Auth.** x-api-key, or `Authorization: Bearer` with a WIF-minted token (§8).
- **Gateway is separate.** The gateway path (`hald-gateway`) must not deserialize at all. It proxies bytes and headers (see 08 and https://code.claude.com/docs/en/llm-gateway-protocol.md).
- Why hand-roll: the official SDKs are Stainless-generated from a spec Anthropic doesn't publish separately (the `.stats.yml` in anthropic-sdk-go and anthropic-sdk-python shows only `configured_endpoints: 397`, with no spec URL). Every community crate lagged the 2026-10-21 changes. HAL's loop needs exact control over caching, betas, thinking signatures and server-side compaction.

## 2. OpenAI-compatible / local models

- **`async-openai` 0.43.0** (2026-11-01). 2.0k★, 3.8M recent downloads, MIT. It has Chat Completions, Responses and streaming, configurable `OPENAI_BASE_URL`, and a **`byot`** ("bring your own types") feature that adds `_byot` methods taking generic in/out types. That suits non-standard vLLM/llama.cpp fields. https://github.com/64bit/async-openai
- **Local servers also speak Anthropic Messages.**
  - llama.cpp server documents `POST /v1/messages` ("Anthropic-compatible Messages API", SSE streaming; tool use requires `--jinja`). https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md
  - llama-swap proxies "any OpenAI and Anthropic API compatible server". https://github.com/mostlygeek/llama-swap
  - vLLM has an Anthropic `/v1/messages` serving layer (merged in PR #22627, Oct 2025; it translates to chat internally). https://github.com/vllm-project/vllm/pull/22627 . The exact flag and current behaviour are unverified.
- **Pick: one internal `Provider` trait** (`stream(req: HalRequest) -> impl Stream<Item = HalEvent>`, plus `count_tokens`, `capabilities()`). HAL's canonical message model is Anthropic-shaped. Two wire impls:
  1. `AnthropicWire`: Anthropic, and local hosts via llama-swap `/v1/messages`.
  2. `ChatCompletionsWire`: OpenAI-compatible fallback for models whose chat template only works on `/v1/chat/completions`. Either hand-roll it (small, since HAL only needs chat + tools + stream) or use `async-openai` with `byot`.
- Don't adopt `rig`/`genai` as the core abstraction, because HAL's loop needs provider-specific features (cache breakpoints, thinking signatures, server tools).

## 3. MCP: `rmcp` (official Rust SDK)

- **`rmcp` 3.12.0** (2026-11-26; 3.11.0 shipped 2026-11-17). https://github.com/modelcontextprotocol/rust-sdk
  - 4.2k★, pushed 2026-12-01, 33.5M recent downloads.
  - crates.io license: Apache-2.0. The repo LICENSE notes an MIT→Apache-2.0 transition, so older contributions may remain MIT.
  - Tier 1 per 08.
- **Spec versions.** `ProtocolVersion` constants in `crates/rmcp/src/model.rs`: `2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25`, **`2026-07-28`**.
  - `LATEST = 2026-07-28`. `LATEST_WITH_INITIALIZE = 2025-11-25`; 2026-07-28 removes the `initialize` handshake, which is the "stateless" revision.
  - Clients can set `preferred_versions` plus `legacy_version` for fallback.
  - The README says it implements stable `2026-07-28`, including server discovery and negotiation, transport-neutral subscriptions, long-running tasks, response caching, multi-round-trip requests and standard HTTP routing headers, "while remaining fully compatible with 2025-11-25".
- **Feature flags** (Cargo.toml):
  - Roles: `client`, `server` (default).
  - stdio: `transport-io`, `transport-child-process`.
  - Streamable HTTP client: `transport-streamable-http-client-reqwest`, plus a `-unix-socket` variant.
  - Streamable HTTP server: `transport-streamable-http-server`, a tower service you can mount in axum.
  - OAuth: `auth`, `auth-client-credentials-jwt`, `auth-enterprise-managed`.
  - Other: `elicitation`, `request-state` (SEP-2322 HMAC), `skills-fs`.
  - There is no WebSocket transport; it is commented out.
- **OAuth** (docs/OAUTH_SUPPORT.md): OAuth 2.1 + PKCE S256, RFC 8707 resource binding, RFC 9728 protected-resource metadata, RFC 8414/OIDC discovery, RFC 7591 DCR, CIMD (SEP-991), scope step-up on 403 (SEP-835), auto refresh, injectable HTTP client, and opt-in EMA/XAA ID-JAG exchanges.
- **Fit.** It covers HAL's client side (stdio + remote MCP with OAuth) and server side (the permission tool for the Claude Code bridge; HAL tools exposed to other agents). Block's goose and Codex both use it.
- **Risks:**
  - Fast minor churn. Codex pins `rmcp = "=3.6.0"` at a git rev. Pin an exact version and upgrade deliberately.
  - Default-feature `#[tool]` macros returning `Json<T>` emit `structuredContent`/`outputSchema`. Claude Code's permission tool rejects that (§13).
- **Pick:** `rmcp = { version = "=3.12.0", default-features = false, features = [...] }`, chosen per crate.

## 4. TUI

| Crate | Version (date) | Activity / license | Use |
|---|---|---|---|
| `ratatui` | 0.30.2 (2026-06-19) | 23.5k★, pushed 2026-11-30, MIT. Split into `ratatui-core 0.1.2`/widgets/backends. Default backend is crossterm 0.29 (`crossterm_0_28` optional). | Core. Codex uses 0.30.2 with features `scrolling-regions`, `unstable-backend-writer`, `unstable-rendered-line-info`, `unstable-widget-ref`. |
| `crossterm` | 0.29.0 (2025-04-05) | 4.3k★, pushed 2026-12-01, MIT | Backend. Has `BeginSynchronizedUpdate`/`EndSynchronizedUpdate` (`src/terminal.rs`) for DEC 2026 synchronized output. **Codex patches crossterm to a fork** (`openai-oss-forks/crossterm`). Fork commits from 2026-09 to 11 cover fragmented mouse reports, Windows Terminal Escape, preserving startup input, and color queries. Expect to hit the same edge cases. |
| `ratatui-textarea` | 0.9.5 (2026-11-28) | ratatui-org fork of `tui-textarea` (that original: 0.7.0, 2024-10, effectively stalled). MIT. | Composer input. Codex wrote its own `chat_composer.rs` (paste-burst detection, history, mentions); expect to do the same eventually. `edtui 0.11.9` if you want vim modes. |
| `ratatui-image` | 11.1.0 stable (2026-10-18); 12.0.0-rc.3 | 424★, MIT | Kitty / Sixel / iTerm2 with halfblocks fallback. Detects by env vars, then by querying the terminal. Screenshot test matrix covers xterm, foot, kitty, wezterm, ghostty and others. |
| `pulldown-cmark` | 0.13.6 (2026-10-30) | MIT | Markdown parsing. **Write your own ratatui renderer** like Codex (`markdown_render.rs`, `markdown_stream.rs` for incremental streaming). `tui-markdown 0.3.13` calls itself an "experimental Proof of Concept". `termimad 0.35.5` isn't ratatui-native. |
| `syntect` 5.3.0 (2025-09-27) + `two-face` 0.5.3 (2026-11-28) | | MIT; MIT/Apache | Highlighting with bat's extra syntaxes. Codex uses `syntect` with `default-features=false` and the `two-face` `syntect-onig` feature. `tree-sitter-highlight 0.27.2` is an alternative (more grammars to vendor). |
| `similar` | 3.2.1 (2026-10-24) | Apache-2.0, mitsuhiko | Line/word diffs for edit previews. Codex uses `diffy 0.4/0.5` for unified-diff render and patch apply. Use both: `similar` for inline word diff, `diffy` for unified patches. |
| `vt100` 0.18.1, `portable-pty` 0.9.0 | | MIT | Render live PTY output of long-running commands inside a cell (Codex uses both). |
| `textwrap`, `unicode-width`, `unicode-segmentation` | | | Wrapping. Width bugs are the #1 TUI bug class. |

**Reference architecture: `openai/codex` `codex-rs/tui`** (Apache-2.0, 137k★, pushed 2026-12-01). The file list (fetched) shows:
- `custom_terminal.rs`, a forked ratatui `Terminal`.
- `insert_history.rs`, which commits finished cells into **native terminal scrollback** using the scrolling-regions feature instead of an alt-screen, so scrollback, search and copy keep working.
- `chatwidget.rs` + `history_cell/` + `bottom_pane/` (composer, approval overlay, popups).
- `markdown_stream.rs`, `diff_render.rs`, `streaming/`, `pager_overlay.rs`, `resume_picker.rs`, `terminal_capabilities.rs`, `shimmer.rs`.
- `app_server_session.rs`. The TUI is a client of the app-server protocol, not linked to core directly.

The insert-history semantics are inferred from file names and features (unverified in detail). HAL should copy this shape: `hal-tui` talks to `hal-core` only through `hal-proto` events.

## 5. Codex CLI (codex-rs): what to reuse

- **License.** Apache-2.0 (workspace `license = "Apache-2.0"`). Vendoring is allowed with the NOTICE kept.
- **No codex crates are published on crates.io.** Searches for `codex-core`, `codex-linux-sandbox`, `codex-apply-patch` and `codex-exec` return nothing; the crates.io `codex` crate is Typst's. Reuse means a git dependency pinned by rev, or copying code.
- Release cadence: `rust-v0.174.0-alpha.14` came out 2026-12-01, several alphas per day. Don't track `main`.

| Crate (path) | What it is | Coupling | HAL use |
|---|---|---|---|
| `linux-sandbox` (`codex-linux-sandbox`) | A standalone helper executable plus `run_main()` lib. README: "uses **bubblewrap** for filesystem and namespace isolation, and **seccomp** for syscall filtering … also retains the legacy **Landlock** filesystem implementation". Has transparent TCP via an in-process smoltcp stack + SOCKS5 relay + private DNS stub. Requires distro `bwrap`, user and net namespaces, `/dev/net/tun`. | Depends on `codex-network-proxy`, `codex-protocol`, `codex-sandboxing`, `codex-process-hardening` | **Study, maybe vendor.** The design is the template for `hal-sandbox`. |
| `network-proxy` | Local HTTP (3128) + SOCKS5 (8081) policy proxy with allow/deny, a "limited" read-only mode, and HTTPS MITM when needed | Reads Codex `config.toml`; uses jsonwebtoken, aws-sigv4, otel | Study. HAL needs the same egress proxy for sandboxed tools. |
| `apply-patch` | Codex's patch-format parser and applier (tree-sitter-bash for heredoc extraction) | Now depends on `codex-exec-server` | Low value: Claude is trained on str_replace-style editing, not the Codex patch grammar. Only for GPT/OSS local models (unverified fit). |
| `exec`, `exec-server`, `execpolicy` (+ `execpolicy-rules`, starlark 0.14) | Non-interactive runner; exec server; Starlark command-prefix policy | Heavy | Study `execpolicy` for HAL's `Bash(git diff *)`-style rules. |
| `app-server-protocol` / `app-server` | JSON-RPC thread/turn/item protocol (e.g. `thread/list`, `item/commandExecution/requestApproval`, `experimentalApi` capability flags); TS types via `ts-rs 11` | Depends on many codex crates | **Model `hal-proto` on it** (08 already converged here). Don't depend on it. |
| `process-hardening`, `keyring-store`, `secrets`, `workload-identity`, `otel` | Small focused crates | Mixed | Read for ideas. |

Codex's workspace pins are a useful sanity check on HAL's choices: `ratatui 0.30.2`, `crossterm 0.29` (forked), `rmcp =3.6.0` at a git rev, `landlock 0.4.4`, `seccompiler 0.5.0`, `reqwest 0.12`, `eventsource-stream 0.2.3`, `pulldown-cmark 0.10`, `similar 2.7`, `diffy`, `tree-sitter 0.25`, `keyring 3.6`, `age 0.12.1`, `opentelemetry 0.31`, `tracing-opentelemetry 0.32`, `sqlx =0.9.0` (sqlite), `portable-pty 0.9`, `vt100`, `ts-rs 11`, `schemars 0.8`. Source: `codex-rs/Cargo.toml` (fetched).

## 6. Sandbox on Linux from Rust

| Option | Version / status | Notes |
|---|---|---|
| `landlock` crate | 0.4.8 (2026-11-20), 354★, MIT/Apache | Unprivileged FS (and on newer ABIs, TCP bind/connect and scoping) restrictions in-process. Codex now calls it "legacy" and leads with bwrap. Use as an extra layer inside bwrap. |
| `seccompiler` | 0.5.0 (2025-03-07), Apache-2.0/BSD-3 | Pure-Rust BPF compiler (Firecracker lineage). **The GitHub repo is archived**; code moved to the `rust-vmm/rust-vmm` monorepo (which has a `seccompiler/` dir). Still the best pure-Rust choice; Codex uses it. Watch for crates.io releases from the monorepo. |
| `libseccomp` crate | 0.4.0 (2025-04) | Needs the C libseccomp, which complicates static/musl builds. Skip. |
| `extrasafe` 0.5.1 (2024), `birdcage` 0.8.1 (2024, **GPL-3.0**) | stale / copyleft | Skip. |
| bubblewrap (`bwrap`) | v0.13.1 (2026-10-14) | Invoke via `tokio::process::Command` with `--unshare-all --share-net?`, `--ro-bind`, `--bind <worktree>`, `--die-with-parent`, `--new-session`, then `--seccomp <fd>` with a seccompiler-generated filter. Same approach as Codex and srt. Needs unprivileged user namespaces; Ubuntu 24.04+ AppArmor restricts them (unverified for the lab's distro). |
| **Anthropic sandbox-runtime (`srt`)** | v0.0.83 (2026-11-13). Repo moved to **`anthropics/sandbox-runtime`** (7.4k★, Apache-2.0). npm `@anthropic-ai/sandbox-runtime`. | **Yes, callable from Rust as a CLI:** `srt --settings <file> -- <cmd>`. `--control-fd <fd>` takes live JSON-lines config replacement. `srt proxy` / single-file `srt-proxy` executable (built with `bun run build:srt-proxy`) runs only the filtering proxy, with a decider process over an inherited fd. Linux backend = bubblewrap + proxies reached through Unix sockets bind-mounted into a namespace with no network. **Cost:** a Node or Bun runtime on every client (TLS termination needs Node or Bun ≥1.4); no Rust API; it's 0.0.x. Good fallback or parity reference, not the primary. |
| gVisor `runsc` | weekly tags; latest `release-20261123.2` | For `hald-worker` runner containers: `docker run --runtime=runsc`. Driving Docker from Rust: `bollard` crate (unverified version), or shell out to `docker`. |

**Pick:**
- **Local tools:** `hal-sandbox` = bwrap invocation + seccompiler filter + optional landlock inside, plus a HAL egress proxy (HTTP CONNECT + SOCKS5 allowlist, modelled on codex-network-proxy and srt). macOS: `sandbox-exec` profiles (Codex and srt both do this).
- **Server runners:** Docker + gVisor.
- **Escape hatch:** `--sandbox=srt` mode that shells out to `srt` where Node exists.

## 7. Server stack

| Concern | Crate | Version (date) | Status | Notes / pick |
|---|---|---|---|---|
| HTTP | `axum` | 0.8.9 (2026-04-14) | 28k★, MIT | **Pick.** + `axum-extra 0.12.6`. |
| Middleware | `tower` 0.5.3 (2026-01-12), `tower-http` 0.7.1 (2026-08-31) | | MIT | trace, cors, compression, timeout, request-id, limit. Rate limiting: `tower_governor 0.8.0` / `governor 0.10.4`. |
| OpenAPI | `utoipa` 6.0.0 (2026-09-22) | | MIT/Apache | **Pick** for the REST surface. `aide 0.15.1` (2025-08) is an alternative. |
| DB | **`sqlx`** 0.9.1 (2026-11-18) | | 17.8k★, MIT/Apache. **Repo moved to `transact-rs/sqlx`.** | **Pick.** Compile-time-checked SQL, `sqlx migrate`. Every Postgres queue crate below is on sqlx 0.9. |
| | `diesel` 2.4.0 (2026-11-13) | | | Sync-first (diesel-async separate). Skip. |
| | `sea-orm` 2.0.4 (2026-09-27) | | | ORM layer HAL doesn't need. Skip. |
| Vectors | `pgvector` (pgvector-rust) | 0.4.2 (2026-05-22) | 209★, maintained by the pgvector author | Features `sqlx` (supports `>=0.8,<0.10`), `diesel`, `postgres`, `serde`, `halfvec` via `half`. **Pick.** |
| Job queue | custom `SKIP LOCKED` | n/a | | **Pick for agent runs.** One `jobs` table (lease_until, heartbeat, attempt, concurrency_key, cancel_requested) plus LISTEN/NOTIFY. About 300 LOC, and the shape matches HAL's job_runs/UI exactly. |
| | `graphile_worker` (rs) | 0.15.0 (2026-11-24) | 89★, active, MIT | Rust rewrite of Graphile Worker, mostly schema-compatible. Queues, job keys, cron, LISTEN/NOTIFY. **Fallback pick.** |
| | `apalis` 1.3.0 (2026-11-28) + `apalis-postgres` 1.2.0 + `apalis-cron` 1.2.0 | | 1.5k★, MIT | Most popular. Tower-style layers. Fine, more abstraction. |
| | `underway` 0.2.0 (crates 2025-07; repo active 2026-11) | | 176★, by the axum-login/tower-sessions author | Typed multi-step durable workflows, cron, heartbeats, fencing, transactional enqueue. Promising, but low adoption. |
| | `dbos` (Rust) 0.6.0 (2026-11-10) | | 52★, MIT. README: **"Pre-production release … isn't yet supported for production use"** | Watch; not for MVP. |
| | `sqlxmq` 0.6.0 (2025-05) | | stale | Skip. |
| Cron | **`croner`** 5.0.1 (2026-11-25) | | MIT | **Pick.** Parse and compute next fire; HAL's scheduler loop enqueues. `cron 0.17.0` is an alternative. `tokio-cron-scheduler 0.15.1` (2025-10) is in-memory, so skip for multi-instance. |
| Telemetry | `tracing` 0.1.44, `tracing-subscriber`, **`opentelemetry`/`opentelemetry_sdk`/`opentelemetry-otlp` 0.33.1** (2026-10-09), **`tracing-opentelemetry` 0.34.0** (2026-09-23) | | Apache-2.0 / MIT | **Logs and Metrics API/SDK/OTLP are Stable as of 0.33.1. Traces API/SDK/OTLP are still Beta.** Context and propagators are Beta; Prometheus exporter is Beta (opentelemetry-rust README, fetched). Mature enough. Pin all four in lockstep, because tracing-opentelemetry tracks specific otel minors. `metrics-exporter-prometheus 0.19.0` if you'd rather scrape. |
| Sessions / auth glue | `tower-sessions` 0.15.0, `axum-login` 0.19.0 | | MIT | Browser sessions for the web UI if not delegating fully to the IdP. |
| Policy | `cedar-policy` 4.15.0 (2026-11-16) | | Apache-2.0 | Optional for IAM rules (07). Plain SQL + Rust may suffice for MVP. |
| Object store | `object_store` 0.14.2 | | Apache arrow-rs | FS for MVP, MinIO/S3 later, one API. |

## 8. Auth with no IdP

What HAL needs:
- Human login: a browser, plus a CLI device-code flow for SSH and headless use.
- Guests.
- Revocable sessions.
- An issuer whose JWTs Anthropic WIF will accept.

**Anthropic WIF facts** (https://platform.claude.com/docs/en/manage-claude/wif-reference, fetched):
- Exchange: `POST /v1/oauth/token` with JSON `grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer`, `assertion`, `federation_rule_id` (`fdrl_…`), `organization_id`, and optional `service_account_id` / `workspace_id`.
- JWT rules:
  - **Asymmetric algorithms only** (ES256/384/512, RS*, PS*). HMAC and `none` are rejected.
  - **`kid` required.**
  - `sub`, `iat` and `exp` are required. Lifetime is ≤ the issuer max (default 1 h). 30 s skew.
  - A `jti` is single-use per issuer.
- Rules match on `subject_prefix`, `claims` and `audience`, or a CEL `condition`.
- Scopes include `workspace:inference` and `workspace:developer`. Token lifetime is 60–86400 s (default 3600).
- **JWKS modes are `discovery`, `explicit_url` and `inline`.** Issuer/JWKS URLs that Anthropic *fetches* must be https:443 on a public DNS name. In **`inline`** and `explicit_url` modes Anthropic only string-compares `iss`, so **an internal-only hostname works if you upload the JWKS inline.** That fits a single internal VM. The trade-off is manual re-upload on key rotation.

Options:

| Option | Facts | Verdict |
|---|---|---|
| **(b1) Rauthy** (sebadob/rauthy) | v0.38.0 (2026-11-30), 1.5k★, Apache-2.0, Rust. Default embedded Hiqlite **or Postgres**. Independent security audit (v0.32 report). Passkey-only accounts, **OAuth 2.0 Device Authorization Grant**, upstream "login with …" providers, DPoP, admin UI, events/auditing, PAM/NSS modules. Single primary maintainer (≈3k of the commits). | **Pick for humans.** It drops passkeys, device grant, email flows and admin UI from HAL's 2-month scope. Run it as one compose service on the same Postgres (own DB). |
| (b2) Kanidm | v1.12.2 (2026-11-26), 5.6k★, MPL-2.0, Rust. OIDC with PKCE and ES256 by default; passkey-first. **Device flow sits behind the `dev-oauth2-device-flow` feature and the handler has `TODO` stubs** (`server/lib/src/idm/oauth2.rs`). Own DB, not Postgres. | Not for HAL: no production device flow for the CLI. |
| (b3) Zitadel / Authentik | Zitadel v4.21.0 (2026-12-01), **AGPL-3.0**, Go, Postgres. Authentik 2026.11.0-rc3, Python/Go. | Both are full-featured but heavier to operate (unverified resource footprint). Zitadel's AGPL is fine for internal use but is a policy question. |
| (a) Embed in `hald` | `webauthn-rs` 0.6.2 (2026-10-31, 728★, **MPL-2.0**, now RustCrypto-based) for passkeys. `lettre` 0.11.24 for magic links. `openidconnect` 4.1.0 for optional upstream Google/GitHub. A **custom RFC 8628** endpoint (about 300–500 LOC: `device_codes` table, user_code entry page, polling with `slow_down`). `oxide-auth` 0.6.1 (last release 2024-06) is stale and has no device grant (unverified), so skip it. | Viable fallback, but all the security-critical code becomes HAL's to own and audit. |

**Pick:**
1. **Rauthy** issues user tokens (OIDC code+PKCE for the browser, device grant for `hal login`).
2. **`hald`** validates them as a resource server: `jsonwebtoken 12.0.0` (2026-11-13, features `aws_lc_rs`; ES256/EdDSA; JWK support), with a JWKS cache. It maps `sub` to HAL users, teams and roles in its own tables. Guests come in as Rauthy accounts with a `guest` group plus a HAL-side sponsor and expiry.
3. **`hald-gateway`** holds its *own* ES256 signing key (in the envelope-encrypted secrets store) and mints short-lived (≤5 min) assertions:
   - `iss=https://hal.<lab>/gw`, `sub=hal:team:<id>` or `hal:user:<id>`, `aud=anthropic`, `jti`.
   - It exchanges them at `/v1/oauth/token`, caches the access token until about 60 s before expiry, and serves `/.well-known/openid-configuration` + `/jwks.json` anyway.
   - Register the issuer in **inline** JWKS mode.
   - Per-team federation rules (`subject_prefix=hal:team:<id>`) give per-team Anthropic service accounts and workspaces, so Anthropic-side spend is attributable.
4. CLI side: `oauth2` 5.0.0 has a device-code client (`google_devicecode.rs` example) and PKCE. `openidconnect` 4.1.0 adds ID-token validation.
- Avoid passwords. If needed, use `argon2` 0.6.0.

## 9. Secrets

- **Envelope encryption in Postgres.** A per-secret DEK, encrypted under a KEK held in a file or env (later KMS/OpenBao). Cipher: AES-256-GCM via **`aws-lc-rs` 1.19.0** (2026-10-28; also rustls's default provider, FIPS build available). RustCrypto `aes-gcm 0.11.1` / `chacha20poly1305 0.11.0` are pure-Rust alternatives. `ring` 0.17.14 has had no release since 2025-03, so prefer aws-lc-rs. Wrap material in `secrecy 0.10.3` + `zeroize 1.9.2`.
- **Files, backups and deploy secrets:** `age` 0.12.1 (2026-07-14; str4d/rage, 3.8k★, MIT/Apache), the same format as the SOPS+age plan in 08. Codex also depends on `age 0.12.1`.
- **CLI credential storage:** `keyring` 4.2.0 (2026-08-29) is now a thin wrapper. The project recommends **`keyring-core` 1.1.0** (2026-11-20) plus per-platform store crates (macOS Keychain, Windows Credential Manager, Linux Secret Service/keyutils). Headless Linux and SSH boxes often have no Secret Service, so fall back to `~/.config/hal/credentials.json` (0600) like Codex's `keyring-store`. Store only the refresh token; access tokens live in memory.

## 10. Distribution

- **`dist` (formerly cargo-dist)** 0.34.0 (2026-11-02), 2.2k★, Apache/MIT. Commits continued through 2026-11-30, so it's maintained despite axo's reduced activity.
  - Installers: `shell`, `powershell`, `npm`, `homebrew`, `msi`.
  - `install-updater`, GitHub attestations.
  - **`hosting = ["simple", "github"]` with `simple-download-url = "https://hal.<lab>/releases/{tag}"` (since 0.31.0).** Installers try the simple URL first. That lets `hald` (or MinIO behind Caddy) host the binaries. https://github.com/axodotdev/cargo-dist/blob/main/book/src/reference/config.md
  - CI generation targets GitHub Actions with native runners per target. If the lab uses GitLab, run `dist build` in custom CI (unverified ergonomics).
- **Self-update:**
  - **`self_update` 1.3.4** (released 2026-12-01, 972★, MIT) has GitHub/GitLab/Gitea/Gitee/**S3 (MinIO)**/**Manifest (any static server)** backends. Pick it with the Manifest backend served by `hald`, gated by `requiredMinimumVersion` policy (08).
  - Add signature verification with `minisign-verify 0.3.0` before `self-replace 1.5.1` (2026-10-26).
  - `axoupdater` 0.10.3 reads dist install receipts but supports only GitHub Releases or Axo Releases, so it isn't usable for self-hosted (per README).
- **Cross-compiling:**
  - linux x86_64/aarch64 (gnu + musl): `cargo-zigbuild` 0.24.1 from one Linux host. `cross` 0.2.5 (2023) is stale.
  - macOS: native macOS runner, needed for codesign/notarize; zig cross to Darwin works but signing doesn't (unverified).
  - Windows: optional; native runner.
  - Keep **musl static** for `hal` so it runs on any lab box. Note that bwrap/landlock are runtime dependencies, not link-time.

## 11. Embeddings and rerank (Commons)

- **TEI (text-embeddings-inference)** v1.10.0 (2026-11-25), 5.1k★, Apache-2.0, Rust (candle/ORT backends).
  - Images: `ghcr.io/huggingface/text-embeddings-inference:{cuda,cpu,turing,…}-1.10`.
  - Endpoints: `/embed`, `/rerank`, `/embed_sparse` (SPLADE pooling, only for `ForMaskedLM` models), and an OpenAI-compatible `/v1/embeddings`.
  - Supported archs include **XLM-RoBERTa (absolute positions)** for embeddings and **XLM-RoBERTa sequence classification** for rerank. **bge-m3** and **bge-reranker-v2-m3** are both XLM-RoBERTa, so they're supported by architecture, though neither is in the README's example tables (unverified by test).
  - bge-m3's *sparse/colbert* heads are not exposed by TEI (unverified). Use Postgres FTS (`tsvector`) for the lexical leg of hybrid search.
- **`fastembed`** 7.8.0 (2026-11-22), 1.1k★, Apache-2.0. ONNX via `ort`, plus a candle backend for some models. Lists **BAAI/bge-m3 (dense *and* sparse)** and **bge-reranker-v2-m3**. Runs in-process with no server, but `ort` brings onnxruntime native libs into the build and CPU-only throughput is limited.
- **`candle`** (candle-core 0.11.1, 21k★): a framework, not a service. Only if you need custom models.
- **Pick:**
  - Two TEI containers on a GPU host (or the CPU images on the VM for MVP volume): `tei-embed` with bge-m3 and `tei-rerank` with bge-reranker-v2-m3.
  - `hal-commons` calls them with `reqwest`, stores `vector(1024)` (or `halfvec`) in pgvector with HNSW, and fuses with FTS via RRF.
  - `fastembed` only as the offline or laptop fallback.

## 12. Token counting

- **Anthropic `POST /v1/messages/count_tokens`** is "free to use but subject to requests per minute rate limits", with a separate limit from message creation. It returns an **estimate** and does no caching. Claude Opus 4.7+ and the 5.x families use a newer tokenizer (about 30% more tokens than earlier models), so don't reuse old counts. https://platform.claude.com/docs/en/build-with-claude/token-counting
- No public Claude tokenizer exists. Use:
  1. **Authoritative:** `usage` (input, cache_creation, cache_read, output) from every response, stored in `llm_requests`.
  2. **Pre-flight / compaction trigger:** `count_tokens` (the gateway can cache by prefix hash).
  3. **UI estimate:** a bytes/char heuristic calibrated per model family from observed `usage` ratios.
- **Local models:**
  - `tokenizers` 0.23.2 (HF, Apache-2.0; 1.0.0-rc.5 is out) loads the model's `tokenizer.json`.
  - `tiktoken-rs` 0.12.1 covers OpenAI-family encodings (o200k etc.).
  - Or call the server's own tokenize endpoint (llama.cpp `/tokenize`; vLLM `/tokenize`, unverified).

## 13. Claude Code bridge from Rust

**Confirmed flags** (https://code.claude.com/docs/en/cli-reference and https://code.claude.com/docs/en/headless, fetched 2026-12-01):
- `-p` with `--input-format stream-json --output-format stream-json --verbose`, plus `--include-partial-messages` and `--replay-user-messages`.
- `--permission-prompt-tool mcp__<server>__<tool>`. Claude Code waits up to `MCP_TIMEOUT` (30 s) for that server.
- `--permission-prompts host|none` (v2.1.259+).
- `--permission-mode default|manual|acceptEdits|plan|auto|dontAsk|bypassPermissions`. `-p` starts in Manual mode since v2.1.302.
- `--resume <id|name|abs .jsonl path>`, `--session-id <uuid>`, `--fork-session`, `--no-session-persistence`.
- `--mcp-config` + `--strict-mcp-config`, `--settings <file|json>`, `--setting-sources user,project,local`.
- `--append-system-prompt[-file]`, `--agents <json|file>`, `--tools`, `--allowedTools`/`--disallowedTools`.
- `--max-turns`, `--max-budget-usd`, `--json-schema`.
- `--forward-subagent-text`, `--include-hook-events`, `--worktree`.

**`--bare`:**
- Skips discovery of hooks, skills, commands, subagents, plugins, MCP, auto memory and CLAUDE.md. Settings files and permission rules are still read.
- **No OAuth/keychain:** needs `ANTHROPIC_API_KEY` or **`apiKeyHelper` in `--settings`**.
- **Hooks don't run, even ones passed via `--settings`.**
- No system reminders and no background tasks.
- "Will become the default for `-p` in a future release."

**Without `--bare`:** `-p` runs a repo's `.claude/settings.json` hooks and `.mcp.json` servers **even in untrusted folders**.

**Permission tool contract** (https://code.claude.com/docs/en/errors.md):
- Return **a single text block** whose text is `{"behavior":"allow"}` (optionally with `updatedInput`) or `{"behavior":"deny","message":"…"}`.
- Return **no `structuredContent`**. With rmcp, return `CallToolResult::success(vec![Content::text(json)])`, not a `Json<T>` structured result.
- An `allow` for an MCP tool marked `requiresUserInteraction` is converted to deny.
- Inputs of about 40 KB or more need care.

**Hooks:** hook `type` can be `command`, **`http`** (POST JSON to `url`, with `headers` and `allowedEnvVars`, plus `onFailure: continue|block` from v2.1.295), or `mcp_tool`. `PreToolUse` can return `permissionDecision: "defer"` in `-p` mode when there is a single tool call. The turn then ends with `stop_reason: "tool_deferred"` + `deferred_tool_use`, and the caller resumes with `--resume`. https://code.claude.com/docs/en/hooks.md

**Gateway routing:**
- Set `ANTHROPIC_BASE_URL=https://hal.<lab>/cc` plus `apiKeyHelper` (output sent as both `X-Api-Key` and `Authorization: Bearer`; https://code.claude.com/docs/en/settings-reference). The helper is `hal auth print-token --audience cc`, which returns a short-lived HAL token.
- The gateway must forward `anthropic-beta`, `anthropic-version` and body fields untouched. Endpoints: `/v1/messages?beta=true`, optional `/v1/messages/count_tokens`, `/v1/models?limit=1000` (3 s timeout, no redirects) for picker discovery.
- Managed settings `allowedProviders: ["customEndpoint"]` (v2.1.285+) pins Claude Code to the gateway.
- Sources: https://code.claude.com/docs/en/llm-gateway.md and https://code.claude.com/docs/en/llm-gateway-protocol.md

**Interrupt:**
- SIGTERM: exit 143, and the in-progress turn is left unfinished.
- **SIGINT ends the turn.** The SDK's `interrupt()` uses the undocumented stdio control channel.
- From Rust: send SIGINT to the child for "stop this turn". Whether the stream-json process then accepts further stdin messages is unverified; test it. Otherwise end stdin and `--resume`.

**Unofficial Rust ports** of the Agent SDK control protocol: `anthropic-agent-sdk` 0.2.75 (2025-12) and `claude-sdk` 2.1.0 (2026-06, 3★). Don't depend on them, because the protocol isn't public. Read them only to see what control messages exist.

### Driver design (`hal-bridge-cc`)

```
CcSession::spawn(cfg) ->
  1. Worktree: HAL-managed path; CLAUDE_CONFIG_DIR=<per-session dir> (private transcripts).
  2. Start the in-process rmcp server (feature transport-streamable-http-server, mounted on
     an axum router bound to 127.0.0.1:0, random bearer token):
       tools: approve(tool_name, input, tool_use_id) -> relays to HAL permission engine /
              TUI / remote approver; returns text-only {"behavior":...}
              + optional HAL tools (commons_search, hal_ask_user, ...)
     Also an axum route /hooks/{event} for "type":"http" hooks (PreToolUse, PostToolUse,
     Stop, SubagentStop, PreCompact, SessionEnd) -> HAL policy + telemetry.
  3. Write mcp.json {"mcpServers":{"hal":{"type":"http","url":..., "headers":{"Authorization":...}}}}
     and settings.json {apiKeyHelper, env:{ANTHROPIC_BASE_URL, OTEL_*}, hooks:{... http ...},
     permissions:{deny:[...]}}.
  4. Command: claude -p --input-format stream-json --output-format stream-json --verbose
       --include-partial-messages --replay-user-messages --forward-subagent-text
       --permission-mode default --permission-prompt-tool mcp__hal__approve
       --mcp-config mcp.json --strict-mcp-config --settings settings.json
       --setting-sources ""?  (unverified: whether empty is accepted; else omit project/local)
       --append-system-prompt-file hal.md --max-budget-usd N --max-turns N
       --session-id <uuid> | --resume <id> [--fork-session]
     Mode choice: NOT --bare when HAL needs hooks (bare disables them); use --bare for
     batch jobs where the MCP permission tool alone suffices.
     kill_on_drop(true), own process group (setsid) so SIGINT/SIGTERM target the tree.
  5. stdin task: mpsc<UserMsg> -> serialize {"type":"user","message":{"role":"user","content":[...]}}\n
  6. stdout task: tokio LinesCodec (raise max line length: tool results can be large) ->
     serde enum CcEvent { System{subtype: init|api_retry|compact_boundary|permission_denied|...},
       Assistant, User, StreamEvent, Result, #[serde(other)] Unknown } -> map to hal_proto::Event
     (carry parent_tool_use_id for sherpa nesting). Feature-detect via system/init.capabilities.
     Treat each `result` as end-of-turn, not end-of-process.
  7. stderr task -> tracing at debug; exit status -> SessionEnded{code}; 143 = SIGTERM.
  8. Supervisor: a per-session tokio task with a watchdog (no output for N min -> SIGINT, then SIGTERM).
     Costs come from result.total_cost_usd (client estimate) AND the gateway ledger (authoritative).
```

---

## → HAL Rust stack (pinned)

Toolchain: Rust stable (edition 2024), `resolver = "3"`. Workspace-level `[workspace.dependencies]` pins everything below. `cargo-deny` + `cargo-vet`/`cargo-audit` run in CI. Versions are crates.io latest as of 2026-12-01.

```
hal/
├─ Cargo.toml                    # workspace, [workspace.dependencies] pins
├─ dist-workspace.toml           # dist 0.34.0: installers=[shell,homebrew], hosting=[simple], simple-download-url
├─ crates/
│  ├─ hal-proto/                 # wire types: client<->core (JSON-RPC thread/turn/item, Codex-style), client<->hald REST/WS
│  ├─ hal-telemetry/             # tracing + OTel init shared by every binary
│  ├─ hal-providers/             # Provider trait; anthropic (hand-rolled), chat-completions; retries; caching helpers
│  ├─ hal-core/                  # agent loop, turn state machine, context/compaction, permission engine, hooks, sessions
│  ├─ hal-tools/                 # read/edit(str_replace)/write/bash/grep/glob/web_fetch/todo; uses hal-sandbox
│  ├─ hal-sandbox/               # bwrap argv builder, seccomp filter, landlock layer, egress proxy, srt adapter, macOS seatbelt
│  ├─ hal-mcp/                   # rmcp client manager (stdio/HTTP/OAuth) + HAL MCP servers
│  ├─ hal-bridge-cc/             # claude CLI driver (above)
│  ├─ hal-tui/                   # ratatui app (codex-rs/tui shape), talks only hal-proto
│  ├─ hal-cli/                   # bin `hal`: clap, login (device grant), keyring, self-update, headless `hal run`
│  ├─ hal-commons/               # TEI client, pgvector+FTS hybrid retrieval, ingestion
│  ├─ hald-db/                   # sqlx models, migrations, job table, ledger
│  ├─ hald-auth/                 # OIDC RP to Rauthy, JWT validation/JWKS cache, RBAC, guest sponsorship
│  ├─ hald-gateway/              # LLM proxy (byte passthrough), routing to Anthropic/llama-swap, WIF issuer+exchange, ledger
│  ├─ hald-worker/               # job runner: leases, cron (croner), webhooks, docker+runsc runners
│  └─ hald/                      # bin `hald`: axum app composing api + gateway + worker (subcommands for split deploy)
```

| Crate | Pinned dependencies |
|---|---|
| **hal-proto** | `serde 1`, `serde_json 1`, `schemars 1.2.3`, `ts-rs 12.0.1` (web viewer types), `uuid 1`, `time`/`chrono` |
| **hal-telemetry** | `tracing 0.1.44`, `tracing-subscriber 0.3`, `tracing-appender`, `opentelemetry 0.33.1`, `opentelemetry_sdk 0.33.x`, `opentelemetry-otlp 0.33.1`, `tracing-opentelemetry 0.34.0` (bump all four together) |
| **hal-providers** | `reqwest 0.12.x` (match Codex; move to 0.13.5 once rmcp/your stack agree) with `rustls`, `stream`; `eventsource-stream 0.2.3`; `tokio 1.54`; `futures`; `serde_json`; `async-openai 0.43.0` (`chat-completion`, `byot`) *optional*; `tokenizers 0.23.2`, `tiktoken-rs 0.12.1` (feature-gated); `backon`/own retry |
| **hal-core** | `hal-proto`, `hal-providers`, `tokio`, `tokio-util 0.7.20`, `minijinja 3.1.0` (prompt templates), `jsonschema 0.64.0` (tool input validation), `globset`, `cel-interpreter 0.10` *optional* (rules) |
| **hal-tools** | `ignore 0.4.35`, `grep-searcher 0.1.18`/`grep-regex`, `similar 3.2.1`, `diffy 0.5.2`, `portable-pty 0.9.0`, `vt100 0.18.1`, `notify 9.0.0`, `gix 0.91` (read-only git status/diff) or shell `git` |
| **hal-sandbox** | `landlock 0.4.8`, `seccompiler 0.5.0`, `rustix 1.1.6`/`nix 0.32`, `caps 0.5.6`; runtime deps `bwrap ≥0.13`; optional `srt` CLI; proxy on `hyper 1` + `tokio` (allowlist CONNECT/SOCKS5) |
| **hal-mcp** | `rmcp =3.12.0` (`client`, `transport-child-process`, `transport-streamable-http-client-reqwest`, `auth`, `server`, `transport-streamable-http-server`, `elicitation`) |
| **hal-bridge-cc** | `tokio` (process, io-util, signal), `tokio-util` (codec), `hal-mcp` (server side), `axum 0.8.9` (loopback hook/MCP endpoints), `serde_json`, `uuid`, `nix` (killpg) |
| **hal-tui** | `ratatui 0.30.2` (`scrolling-regions`, `unstable-rendered-line-info`, `unstable-widget-ref`), `crossterm 0.29.0` (`event-stream`, `bracketed-paste`), `ratatui-textarea 0.9.5` (until a custom composer), `ratatui-image 11.1.0`, `pulldown-cmark 0.13.6`, `syntect 5.3.0` (no default features, `regex-onig` or `regex-fancy`) + `two-face 0.5.3`, `textwrap 0.16`, `unicode-width`, `unicode-segmentation`, `arboard 3` (clipboard) |
| **hal-cli** | `clap 4.6.10`, `oauth2 5.0.0` (device grant + PKCE), `openidconnect 4.1.0`, `keyring-core 1.1.0` + platform stores (or `keyring 4.2.0`), `self_update 1.3.4` (manifest backend), `minisign-verify 0.3.0`, `self-replace 1.5.1`, `dirs`, `toml`/`toml_edit`, `webbrowser` |
| **hal-commons** | `reqwest` (TEI `/embed`, `/rerank`), `pgvector 0.4.2` (`sqlx`, `halfvec`), `sqlx 0.9.1`; `fastembed 7.8.0` *optional* (offline) |
| **hald-db** | `sqlx 0.9.1` (`postgres`, `runtime-tokio`, `tls-rustls`, `macros`, `migrate`, `uuid`, `time`, `json`), `pgvector 0.4.2`; `sqlx-cli 0.9.1` in dev |
| **hald-auth** | `jsonwebtoken 12.0.0` (`aws_lc_rs`), `openidconnect 4.1.0` (RP), `tower-sessions 0.15.0` (web UI), `axum-login 0.19.0` *optional*; fallback embed path: `webauthn-rs 0.6.2`, `lettre 0.11.24`, `argon2 0.6.0` |
| **hald-gateway** | `axum 0.8.9`, `hyper 1`/`reqwest` streaming passthrough, `tower-http 0.7.1`, `tower_governor 0.8.0`, `jsonwebtoken 12` (ES256 WIF assertions), `aws-lc-rs 1.19.0`, `moka` (token cache; unverified version) |
| **hald-worker** | `croner 5.0.1`, own SKIP LOCKED queue on `sqlx` (fallback `graphile_worker 0.15.0`), `bollard` (Docker API; unverified version) or `docker` CLI with `--runtime=runsc` |
| **hald** | `axum 0.8.9`, `axum-extra 0.12.6`, `tower 0.5.3`, `tower-http 0.7.1`, `utoipa 6.0.0`, `rust-embed 8.14.0` (embedded web UI), `object_store 0.14.2`, `age 0.12.1` (backup encryption), `secrecy 0.10.3`, `zeroize 1.9.2`, `metrics-exporter-prometheus 0.19.0` *optional* |
| **Compose services** | `hald` (api+gateway+worker), `postgres:16` + pgvector, **`rauthy` v0.38.0** (Postgres backend), `tei-embed` + `tei-rerank` (TEI 1.10, bge-m3 / bge-reranker-v2-m3), `otel-collector`, `caddy`, optional `minio`, `grafana` |
| **Release tooling** | `dist 0.34.0`, `cargo-zigbuild 0.24.1`, `cargo-deny`, minisign |

### Risks and unknowns

1. **No official Anthropic Rust SDK.** HAL owns the client, and every API change lands on HAL (for example, `2026-10-21` removed sampling params and added `system`-role messages). Mitigations: unknown-variant catch-alls, raw beta passthrough, and a weekly contract test against the live API plus the published TS SDK's types.
2. **Claude Code bridge has no SDK-level control** (`interrupt()`, `setPermissionMode()`, `canUseTool` with abort, `SessionStore`, `prewarm()`).
   - Whether SIGINT under stream-json keeps the process alive for the next message is unverified.
   - Whether `--setting-sources ""` is accepted is unverified.
   - `--bare` disables hooks, which forces a choice between hook-based policy and clean isolation per run.
   - Fallback if it hurts: a ~300-line TS sidecar on the Agent SDK (TS-only), the one non-Rust exception.
3. **rmcp churn.** Minors land every ~1–2 weeks; Codex pins a git rev. Pin exactly. Also, the permission-tool `structuredContent` pitfall.
4. **crossterm edge cases.** Codex maintains a fork. HAL will likely need input-handling fixes (fragmented mouse reports, Escape on Windows Terminal, startup input). Budget time for a fork, or vendor Codex's fork commits (Apache-2.0/MIT).
5. **Codex code is not a library.** No crates.io releases, deep internal coupling, multiple alphas per day. Treat it as a reference, and vendor small pieces with attribution.
6. **Sandbox portability.**
   - bwrap needs unprivileged user namespaces; some distro AppArmor/sysctl settings block them (unverified for lab hosts).
   - The `seccompiler` repo is archived (moved to the rust-vmm monorepo), so release continuity is unclear.
   - macOS needs a separate seatbelt path.
   - srt needs Node or Bun.
7. **Auth sidecar bus factor.** Rauthy is largely single-maintainer. Mitigate by keeping HAL an OIDC RP only, so Rauthy can be swapped for Zitadel/Authentik/Kanidm-with-device-flow without HAL changes.
8. **WIF inline JWKS.** Key rotation needs a Console/Admin API re-upload, and the Admin API needs an `org:admin` OAuth token (not an Admin API key). Script it. Assertion max lifetime defaults to 1 h; `jti` is single-use.
9. **OTel Rust traces are still Beta** (0.33.1). Pin the four otel crates in lockstep; expect breaking minors.
10. **TEI + bge-m3 / bge-reranker-v2-m3:** supported by architecture but not in TEI's example tables. Smoke-test on the target GPU or CPU image. bge-m3 sparse output is unavailable via TEI.
11. **dist hosting.** The `simple` host is new (0.31+) and CI generation is GitHub-centric. `axoupdater` can't use self-hosted releases, hence `self_update` + minisign.
12. **reqwest 0.12 vs 0.13 split** across dependencies (rmcp, async-openai, self_update) can duplicate hyper/rustls stacks. Run `cargo tree -d` in CI and converge.
13. **Talent risk.** 1–2 builders, two months, async Rust across TUI, server and sandbox. Prioritise: providers → core loop → TUI inline viewport → gateway + ledger → bridge → Commons. Defer the custom composer, images and the srt adapter.
