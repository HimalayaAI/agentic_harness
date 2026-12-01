# 08: System architecture & tech stack

Track: reference architectures, internal company agent platforms, the client/server split, language and stack, control plane, distribution. Collected 2026-12-01. Out of scope, covered by sibling files: tool-calling internals (03), agent loop / TUI render performance (04), caching and perf (05), Commons retrieval and memory (06), security / IAM / evals detail (07), Cowork (02).

Claims carry a source URL and the date the page was published or fetched. **(unverified)** marks anything from memory, a secondary summary, or a search snippet that wasn't confirmed against a fetched primary page. The WebSearch budget ran out partway through this track, so several stack details below are marked unverified. Benchmark them before relying on them.

---

## 0. TL;DR decisions

1. **One agent core, many clients, one protocol.** Every mature harness has converged on a headless agent core with a versioned wire protocol, with the TUI as just one client: Codex App Server, OpenCode server, goose ACP, OpenHands agent-server, Managed Agents event API. Goose had to rewrite to get there because "each new feature had to be built twice". HAL should start this way.
2. **The session is an append-only event log that lives outside the harness.** Write it locally first as JSONL so the client works offline, then mirror it to Postgres `session_events` so sessions resume across machines and admins can audit them. The harness process is disposable ("cattle"). This is the pattern used by Managed Agents, the Agent SDK `SessionStore` and OpenHands V1.
3. **Thin control plane, not thin client.** Interactive turns run on the member's machine: files, shell, local GPU. The control plane (`hald`) owns identity, the **LLM gateway** (key brokering, budgets, routing, escalation), policy delivery, Commons, MCP catalog and tunnels, jobs, telemetry and the vault. Background and scheduled jobs run the same core in a sandbox runner that polls `hald` over outbound HTTPS only.
4. **Stack: TypeScript end to end.** The CLI is Bun-compiled to a single binary with an Ink/React TUI. The control plane is TS (Hono) on Bun or Node, with Postgres 16+ and pgvector as the only stateful store, and Postgres-native queues (pg-boss or Graphile Worker). Local models run through **llama-swap** in front of vLLM or llama.cpp on each GPU host. Deployment is one VM with Docker Compose and Caddy. No Kubernetes until there are more than about 3 GPU hosts or more than 50 concurrent background jobs.
5. **Build the gateway; don't put LiteLLM in the hot path.** The gateway is where IAM, budgets, hybrid escalation and Commons hooks meet. LiteLLM had two PyPI supply-chain compromises in 2026. If you use it at all, run it only as a pinned-digest Docker sidecar for exotic providers.

---

## 1. Reference architectures of comparable systems

### 1.1 Claude Managed Agents (CMA): Anthropic's own decomposition
Source: https://www.anthropic.com/engineering/managed-agents (2026-04-08). https://platform.claude.com/docs/en/managed-agents/overview (fetched 2026-12-01, beta header `managed-agents-2026-04-01`).

- **Three virtualized parts**, each behind a stable interface: **session** (an append-only event log), **harness** (the "brain" loop) and **sandboxes** (the "hands"). Each hand is exposed as `execute(name, input) → string`. The post says: "We're opinionated about the shape of these interfaces, not about what runs behind them."
- **The session log is the source of truth, outside both brain and hands.** It is written with `emitEvent(id, event)` and read with `getEvents()`. Because the harness is stateless, a crashed one is replaced by calling `wake(sessionId)` and then `getSession(id)` and resuming from the last event: "The harness also became cattle." The log also serves as context storage outside the window, so the harness can re-read old events instead of relying on lossy compaction.
- **Lazy sandbox provisioning** (`provision({resources})` only when a tool needs one) cut **p50 TTFT about 60% and p95 over 90%**.
- **Credentials never enter the sandbox or the harness.** The git token is used only at clone time. MCP calls go through a proxy that swaps a session token for vault credentials: "The harness is never made aware of any credentials."
- The original design's WebSocket stream was the only window into a session, which made failures hard to locate. A durable log fixed that.
- **API surface:** `/v1/agents`, `/v1/environments`, `/v1/sessions`. Events are sent by POST and streamed back over **SSE**, with names following `{domain}.{action}`. Agent = model + prompt + tools + MCP + skills. Environment = a cloud or self-hosted sandbox. Scheduled deployments provide cron. MCP tunnels are in research preview.
- **Self-hosted sandboxes** (https://platform.claude.com/docs/en/managed-agents/self-hosted-sandboxes, fetched 2026-12-01): the environment is a **work queue**. Your worker **polls over outbound HTTPS only**, claims the session, runs tool calls locally and posts results back. The model still runs at Anthropic. Prebuilt workers ship in the `ant` CLI and the Python, TS and Go SDKs. Only `memory_store` resources are allowed; file and GitHub resources return 400.
- **Self-hosted CMA** (https://platform.claude.com/docs/en/managed-agents/self-hosted, fetched 2026-12-01): you run `cma-server` (API, agent loop, storage) on **PostgreSQL 16+**, plus workers. There are three credentials: the server API key, the inference credential (held only by the server) and the environment key (held by workers). Inference can go to the Claude API, Bedrock, Vertex, Foundry or "your own model gateway". Access requires the account team and a separate license. This is the only ZDR-eligible CMA mode.
- **HAL takeaway:** copy the *shape*: session log, stateless harness, poll-based workers, credential proxy. CMA is a credible **optional backend for Claude-only background jobs**. It can't be HAL's core, because it doesn't support local or hybrid models, it's beta and not ZDR, and its loop isn't HAL's.

### 1.2 Claude Agent SDK hosting model
Source: https://code.claude.com/docs/en/agent-sdk/hosting (fetched 2026-12-01).
- `query()` **spawns a `claude` CLI subprocess** over stdio. That process owns the shell, the cwd and the **JSONL transcripts in `~/.claude/projects/`**. One session is one subprocess. The SDKs bundle a native Claude Code binary pinned to the SDK version.
- Four session patterns: **ephemeral** (a container per task), **long-running** (a container with many subprocesses behind HTTP or WS, sessions pinned by consistent hashing on `sessionId`), **hybrid** (an ephemeral container that hydrates from a `SessionStore` and writes back) and **multi-agent container**.
- `SessionStore` is a **dual-write mirror**: the subprocess writes local disk first and the SDK forwards batches to the store. Mirroring is best-effort; failures surface as `mirror_error` system messages. It covers transcripts only, not CLAUDE.md or workspace files.
- Sizing: 1 GiB RAM, 5 GiB disk and 1 CPU per agent as a floor. A container costs about $0.05/h, and **tokens dominate cost by an order of magnitude or more**.
- Multi-tenant isolation knobs: `settingSources: []`, `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`, a per-tenant `CLAUDE_CONFIG_DIR` and `cwd`, and per-tenant egress rules. These matter for HAL's Claude Code bridge on shared runners.
- Auth guidance: route the model key through `ANTHROPIC_BASE_URL` to a proxy that injects it, and keep tool credentials out of the agent environment by having a proxy inject them on egress.

### 1.3 Others (client vs. server, session storage, streaming)

| System | Client ↔ server split | Session / event storage | Streaming / protocol | Source |
|---|---|---|---|---|
| **Codex (OpenAI)** | The Rust core is hosted by a long-lived **App Server** process. VS Code and desktop spawn it as a child. Web runs it in a container provisioned by a worker. The TUI historically ran in-process and is being refactored into "just a client". | **Thread** (durable, resumable, forkable) > **Turn** > **Item** (typed, with started/delta/completed lifecycle). The history is persisted so clients can reconnect. | JSON-RPC ("lite") over stdio as JSONL, tunneled over the network when hosted. Browser to backend uses HTTP + SSE. Bidirectional, so the server can request approvals. | https://openai.com/index/unlocking-the-codex-harness (2026-02-04); https://developers.openai.com/codex/app-server |
| **OpenHands V1** | Packages split into `sdk`, `tools`, `workspace` and `agent_server`. `LocalWorkspace` runs in one process; `DockerWorkspace` and `RemoteAPIWorkspace` auto-spawn agent-server containers. The same agent code runs in either mode. | **Event-sourced state** with "negligible overhead". V1 cut system-attributable failures compared with V0. | REST + WebSocket for conversations, bash, files, events, desktop and VSCode. | https://arxiv.org/abs/2511.03690 (Nov 2025, MLSys 2026); https://docs.openhands.dev/sdk/arch/overview |
| **Goose (Block / AAIF)** | Old design: a Rust CLI running in-process, and an Electron app talking to `goosed` (REST + SSE). Features were built twice. New design: **one ACP server**, a TS TUI client and a Tauri desktop client. `goosed` and the Rust CLI are slated for removal. | Server-side (details unverified) | **ACP** (JSON-RPC over stdio). An RFD is open for an HTTP/WS transport. | https://goose-docs.ai/blog/2026/04/08/goose-acp-and-new-tui (2026-04-08) |
| **OpenCode (Anomaly / SST)** | On start it launches a **local HTTP server (Hono on Bun)**. The TUI, desktop, web and VS Code are all clients; `opencode serve` runs headless. Ramp chose it *because* it exposes an HTTP API. | Server-side, per session (details unverified) | REST + SSE | Secondary: https://ggprompts.github.io/htmlstyleguides/architecture/opencode/index.html (unverified); https://newsletter.pragmaticengineer.com/p/why-ramp-built-inspect |
| **Amp (Sourcegraph)** | TS CLI and editor clients. **Threads sync to ampcode.com**. `amp threads continue T-…` attaches to a thread from any device. Since the 2026-05 "Neo" rebuild, CLI threads are controllable from the web (live view, send, queue, cancel). | Server-side threads in multi-tenant GCP, with visibility from private to public | (unverified) | https://ampcode.com/docs/threads; secondary summaries (unverified) |
| **Letta** | A FastAPI server owns agents. Clients send only new messages. | **Postgres** (+pgvector) for state, memory and history. Migrations between versions are supported only on Postgres. | REST `/v1` on :8283 | https://docs.letta.com/core-concepts/ ; DeepWiki (unverified) |
| **LiteLLM proxy** | Python gateway with virtual keys (`/key/generate`), teams, budgets, RPM/TPM limits and Anthropic passthrough at `/anthropic/v1/messages`. Native `/v1/messages` is moving to a Rust gateway behind `LITELLM_RUST` in v1.95. | Postgres (+Redis at scale) | OpenAI- and Anthropic-compatible | https://docs.litellm.ai/docs/pass_through/anthropic_completion ; https://docs.litellm.ai/release_notes/v1.95.0/v1-95-0 |
| **Claude apps gateway** | Anthropic's **self-hosted gateway, built into the `claude` binary** (`claude gateway --config gateway.yaml`). OIDC SSO (Google Workspace supported) with **device-flow `/login`**, short-lived bearer tokens (1 h default), IdP-group to model allowlist, per-group managed settings, OTLP fan-out and per-user/group **spend limits**. | **Postgres 11+** holds device sign-in, rate counters, spend, audit and identity | Anthropic Messages API in, translated to Bedrock, Vertex, Foundry or the Anthropic API with failover. **Claude models only.** One OIDC issuer per gateway. No service-token flow for CI. | https://code.claude.com/docs/en/claude-apps-gateway (fetched 2026-12-01) |
| **Open WebUI** | Python (FastAPI) backend with a Svelte SPA. Speaks the OpenAI API and Ollama. | SQLite or Postgres, with a pluggable vector DB including pgvector | HTTP + websockets (unverified) | (unverified, from memory) |
| **Devin / Factory / Codex cloud** | All server-side agents in per-task cloud VMs or containers, with web, Slack and IDE clients attaching to a server-held session. Factory's "Droids" also ship a local CLI. | Server-side | (unverified) | (unverified, no primary architecture write-ups fetched) |

**Pattern summary:** (1) The core is headless with a stable protocol, and UIs are clients. (2) The session is a durable typed event log (thread, turn, item or event) that is resumable and forkable. (3) Execution is pluggable: local process, container or remote worker. (4) Credentials live server-side behind a proxy. (5) Streaming uses SSE or WS outward and JSON-RPC over stdio between a client and its local core.

---

## 2. Internal company agent platforms: decisions & lessons

| Company / system | Architecture decisions | Lessons relevant to HAL | Source |
|---|---|---|---|
| **Stripe Minions** | Forked **Block goose** (late 2024) and interleaved agent steps with **deterministic steps** (git, lint, tests). Each run gets a pre-warmed **devbox** (about 10 s spin-up) isolated from prod and the internet, so no permission prompts are needed. **Toolshed** is a central internal MCP server with 400+ tools, and agents get curated subsets. Runs start from Slack, CLI, web, docs and ticket triggers, and a web UI shows run decisions. CI is capped at 2 rounds. Rule files are shared with Cursor and Claude Code. | Use the same tools as humans. Shift feedback left. Use deterministic rails around agent nodes. Use **one org MCP hub** rather than per-user sprawl. Isolation removes the need for prompts. | https://stripe.dev/blog/minions-stripes-one-shot-end-to-end-coding-agents (2026-02-09); Part 2: https://stripe.dev/blog/minions-stripes-one-shot-end-to-end-coding-agents-part-2 |
| **Ramp Inspect** | **Modal Sandbox per session** with the full stack (Postgres, Redis, Temporal, RabbitMQ), a VS Code server and VNC + Chromium. A **cron rebuilds repo snapshots every 30 min**, so sessions start in seconds (under 5 s claimed). **OpenCode** is the harness, chosen for its HTTP API, open source and model-agnosticism. Clients are Slack, web and a Chrome extension, all **synced to the same session state, multiplayer**. Modal Dicts hold session locks and Queues route prompts. The stack lists **Cloudflare Durable Objects + SQLite + Agents SDK**, which reads as one DO per session (unverified). | Inspect writes over 50% of merged PRs. Build when you need internal integrations (telemetry, flags) and parallelism beyond laptops. Per-session state actors make multi-client sync easy. | https://modal.com/blog/how-ramp-built-a-full-context-background-coding-agent-on-modal (2026-02-19); https://newsletter.pragmaticengineer.com/p/why-ramp-built-inspect (2026-08-25, paywalled) |
| **Spotify Honk** | Kept **Fleet Management** (targeting, PRs, review, merge) and swapped only the transform step for an agent. Built an **internal CLI** that delegates to a swappable agent or LLM, runs lint through local MCP, uses LLM-as-judge on diffs, sends logs to GCP and **traces to MLflow**. Later ran Claude via the **Agent SDK in Kubernetes pods**. Backstage is exposed as MCP and CLI. Honk v2 adds shared sessions and team projects. | Standardization (commit tags, LLM quota management, trace collection) benefits every agent. Earlier platform investment paid off. The bottleneck moves to review. | https://engineering.atspotify.com/2025/11/spotifys-background-coding-agent-part-1 (2025-11-06); https://engineering.atspotify.com/2026/6/code-with-claude-coding-is-no-longer-the-constraint (2026-06-03) |
| **Shopify** | A **central LLM proxy** with reporting and **automatic failover across providers**, which let engineers keep working when a model was shut down. A usage dashboard tracks spend, who uses expensive tokens and reasoning time. **"Circuit breakers" ask "Did you mean to spend this?"** on long token-heavy jobs. Tool choice is open (Claude Code, Codex, Cursor, Copilot). Roast offers structured workflows mixing deterministic and AI steps. Aquifer, an agent platform with a gateway and credentials proxy, is from a secondary source (unverified). | The gateway is the single choke point that makes model churn invisible. Use budget nudges, not just hard caps. | https://venturebeat.com/ai/how-shopify-built-an-ai-stack-that-doesnt-care-which-models-survive/ (2026-06-24); https://shopify.engineering/introducing-roast |
| **Coinbase** | Agentic "paved road". An **immutable record per agent execution** covering data used, reasoning and approver. Hosted LangSmith as the single observability platform. The SOP is written before the agent. **Mux** is a multi-agent coding tool with a worktree, branch and terminal per agent, going through an **internal LLM Gateway** and MCP servers, with 600+ users. | Audit-grade run records. One sanctioned observability stack. | https://www.coinbase.com/blog/building-enterprise-AI-agents-at-Coinbase (Dec 2025; fetch failed, from search snippet, unverified); Mux: https://coinbase.com/blog/coding-had-a-concurrency-problem-how-mux-helped-solve-it (unverified) |
| **Uber** | uReview uses prompt-chained pluggable assistants (generate, filter, validate, dedup) and covers over 90% of about 65k weekly diffs. Internal "Lang Effect" wraps LangGraph (secondary). | Decompose into deterministic plus LLM stages, and filter aggressively. | https://www.uber.com/blog/ureview/ ; ZenML summary (unverified) |

**Cross-cutting lessons:** a central gateway with failover, budgets and attribution (Shopify, Coinbase, Stripe). A central MCP hub (Stripe Toolshed, Spotify Backstage-as-MCP). Isolated pre-warmed sandboxes plus snapshots for background work (Stripe, Ramp). Multiple trigger surfaces converging on one session (Ramp, Stripe, Amp). Immutable run records and traces (Coinbase, Spotify). Swappable agent and model behind an internal CLI (Spotify). Several teams forked or embedded an OSS harness (goose, OpenCode) rather than writing the loop from scratch. HAL can do that too, but the hybrid local-model requirement argues for owning the loop (see 04).

---

## 3. Client/server split for HAL

### 3.1 Options
| | Fat client (everything local, server = key vending) | **Thin control plane + local core (recommended)** | Thin client (loop runs server-side, CLI = renderer) |
|---|---|---|---|
| Local files, shell, member GPU | native | native | needs tunnel or sync (Amp, Codex cloud) |
| Budgets, policy, attribution | trust the client (bad) | **enforced at gateway** | enforced |
| Offline / guest-own-compute | yes | yes (local-only mode) | no |
| Background / scheduled jobs | no | same core in runner | yes |
| Cross-machine resume | no | via synced event log | yes |
| Ops burden | lowest | moderate | highest (sandboxes for every turn) |

### 3.2 Recommended split
- **`hal` (client binary)** contains the TUI plus the **HAL core** (agent loop, tool executors, local MCP stdio servers, Claude Code bridge driver, local JSONL session log), and also runs as `hal core --stdio` or `hal serve`. Following the Codex, OpenCode and goose lesson, the TUI talks to the core over the **same protocol** even in-process, so a remote core (runner, teammate's session, web viewer) is a transport swap. Consider **ACP** compatibility for editor integration (Zed and others use ACP; goose adopted it) (unverified for HAL fit).
- **`hald` (control plane)** contains the API (auth, IAM, policy, Commons, MCP catalog, jobs, webhooks, telemetry ingest, session sync), the **gateway** (Anthropic Messages and OpenAI-compatible, key brokering, budgets, routing, escalation) and **workers** (queue consumers, schedulers, sandbox dispatch).
- **`hal-runner` (sandbox host)** is the same `hal` binary in `runner` mode. It polls `hald` for work over outbound HTTPS (the CMA worker pattern), launches a container or microVM per job, and runs `hal core` inside with a session token. It never holds provider keys.
- **`hal-node` (GPU host agent)** is the same binary in `node` mode. It supervises **llama-swap**, reports health, VRAM and loaded models, and keeps an outbound WS tunnel to `hald` so member and guest GPUs behind NAT can serve.

### 3.3 Session storage
- **Event-sourced, append-only.** Use a typed event per item, modeled on Codex items and CMA `{domain}.{action}`: `user.message`, `assistant.delta`/`assistant.message`, `tool.call`/`tool.result`, `permission.request`/`permission.decision`, `model.route`/`model.escalated`, `commons.hit`/`commons.save`, `compaction`, `error`, `cost`. Projections (turn list, cost totals, status) are derived and rebuildable.
- **Local-first write path:** append to `~/.local/share/hal/sessions/<id>.jsonl` and fsync per turn, which is crash-safe and grep-able like Claude Code's JSONL. A background **sync** batches events to `POST /v1/sessions/{id}/events` with `(session_id, seq)` idempotency, mirroring the Agent SDK `SessionStore` dual-write. Failed batches are retried; unlike the SDK they aren't dropped, and the sync status shows in the status bar.
- **Server store:** Postgres `session_events(session_id, seq, ts, type, actor, payload jsonb, blob_ref)`, PK `(session_id, seq)`, partitioned monthly. Large tool outputs, images and files go to an object store (MinIO or S3, or the filesystem in MVP), with `blob_ref` pointing at them. **Postgres beats a JSONL bucket** for HAL because admins need cross-session queries (telemetry, audit, Commons extraction, budget reconciliation), and the volume is small: 10 teams at maybe 10⁶–10⁷ events per month (estimate).
- **Resume and attach across machines:** `hal resume <id>` pulls events after the last local `seq`, then replays. Live attach from a second client (web viewer or another terminal) subscribes to SSE `GET /v1/sessions/{id}/stream?after=seq`, backed by Postgres `LISTEN/NOTIFY` fan-out in MVP. Only one **writer lease** per session at a time (a row lock with TTL, like Ramp's Modal Dict locks); other clients are observers or must send steering events.
- **Offline / local-only (guests, air-gapped):** a `sync=off` policy keeps the JSONL local. Guests on their own compute with local models need no network at all. Data-residency policy can force `sync=metadata-only` (costs and counts, no payloads).

---

## 4. CLI language & TUI stack

### 4.1 What comparable CLIs use
| CLI | Language / runtime | TUI | Distribution | Notes | Source |
|---|---|---|---|---|---|
| **Claude Code** | TypeScript, **ships as a Bun executable** | Ink (React) (unverified for current renderer, see 04) | Native installer, single binary, npm | Anthropic acquired Bun (2025-12-02/03). Bun "directly drove" the native installer. | https://anthropic.com/news/anthropic-acquires-bun-as-claude-code-reaches-usd1b-milestone ; https://bun.sh/blog/bun-joins-anthropic |
| **Codex CLI** | **Rust** (rewritten from TS/Node, announced 2025-06) | Ratatui (unverified) | npm wrapper downloads native binary, plus brew | Reasons given: no Node 22+ dependency, native Linux sandboxing, performance and memory, wire protocol for extending in other languages | https://www.infoq.com/news/2025/06/codex-cli-rust-native-rewrite ; https://heise.de/-10425172 |
| **Gemini CLI** | TypeScript / Node | **Ink** (fork `@jrichman/ink`) | npm | `packages/cli` (UI) vs `packages/core` (headless), plus an A2A server | https://geminicli.com/docs/core/ ; DeepWiki (unverified) |
| **OpenCode** | TypeScript on **Bun** | **OpenTUI** (Zig core + TS bindings, React or Solid reconcilers) after a rewrite from Go/Bubble Tea | npm, brew, binary | Client/server: Hono server plus TUI client | https://github.com/sst/opentui ; Betterstack (unverified) |
| **Crush (Charm)** | **Go** | Bubble Tea v2 | brew, binaries | Agent and TUI on separate goroutines over a typed pubsub (secondary) | https://github.com/charmbracelet/crush (unverified details) |
| **Goose** | Rust core; **new TUI in TypeScript** over ACP | (TS, unspecified) | `npx @aaif/goose`, brew, Tauri desktop | Moving every client onto ACP | https://goose-docs.ai/blog/2026/04/08/goose-acp-and-new-tui |
| **Amp** | TypeScript (npm `@ampcode/cli`) | custom (unverified) | npm | Rebuilt client "Neo", 2026-05 | secondary (unverified) |

### 4.2 Scoring for HAL
| Criterion | **TS + Bun + Ink** | Rust + Ratatui | Go + Bubble Tea | Python + Textual |
|---|---|---|---|---|
| Official Anthropic client SDK | ✅ `@anthropic-ai/sdk` | ❌ none official (7 official: Py, TS, C#, Go, Java, PHP, Ruby) | ✅ `anthropic-sdk-go/v2` | ✅ |
| **Claude Agent SDK** (Claude Code bridge, subagents, hooks) | ✅ TS | ❌ | ❌ | ✅ Py |
| MCP SDK | ✅ Tier 1, reference | ✅ Tier 1 (`rmcp`, promoted 2026) | ✅ Tier 1 | ✅ Tier 1 |
| Startup (cold, measure yourself) | ~50–150 ms compiled (unverified) | ~5–30 ms (unverified) | ~10–40 ms (unverified) | ~300 ms–1 s+ (unverified) |
| Single binary | ✅ `bun build --compile` (about 50–100 MB) (unverified size) | ✅ cargo-dist | ✅ goreleaser | ⚠️ PyInstaller or Nuitka, fragile |
| Rich TUI (112-col screens, animation, mascot) | ✅ React components, but renderer perf needs care (see 04) | ✅ immediate-mode, fastest | ✅ Elm-style, polished | ✅ CSS-like, slower |
| Shared code with control plane / web viewer | ✅ one language, shared protocol types (zod) | ⚠️ | ⚠️ | ⚠️ (FastAPI) |
| Team skill (AI lab: Python-heavy, some TS) (assumption) | medium | low | low–medium | **high** |
| Proven at this exact job | Claude Code, Gemini CLI, OpenCode, Amp | Codex | Crush | (Aider, prompt_toolkit) |

Sources: SDK list https://platform.claude.com/docs/en/cli-sdks-libraries/overview (fetched 2026-12-01: Python 2.15, TS 1.15, Go 2.16, and so on). Agent SDK languages https://code.claude.com/docs/en/agent-sdk/hosting. MCP tiers https://modelcontextprotocol.io/community/sdk-tiers and https://blog.modelcontextprotocol.io/posts/ruby-sdk-tier-1/ (Tier 1 = TS, Python, C#, Go, Rust, Ruby per the Ruby post; verify the current page).

**Recommendation: TypeScript on Bun, compiled to a single binary, with Ink for the TUI.** The deciding factors are the Agent SDK (TS or Python only), the TS-first MCP SDK, Bun-compiled single-binary distribution proven by Claude Code, and one language across CLI, control plane and web viewer. Two hedges:
1. **Renderer.** Keep the render layer behind an interface so Ink can be swapped for OpenTUI or a custom diffing renderer if 112-col animated screens jank (see 04 for render perf).
2. **Python escape hatch.** Python-native researchers write skills, tools, hooks and MCP servers in Python as **subprocess plugins** over MCP or stdio JSON. They never need to touch the TS core.

Fallback if the team strongly prefers a compiled systems language: **Go + Bubble Tea**, which has an official Anthropic Go SDK, a Tier 1 MCP SDK, goreleaser and fast startup. The cost is losing the Agent SDK, so the Claude Code bridge would drive `claude -p --output-format stream-json` directly. Rust + Ratatui only makes sense if HAL implements its own OS-level sandboxing in-process (the Codex reason).

---

## 5. Control-plane stack

| Concern | Recommendation | Alternatives | Notes / sources |
|---|---|---|---|
| **API framework** | **Hono** (TS) on Bun or Node, with zod schemas shared with the CLI and OpenAPI generated | Fastify; Go (chi + sqlc); Python FastAPI if the team insists | Hono is what OpenCode's server uses (secondary, unverified) |
| **DB** | **PostgreSQL 16+** with **pgvector** as the *only* stateful store: IAM, sessions, Commons, jobs, telemetry rollups, auth. ORM or query builder: Drizzle or Kysely. | + ClickHouse later for raw telemetry if `llm_requests` grows past about 10⁸ rows | CMA self-hosted requires Postgres 16+ and the Claude apps gateway uses Postgres, so it's the common denominator. Commons retrieval design is in 06. |
| **Object store** | Local FS volume (MVP), then **MinIO**/S3 | Postgres large objects (no) | Session blobs, artifacts, uploads |
| **Job queue** | **pg-boss** (Node, Postgres-only, cron built in, transactional enqueue with ORMs since v12.17) or **Graphile Worker** (LISTEN/NOTIFY, very fast, cron via crontab) | **DBOS** (durable workflows checkpointed in Postgres, a library rather than a server) for multi-step jobs needing exactly-once steps. **Hatchet** (Postgres-backed, adds a UI and server). **Temporal** only if workflows become complex; it needs its own server, a DB and usually k8s. **River** if the control plane is Go. **Inngest** is SaaS-leaning. | https://encore.dev/articles/postgres-job-queue-skip-locked (2026-11-18); https://kvet.github.io/queuert/comparison/pg-boss/ ; https://www.pistack.xyz/posts/2026-11-03-postgres-job-queues-graphile-worker-pgmq-river-pgqueuer/ . Rule of thumb from those posts: "jobs with retries and a state machine" means River or Graphile; "messages" means pgmq. |
| **Scheduled jobs** | pg-boss `schedule()` or Graphile crontab writes `job_runs`. Jitter it and use a per-job concurrency key. | CMA scheduled deployments for Claude-only jobs | https://platform.claude.com/docs/en/managed-agents/overview |
| **Webhooks (inbound)** | `POST /hooks/{endpoint_id}`, verified with an HMAC secret per endpoint (Standard Webhooks spec), then enqueue. Idempotency on the `webhook-id` header. | | Standard Webhooks spec (unverified URL: standardwebhooks.com) |
| **Webhooks (outbound)** | Outbox table, then a worker with exponential retry, HMAC signing and a delivery log | Svix (self-host) | |
| **Auth / SSO** | **OIDC with Google Workspace** as the upstream IdP (restrict `hd` = lab domain for members). **HAL is its own OAuth authorization server for clients**, issuing short-lived access tokens (about 1 h) plus rotating refresh tokens. CLI login uses **auth-code + PKCE with a loopback redirect** when a browser is on the same machine and **device flow (RFC 8628)** over SSH or headless. Library: **Better Auth** (TS, device-authorization plugin, sessions revocable from the session list). | Dex or Keycloak or Zitadel as a separate IdP broker. Reuse the Claude apps gateway for the Claude Code path only. | https://better-auth.com/docs/plugins/device-authorization ; RFC 8628 https://rfc-editor.org/rfc/rfc8628 . The Claude apps gateway follows the same design (OIDC upstream, device flow, 1 h tokens, Postgres) https://code.claude.com/docs/en/claude-apps-gateway . Google's own device flow is limited to basic sign-in scopes, which is why you run device flow against HAL, not Google: https://developers.google.com/identity/gsi/web/guides/devices |
| **Guests** | Google or any OIDC account outside `hd`, or an emailed magic link, invited by a sponsor with an expiry. Role = Guest. Their own-compute backends are registered via `hal-node`. | | IAM detail in 07 |
| **Secrets / vault** | MVP: **SOPS + age** for deploy secrets in git. **App-level envelope encryption** (AES-GCM DEK per secret, KEK from file or env, later KMS) in Postgres for user API keys, MCP OAuth tokens and vault items. Injection follows the **credential-proxy pattern** (gateway or MCP proxy injects; core and sandbox never see raw secrets). v1+: **OpenBao** (MPL Vault fork) or **Infisical** (MIT core, needs Postgres + Redis, easiest UI). | HashiCorp Vault is BSL and heavy to operate | https://infisical.com/blog/openbao-alternatives (vendor-biased); https://www.anthropic.com/engineering/managed-agents (credential proxy) |
| **LLM gateway** | **Build `hal-gateway`** as a TS module in `hald`, or a separate process when hot. It **must forward `anthropic-beta`, `anthropic-version` and body fields untouched** so Claude Code works through it. | LiteLLM (feature-rich, but compromised on PyPI **2026-03-24** (1.82.7/1.82.8) and **2026-10-21** (1.107.0); Docker image users were reportedly unaffected in March). Bifrost (Go, fast; benchmarks are vendor-sourced). Claude apps gateway (Claude only, IdP-group policies, no local models). | https://code.claude.com/docs/en/llm-gateway (gateway requirements); https://infoq.com/news/2026/03/litellm-supply-chain-attack/ ; https://www.mend.io/blog/teampcp-supply-chain-series-part-2/ (Oct incident, secondary) |
| **Local model serving** | **Per GPU host: llama-swap** (one Go binary, OpenAI- *and Anthropic*-compatible endpoints, `ttl` auto-unload, `matrix` for concurrent models, API keys, Prometheus `/metrics` with GPU stats) fronting **vLLM** for throughput models and **llama.cpp** for GGUF and small models. Use vLLM sleep mode as the stop command for fast swap (unverified per setup). `hal-node` registers the host. The gateway routes `local/<model>` to the least-loaded host that has it loaded or a reservation. | SGLang instead of vLLM for heavy prefix-sharing agents (unverified). Ollama for guests' laptops. llmux (vLLM sleep/wake). Kubernetes plus vLLM production-stack when there are more than about 3 hosts. SLURM if the lab already runs it. | https://raw.githubusercontent.com/mostlygeek/llama-swap/main/README.md (fetched 2026-12-01). The Anthropic-compatible endpoint means the gateway can pass Messages-format through to local models. |
| **GPU scheduling** | MVP: a `gpu_reservations` table (team, host, GPU indices, window) plus llama-swap TTL. The gateway refuses or queues when the host is saturated. Training jobs and inference coexist via reservations. | k8s plus NVIDIA device plugin and Kueue (v2) | (design recommendation) |
| **Observability** | OTel SDK in client and server, sent to an **OTel Collector** in `hald`. Metrics go to Prometheus or VictoriaMetrics, traces to Tempo (or just Postgres spans in MVP), and logs to Loki. Grafana on top. Usage and cost are authoritative in Postgres `llm_requests`. Mirror Claude Code's OTel env so bridged Claude Code sessions export to the same collector. | Langfuse (self-host, Postgres + ClickHouse) for LLM traces; ClickHouse later | https://code.claude.com/docs/en/agent-sdk/hosting (OTel env); gateway OTLP pattern https://code.claude.com/docs/en/claude-apps-gateway |
| **Deployment** | **One VM** (e.g. 8 vCPU / 32 GB, separate from the GPU boxes), **Docker Compose**: `caddy` (TLS, internal CA or Let's Encrypt) → `hald-api`, `hald-gateway`, `hald-worker`, `postgres:16+pgvector`, `minio`, `otel-collector`, `grafana`. Nightly `pg_dump` plus WAL archiving (pgBackRest) to off-box storage. GPU hosts run `hal-node` + llama-swap as systemd units. | k8s (k3s) when you need runner autoscaling or more than ~3 GPU hosts. The Claude apps gateway also runs as a stateless Deployment. | Data residency: everything except Claude API calls stays on lab hardware. Pick the Anthropic upstream region per policy (07). |
| **Sandboxes (runner)** | Docker with gVisor (`runsc`) per job on a runner VM. Snapshot images rebuilt by cron, following Ramp's 30-min snapshots. Egress through a proxy with an allowlist. | Firecracker or Kata; E2B, Modal or Daytona (SaaS); CMA self-hosted sandboxes | https://code.claude.com/docs/en/agent-sdk/hosting (isolation options); https://modal.com/blog/how-ramp-built-a-full-context-background-coding-agent-on-modal |

---

## 6. Distribution & ops

- **Packaging:** `bun build --compile --target=bun-{linux-x64,linux-arm64,darwin-arm64,darwin-x64,windows-x64}` in CI produces per-OS binaries (cross-compiling targets per Bun docs; unverified, as the docs URL 404'd on fetch). Publish to: (1) **`hald` itself** at `GET /v1/client/releases/{channel}`, with the install script `curl -fsSL https://hal.<lab>/install | sh`; (2) a **Homebrew tap** (`brew install himalaya/tap/hal`); (3) optionally an **npm wrapper** with platform `optionalDependencies` (the Codex pattern). macOS: sign and notarize, or ship via brew to avoid Gatekeeper friction (unverified for Bun binaries).
- **Integrity:** sign release artifacts with minisign or cosign. The updater verifies signatures before an atomic rename. LiteLLM's PyPI incidents came from a poisoned CI action stealing publisher creds, so pin Actions by SHA and use OIDC trusted publishing.
- **Auto-update:** check at startup in the background, at most once per 6 h. Channels are `stable`/`beta`/`canary`. Org policy keys follow the Claude Code pattern: `requiredMinimumVersion` (refuse to start below it) and an `autoUpdates` lock. Download in the background and apply on next launch; never mid-session.
- **Protocol versioning:** semver the client↔core and client↔`hald` protocols separately. `hald` supports N-2 client minors. Old clients get a "please update" event rather than breakage. Codex's lesson: they "initially didn't treat the App Server as a stable API", and clients ship on different cadences. Pin the core binary version that runners use.
- **Config layering** (modeled on Claude Code: https://code.claude.com/docs/en/settings, fetched 2026-12-01), highest first:
  1. **Org managed policy** (delivered by `hald` at login, then refreshed hourly, cached locally. Members fail closed if unreachable at first start; Claude Code exits after about 10 s rather than start without policy).
  2. **Team policy** (also server-delivered; can only tighten or fill keys org leaves open).
  3. CLI flags / `--settings` for one session.
  4. Project local `.hal/settings.local.json`, which is gitignored and written by "always allow".
  5. Project shared `.hal/settings.json`, committed. Allow rules wait for workspace trust.
  6. User `~/.config/hal/settings.json`.

  Lists (permissions, MCP servers) **merge** across layers. A few **security-restrictive keys are honored from any layer**, following Claude Code's exception table: deny rules, block-outside-workdir, a lower max-effort or budget cap.
- **Plugin / extension model:** a plugin is a directory with `hal-plugin.json` declaring skills, slash commands, subagents, hooks (subprocess, JSON stdin/stdout) and MCP servers. Distribution: an **org catalog** in `hald` (signed and admin-approved, like Stripe Toolshed curation) plus git-URL plugins at user scope when policy allows. **No in-process JS plugins** in MVP (security, and it keeps the protocol the only seam). Compatibility goal: read Claude Code plugin, skills and CLAUDE.md formats so assets are portable between HAL and the bridge.
- **Crash reporting:** an uncaught-exception handler writes a redacted crash bundle (version, OS, last N events, stack) to `~/.local/state/hal/crash/` and uploads it to `POST /v1/client/crash` if policy allows. Use **GlitchTip** (Sentry-protocol compatible, lighter) if you want a UI (unverified ops weight).
- **Feature flags:** stored in Postgres and delivered inside the managed-policy bundle (`flags: {...}`), evaluated client-side by `{role, team, user, version}`. No SaaS flag service. Note that gateway-signed Claude Code sessions skip Anthropic's own flag fetch (https://code.claude.com/docs/en/claude-apps-gateway), so HAL features shouldn't depend on it.
- **Boot UX:** run the animated boot and mascot **concurrently** with token refresh, policy fetch, update check and local-model health probe. The animation hides latency, so cap it at that latency plus a minimum. Skip it under `--quiet`, non-TTY or `CI=1`.

---

## → HAL reference architecture

### Component diagram
```
                         Member laptop / workstation                                   Lab server VM (docker compose)
 ┌───────────────────────────────────────────────────────────┐        HTTPS          ┌──────────────────────────────────────────────────────────┐
 │  hal (single Bun binary)                                  │  (OIDC tokens, SSE)   │ caddy (TLS)                                              │
 │  ┌──────────────┐  HAL protocol   ┌─────────────────────┐ │ ───────────────────▶  │  ├─ hald-api  (Hono/TS)                                  │
 │  │ TUI (Ink)    │◀── JSON-RPC ───▶│ HAL core            │ │                       │  │   auth(OIDC/Google, PKCE, device) · IAM · policy     │
 │  │ boot/mascot  │   (in-proc or   │  agent loop, tools  │ │                       │  │   sessions sync+SSE · Commons API · MCP catalog       │
 │  │ 112-col views│    stdio)       │  local MCP (stdio)  │ │                       │  │   jobs/schedules · webhooks in/out · telemetry ingest │
 │  └──────────────┘                 │  CC bridge driver ──┼─┼──┐                    │  ├─ hald-gateway (Anthropic Msgs + OpenAI compat)       │
 │                                   │  session JSONL log  │ │  │ claude CLI         │  │   virtual keys · budgets · routing · escalation        │
 │                                   └───────┬─────────────┘ │  │ (ANTHROPIC_BASE_URL│  │   credential injection · usage ledger · OTLP          │
 │   optional local GPU: hal node ──▶ llama-swap→vLLM/llama.cpp  │  → hald-gateway)   │  ├─ hald-worker (pg-boss/Graphile; cron; outbox)        │
 └───────────────────────────────────────────┼───────────────┘  │                    │  ├─ mcp-proxy / tunnel broker (WS)                       │
                                             │ events batch     │                    │  ├─ postgres 16 + pgvector   ├─ minio (blobs)            │
                                             └──────────────────┴──────────────────▶ │  └─ otel-collector → prometheus/tempo/loki → grafana      │
                                                                                     └───────┬───────────────────────┬──────────────────────────┘
                                                                                             │ poll (outbound)       │ route local/* (WS tunnel/LAN)
                                         ┌───────────────────────────────────────┐          │                       ▼
                                         │ Runner VM(s): hal runner              │◀─────────┘     ┌───────────────────────────────────────────┐
                                         │  per-job container (gVisor)           │                │ GPU hosts: hal node + llama-swap          │
                                         │   └ hal core (session token only)     │                │   vLLM (big) · llama.cpp (GGUF) · ttl/matrix │
                                         │  egress proxy (allowlist)             │                └───────────────────────────────────────────┘
                                         └───────────────────────────────────────┘
        External: Anthropic API (per-team workspaces/keys held only by gateway) · optional Claude Managed Agents (Claude-only background) · MCP SaaS via proxy
```

### Recommended stack (with alternatives)
| Layer | Pick | Why | Alternative |
|---|---|---|---|
| CLI / core | TS, Bun `--compile`, Ink | Agent SDK + MCP TS + Claude Code precedent + one language | Go + Bubble Tea (no Agent SDK) |
| Client↔core protocol | JSON-RPC 2.0 over stdio/WS with thread/turn/item events | Codex, goose and OpenCode convergence; enables runners and web viewers | ACP directly (editor interop) |
| Control plane | Hono (TS) monolith `hald` with gateway as a module | Small team, shared types | Split gateway into a Go service if latency or CPU becomes hot |
| Store | Postgres 16 + pgvector (+ MinIO) | One backup and one ops story. Matches CMA and the apps gateway. | + ClickHouse for telemetry at scale |
| Jobs | pg-boss (or Graphile Worker); DBOS for durable multi-step | Transactional enqueue, no Redis | Hatchet; Temporal (heavy) |
| Auth | Better Auth + Google Workspace OIDC; PKCE loopback + RFC 8628 device | Fits CLI and SSH | Dex or Keycloak |
| Secrets | Envelope encryption in Postgres + SOPS/age, then OpenBao/Infisical | Minimal ops at the start | Vault |
| Local inference | llama-swap → vLLM / llama.cpp, per host | Single binary, Anthropic-compatible endpoint, TTL swap | Ollama (guests), k8s + vLLM stack |
| Sandboxes | Docker + gVisor on runner VM, snapshot images | Self-hosted, cheap | CMA self-hosted sandboxes, Modal, E2B |
| Telemetry | OTel → collector → Prom/Tempo/Loki/Grafana; cost ledger in PG | Standard; Claude Code exports OTel natively | Langfuse |
| Deploy | 1 VM + Compose + Caddy; systemd on GPU hosts | ~10 teams doesn't need k8s | k3s |

### Data model overview (Postgres)
```
IAM / org
  orgs(id, name, residency_region, settings)
  teams(id, org_id, name, parent_team_id, budget_id)
  users(id, org_id, email, google_sub, status, role)            -- role: guest|intern|researcher|engineer|admin
  team_members(team_id, user_id, team_role)
  guests(user_id, sponsor_user_id, expires_at, compute_policy)
  auth_sessions / device_codes / refresh_tokens(...)           -- Better Auth tables
  virtual_keys(id, owner_user_id|team_id, hash, scopes, model_allowlist, rpm, tpm, expires_at, revoked_at)
  provider_credentials(id, scope(org|team|user), provider, enc_dek, ciphertext, kek_id)   -- Claude keys, BYO keys
  policies(id, scope(org|team), version, doc jsonb, locked_keys text[])                 -- managed settings + flags
  budgets(id, scope, period, limit_usd, soft_pct, hard)  budget_ledger(budget_id, ts, delta_usd, request_id)
  audit_log(id, ts, actor, action, target, before, after, ip)   -- append-only
Sessions
  sessions(id, owner_id, team_id, title, origin(cli|runner|bridge|job), cwd_hash, model_default, status, writer_lease_until, visibility)
  session_events(session_id, seq, ts, type, actor, payload jsonb, blob_ref)   PK(session_id,seq), monthly partitions
  session_shares(session_id, principal, perm)
  blobs(id, sha256, size, mime, store_uri)
Gateway / models / telemetry
  model_routes(id, alias, backend(anthropic|local|byo), target, priority, policy jsonb)
  gpu_nodes(id, owner(team|user|guest), endpoint, tunnel_id, gpus jsonb, last_seen)
  model_deployments(node_id, model, engine(vllm|llamacpp), state, vram_mb)
  gpu_reservations(id, team_id, node_id, gpu_idx[], starts_at, ends_at)
  llm_requests(id, ts, user_id, team_id, session_id, route, model, in_tok, out_tok, cache_read, cache_write, cost_usd, latency_ms, status, escalated_from)  -- partitioned
  escalations(id, session_id, from_model, to_model, reason, approved_by, ts)
  client_installs(user_id, device_id, version, os, last_seen)   crash_reports(...)
Commons (retrieval design in 06)
  findings(id, team_id, author_id, title, body, kind, source_session_id, created_at, status)
  finding_embeddings(finding_id, model, embedding vector(N))    -- HNSW index
  finding_visibility(finding_id, scope(private|team|org|teams[]))   -- enforced with RLS
  finding_feedback(finding_id, user_id, vote, note)
MCP / skills / memory / vault
  mcp_servers(id, name, transport, url|cmd, catalog_status, owner_scope)   mcp_installs(server_id, principal, config)
  mcp_tunnels(id, server_id, node_id, state)
  skills(id, scope, name, version, bundle_blob)   plugins(id, version, manifest, signature)
  memories(...)  (see 06)
  vault_items(id, owner, name, enc_dek, ciphertext, allowed_tools[])
Jobs
  jobs(id, owner_id, team_id, kind(batch|background|scheduled), spec jsonb, sandbox_profile, budget_id)
  job_schedules(job_id, cron, tz, next_run_at, enabled)
  job_runs(id, job_id, session_id, state, started_at, ended_at, cost_usd, result_ref)
  webhook_endpoints(id, job_id, secret_enc)   webhook_deliveries_in(...)   outbox(id, topic, payload, attempts, next_at)
  pgboss.* / graphile_worker.*  (queue internals)
```

### Request flows
**(a) Normal turn (Claude-managed key)**
1. TUI → core: `turn/start{text}`. Core appends `user.message` to local JSONL.
2. Core builds the request and calls `hald-gateway /v1/messages` with the HAL access token (short-lived, via the `apiKeyHelper`-style refresh).
3. Gateway: authN, then policy (role/team model allowlist), then budget pre-check (reserve the estimate), then pick the provider credential (team workspace key) and inject it, then stream to Anthropic, passing the SSE stream through untouched.
4. Core streams deltas to the TUI. On `tool_use`, the core checks local permissions (policy + settings), asks the user if needed, executes locally, and appends `tool.call`/`tool.result`.
5. Gateway writes `llm_requests` and settles `budget_ledger`, then emits OTel. Core batches events to `POST /v1/sessions/{id}/events`.

**(b) Hybrid escalation local → Claude**
1. Route `auto` resolves to `local/<model>`. The gateway (or the core directly on localhost for guests or own-GPU) sends to llama-swap, which loads on demand.
2. The core detects an escalation trigger: tool-call parse failures more than N times, a self-reported low-confidence signal, context overflow, a task-class rule, or a user `/escalate` (heuristics in 05).
3. Core emits `permission.request{kind:"escalate", to:"claude-…", est_cost}`. Policy decides auto-allow, ask, or deny (e.g. Interns ask, Guests deny unless they have a BYO key).
4. On approval: `model.escalated` is appended and the gateway call carries `x-hal-escalated-from`. Prior context is replayed in Messages format (system + transcript, with cache breakpoints per 05). Budget is checked against the Claude budget. `escalations` row written.
5. A data-residency policy can block escalation for sessions tagged `local-only`. In that case the gateway rejects it with a typed error that the TUI renders (07 for errors).

**(c) Commons hit**
1. At turn start, or on a `commons.search` tool call, the core sends `POST /v1/commons/search{query, session_ctx}`.
2. `hald` embeds the query (local embedding model via llama-swap `/v1/embeddings`, so no data leaves the lab), then runs a pgvector ANN under **RLS** with the user's team scopes, plus a lexical query and a rerank (06).
3. It returns the top-k with provenance. The core injects them as a tool result or context block and emits `commons.hit{finding_ids}`, which the TUI shows as a Commons card (screen 17).
4. Feedback (used/vote) goes to `finding_feedback`. "Save to Commons" goes to `findings` with `status=pending` under team review policy, and a worker embeds it asynchronously.

**(d) Claude Code bridge**
1. `/bridge claude` or `hal cc …`: the core spawns `claude` via the **Agent SDK (TS)** with `cwd` set to the project, `env.ANTHROPIC_BASE_URL` pointed at `hald-gateway`, and `ANTHROPIC_AUTH_TOKEN` or `apiKeyHelper` set to `hal token --scope=bridge` (a short-lived virtual key tied to the session). HAL's managed policy maps onto Claude Code managed-settings keys (`availableModels`, permissions, `allowedProviders: ["customEndpoint"]`).
2. The gateway must forward `anthropic-beta`, `anthropic-version` and all body fields (https://code.claude.com/docs/en/llm-gateway). Usage is attributed to the HAL session.
3. The SDK message stream is mapped into HAL events (`bridge.*`) and rendered in HAL's TUI. Claude Code's own JSONL transcript is mirrored to HAL via a `SessionStore` adapter writing into `session_events` under a child session.
4. Claude Code OTel env points to `hald`'s collector. On shared runners, apply the multi-tenant isolation knobs (`settingSources: []`, a per-tenant `CLAUDE_CONFIG_DIR`, and so on).
5. Alternative for orgs already on Anthropic's stack: run the **Claude apps gateway** for the CC path only. Its limits are Claude-only, a separate sign-in, and IdP-group policies. HAL's own gateway is simpler to keep unified.

**(e) Scheduled job**
1. `hal job create --cron "0 6 * * 1" --spec job.yaml` produces `jobs` + `job_schedules` rows, after policy checks on role, budget and sandbox profile.
2. The worker's cron tick enqueues `job.run{job_id}` (pg-boss singleton key per job to avoid overlap), creates `job_runs` and a `sessions(origin=job)` row, and puts a work item on the runner queue.
3. `hal runner` (polling over outbound HTTPS) claims it, starts a gVisor container from the latest snapshot image, injects a **session-scoped token only**, and runs `hal core --headless --session <id>`. Model calls go through the gateway; MCP calls go through `mcp-proxy` with vault-injected creds.
4. Events stream to `session_events`. Members can `hal attach <session>` (SSE) to watch or steer.
5. On completion the runner uploads artifacts to MinIO, `job_runs.state=succeeded`, and an outbox row triggers outbound webhook, Slack or email delivery. Failures follow retry policy, and budget overrun triggers a circuit breaker ("Did you mean to spend this?" per Shopify).
6. Inbound webhook trigger: `POST /hooks/{id}` → HMAC verify → same path from step 2.

### Phased build order
**MVP (6–8 weeks, 1–2 engineers)**, target: interactive HAL for the whole lab with managed Claude and local models.
- `hal` binary with TUI (boot, home, working, permission, done screens), the HAL core with local tools, local JSONL sessions, and a settings stack (user, project, org-policy-cached).
- `hald`: Google OIDC login (PKCE + device), users/teams/roles, virtual keys, the gateway (Anthropic passthrough + `local/*` via llama-swap), a per-user/team budget ledger, `llm_requests`, an admin CLI (`hal admin …`) rather than a web UI.
- GPU hosts: llama-swap + `hal node` registration (LAN only).
- Session sync to Postgres (write-only mirror) and `hal resume` across machines.
- Release pipeline: bun compile, signed artifacts, an install script and update check.
- Compose deploy with backups and the OTel collector feeding Grafana.

**v1 (next ~2–3 months)**, target: the features that differentiate HAL.
- Hybrid escalation with permissioning, and the BYO API key vault.
- **Commons** (save, search, browse, RLS team scoping).
- Claude Code bridge (Agent SDK, SessionStore mirror, policy mapping).
- MCP manager: org catalog, installs, proxy with credential injection.
- Skills and plugins (catalog plus local).
- Guests: sponsor invites, expiry, own-compute via `hal node` WS tunnel, local-only sessions.
- Jobs: batch and scheduled with pg-boss, a runner with Docker + gVisor, inbound and outbound webhooks.
- Live attach (SSE), the writer lease, crash reports and feature flags in the policy bundle.

**v2 (as needed)**, target: scale and polish.
- Background agents with snapshot images (Ramp pattern) and Slack/GitHub triggers (Stripe pattern).
- Web viewer reusing protocol types, and multiplayer sessions.
- Browser and computer use in runner VMs (VNC + Chromium).
- MCP tunnels for private lab services.
- Durable multi-step workflows (DBOS) and GPU reservations UI. Optionally k3s for runner autoscaling and vLLM production-stack.
- ClickHouse for telemetry, OpenBao, data-residency enforcement per region, CMA as an optional Claude-only background backend, and ACP endpoint for editors.

### Key risks
- **Gateway compatibility drift with Claude Code.** New betas and fields can break the bridge. Mitigate with header and body pass-through by default plus a nightly CC-through-gateway smoke test. Anthropic notes that its gateway protocol compatibility isn't guaranteed indefinitely.
- **Ink render performance** at 112 columns with animation (see 04). Keep the renderer swappable.
- **Single-VM SPOF.** Accept it for MVP. Use WAL archiving and a documented restore. Local-only mode keeps members working during outages.
- **Supply chain** (npm, PyPI, Actions). Pin and lock everything, verify signatures, and avoid putting Python gateways in the key path.
