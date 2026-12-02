# 00 — HAL execution playbook

The synthesis of findings 01–11. It sets out what HAL is built on, the defaults for every subsystem, how the self-improving loop works, and the 8-week build order.
Each section points to the findings file that holds the evidence and sources. Written 2026-12-01.

---

## 0. Decisions already made (2026-12-01)

| Question | Decision | Consequence |
|---|---|---|
| Agent loop | **HAL owns a small loop** on the Messages API. Claude Code is an optional engine via a bridge | The same tools, cache layout, permissions and Commons apply to local models and Claude. HAL keeps up with model and API changes itself |
| Language | **Rust for both CLI and server** (Ratatui TUI, axum server) | No Agent SDK. The bridge drives the `claude` CLI (stream-json). The Anthropic client is HAL-owned (see 11). Codex-rs is the closest reference codebase |
| Admin surface | `hal admin …` verbs + **small web console** | Role matrix, sharing previews, audit, telemetry charts and the review queue go to the web. Recommend server-rendered HTML from axum (askama + htmx) so there's no second front-end stack |
| Billing | **API only, through HAL's gateway** | Per-team Anthropic workspaces. Members never hold Anthropic keys |
| Identity / infra | **No IdP, no k8s** | HAL ships its own accounts and device-code login, and acts as an OIDC issuer for Anthropic WIF. Single VM with docker compose |
| Team / time | 1–2 builders, ~8 weeks | Every MVP feature is a **thin slice**. See §10 for what is explicitly deferred |
| MVP scope | Core + Commons v0 + hybrid routing + guests + jobs/schedules + **self-improving loop** | Large for the capacity. The build order front-loads the core so any slip lands on the least critical items |

---

## 1. Corrections to the plan that the research forces

1. **"Forced tool use" can't be a toggle.** `tool_choice: any/tool` returns 400 on Opus 5.5, Sonnet 5.5 and Fable 5.x. Emulate it instead: `auto` + `strict` + a prompt that names the tool, check the reply, retry once, and fall back to `output_config.format`. Local models use grammar-forced `tool_choice=required`. (03 §0.1)
2. **"Issue a Claude key per member" can't be literal.** The Admin API cannot create keys. Members get **HAL virtual tokens**, and only the gateway holds Anthropic credentials. (07 §0.1)
3. **Approval prompts aren't the safety layer.** Users approve 93–97% of call prompts. The **sandbox plus an egress proxy** is the boundary. Prompts are reserved for boundary crossings, and the **plan is the approval unit**. (01 rule 7, 10 §A3)
4. **Admin screens 12, 14, 32 and 36–39 move to the web console.** Screen 23 merges into the working view. The boot animation runs on first launch per version only, can be skipped, and accepts input from frame 0. (10 §H)
5. **Don't split "chat" from "agent".** Anthropic merged Cowork back into Claude after 8 months. Use one entry point that visibly escalates into a long task. (02 lesson 26)
6. **Allowlisted domains are capabilities.** Cowork lost files through an allowlisted `api.anthropic.com` used with an attacker's key. HAL's egress proxy injects HAL's credential and strips any credential the client supplies, on *every* path. (02 lesson 4, 07 §E)
7. **Add what the plan lacks:**
   - filesystem snapshots / `/rewind` (both Cowork `rm -rf` incidents bypassed tool-level guards)
   - verification gates before "done"
   - an egress proxy
   - remote parallel runners (the biggest adoption driver at Ramp and Stripe; covered by jobs)
   - a written threat model for the sealed Safety team

   (02 §8, 09 §7.5)
8. **No LiteLLM, Portkey or other third-party gateway in the key path.** LiteLLM's PyPI package was compromised twice in 2026, and Portkey was acquired. A Rust gateway inside `hald` is the plan anyway. (07 §6, 08)

---

## 2. Architecture

```
 Member machine                                         Lab VM (docker compose)
 ┌───────────────────────────────────────┐   HTTPS    ┌────────────────────────────────────────────┐
 │ hal (single Rust binary)              │──────────▶ │ caddy (TLS)                                │
 │  hal-tui (Ratatui) ⇄ hal-core         │  tokens,   │ hald (axum)                                │
 │   core: loop · tools · policy ·       │  SSE       │  ├ auth: accounts, passkeys, device code,  │
 │         sandbox · MCP client ·        │            │  │       OIDC issuer (JWKS) for WIF         │
 │         session JSONL log             │            │  ├ gateway: Anthropic passthrough + local/* │
 │   bridge: drives `claude` CLI         │            │  │   budgets · routing · usage ledger       │
 │  optional: hal node → llama-swap      │            │  ├ commons API · MCP catalog · policy       │
 └──────────────┬────────────────────────┘            │  ├ jobs/cron/outbox · review queue · dreams │
                │ session events (batched)            │  └ web console (askama + htmx)              │
                └───────────────────────────────────▶ │ postgres 16 + pgvector · TEI (bge-m3,       │
                                                      │ reranker) · otel-collector → grafana        │
 Runner VM: hal runner → per-job gVisor container     └───────────────┬────────────────────────────┘
   (hal core --headless, session token only,                         │ per-team workspaces (WIF tokens)
    egress via HAL proxy)                                            ▼
 GPU hosts: hal node + llama-swap → vLLM / llama.cpp             Anthropic API
```

**Principles** (04 §6, 08):
- **A headless core behind a typed protocol** (JSON-RPC thread/turn/item events, Codex app-server shape). The TUI, runners, web viewer and bridge are all clients of it.
- **The session is an append-only event log.** Locally it's JSONL; it is mirrored to `session_events` in Postgres. This gives resume, fork, rewind and audit. The harness itself is stateless.
- **Interactive turns run on the member's machine. Jobs run the same core on runners.** Runners poll `hald` outbound only.
- **Credentials never enter a sandbox or a prompt.** Use session-scoped tokens and proxy injection.

---

## 3. Agent loop and execution — defaults

Sources: 01 rules 1–2, 13–19; 04 §6.2–6.5; 05 P1–P3.

**Turn loop** (04 §6.2 pseudocode is the reference):
- `log.append(user)` → build context (frozen prefix, appended deltas) → compact if over threshold → model call → journal the response.
- If there are no tools: the stop-hook checklist (tests run? claims verified?) runs, then done.
- If there are tools: partition by `read_only`. Read-only calls run concurrently (pool of 8); writes run serially in emitted order.
- Policy decides each call: rules → sandbox auto-allow → classifier → human.
- Execute, and journal every result.
- Loop detector: same call and args 3×, or more than N edits to one file, triggers a nudge or a question to the user.
- Drain the steering queue at turn boundaries.

**State machine:**

```
IDLE → PREPARING → STREAMING → (no tools → VERIFYING → DONE)
                             → (tools → GATING → [AWAITING_APPROVAL] → EXECUTING → RECORDING → PREPARING)
```

- `AWAITING_APPROVAL` is persisted, so the process can exit and resume later.
- Esc interrupts and keeps partial work.

**Sherpas (subagents):**
- The default sherpa is **read-only** and returns a summary of at most 2K tokens; its full transcript goes to disk.
- **One writer per worktree.**
- Concurrency 4–8, depth 2. The budget is shared across the tree.
- A clean-context **verifier sherpa** reviews the diff against the plan before "done".
- Background sherpas can't prompt; their prompts surface in the parent, tagged with the sherpa's name.
- Use subagents for parallelism and isolation, not for smarter answers. Multi-agent costs about 15× the tokens (01 rule 16).

**Long tasks:**
- State lives outside context: `.hal/NOTES.md`, a todo list re-injected at the tail, git commit per unit of work, a JSON feature list where the agent may only flip `passes` (01 rule 18).
- Bootstrap the environment at session start: cwd tree, toolchains, git status.

**Edits:**
- Absolute paths and unique-match `str_replace`. `create` fails if the file exists.
- A staleness check before overwriting.
- A fuzzy-match cascade only for recovery.

---

## 4. Tool calling — defaults

The full 38-point spec is in 03 "→ HAL tool-calling spec". The essentials:

- **One `ToolSpec` registry**, rendered per provider. Its fields:
  - `effects: read|write|destructive|external`
  - `idempotent`, `parallel_safe`
  - `max_result_tokens`, `timeout_ms`
  - `trust`, `source`
- **Always-loaded core of 8 tools or fewer:** bash, read/edit/grep/glob, web_search, web_fetch, memory, `tool_search`, and up to 3 org tools.
  - Everything else (all MCP tools) uses `defer_loading` behind tool search.
  - Local models get at most 10–15 live tools.
- **Freeze `tools[]` per session.** Sort it deterministically and never edit it mid-session. Keep `tool_choice` and `disable_parallel_tool_use` constant too (both bust the cache).
- **All `tool_result`s go in one user message, before any text.** Splitting them teaches Claude to stop calling tools in parallel.
- **Result envelope:** HAL's JSON/shell-header format with `summary`, `page`, `truncated → artifact handle`, `provenance.untrusted`. Errors are actionable and carry `code`, `retryable`, `hint` and `example`. (03 envelope)
- **Truncation caps:**
  - 8K tokens inline per tool; overflow goes to `.hal/out/<id>` as head + tail + path.
  - Shell output: 4K tokens, failures first.
  - grep: 50 matches.
  - file reads: 400-line ranges.
  - `response_format: concise` by default.

  (05 P4)
- **Programmatic tool calling / code mode** for bulk, idempotent data tools: Claude's `allowed_callers` on Claude, and a HAL sandbox with RPC bindings for local models.
- **MCP:**
  - Pin version and hash, diff tool descriptions on every load and **block changed tools until re-approved** (rug-pull guard).
  - Namespace as `<alias>__<tool>`; treat unannotated tools as write.
  - Target MCP 2026-07-28 (stateless, `server/discover`, MRTR) with a fallback to the 2025-11-25 `initialize`.
- **Validation:** wait for `content_block_stop`, parse strictly and validate against the full schema before executing. On a local model, 2 consecutive validation failures count as an escalation trigger.

---

## 5. Performance, caching, cost — defaults

Sources: 05 P1–P8.

**Prompt layout:**

| Segment | Contents | Cache |
|---|---|---|
| S0 | tools | — |
| S1 | core system prompt: no dates, names, budgets or flags | 1h breakpoint |
| S2 | project context (repo map, conventions, playbook) | 1h breakpoint |
| S3 | append-only transcript | automatic 5m |
| S4 | volatile tail: date, git status, budget, mode, as mid-conversation system messages | none |

Rules:
- One model per lane; never switch models mid-lane.
- Subagent and summary calls copy the parent prefix bytes verbatim.
- **CI test:** the second identical request must show `cache_read_input_tokens > 0`.

**Idle keep-alive:** while the terminal is focused, send a `max_tokens:0` ping about 4m30s after the last request, for up to 20 minutes. Stop when the member's budget is under 10%.

**Compaction:**
- Keep the working set at **100K tokens or less** (Haiku: 90K, because of its price step at 100K).
- Start background server-side compaction at **70K**, keeping the last 3 turns. Compact synchronously at 100K.
- Use custom instructions that preserve the goal, decisions, files touched, open bugs, what worked and failed, and user preferences.

**Model and effort defaults:**

| Task | Model | Effort |
|---|---|---|
| Main coding lane | `claude-opus-5-5` | medium; re-run failures at high |
| Chat / Q&A | Sonnet 5.5 or local | — |
| Search sherpas | Haiku 5.5 | — |
| Classification / routing | local first, then Haiku | — |
| Explicit "hardest problem" | Fable 5.2 | — |
| Nightly / bulk | Batch (50% off) or local | — |

Always set effort explicitly; defaults differ by model.

**Budget algorithm** (05 P7):
- Before each request, reserve the cost estimate's upper bound and check it against the month, day and task caps (pause and ask rather than kill). Settle on `message_delta` usage.
- The Anthropic workspace spend limit is set at 1.1× HAL's cap as a backstop.
- Nightly reconciliation against the Usage & Cost API.
- `enforced_spend_limit_reached` → stop, no retry.

**Metrics** (OTel `gen_ai.*` + `hal.*`):
- cache hit rate ≥ 80% (alert below 70%)
- $/solved task
- tool-result share of tokens < 60%
- TTFT p90
- escalation rate and acceptance
- refusal and `max_tokens` stop rates

---

## 6. Hybrid routing local ↔ Claude — MVP version

Sources: 05 P5; 04 §6.4.6; 09 §7.5.5.

The research warns that routing without evals quietly lowers quality. So the MVP ships **deterministic, visible routing**, and the self-improving loop (§8) is what earns local models more work over time.

1. **Task classes:**

   | Class | Examples | Default |
   |---|---|---|
   | `trivial` | commit message, explain a snippet, grep summary, format, title | local |
   | `routine` | scoped multi-step work | Claude in MVP; local once its class pass rate is ≥ 80% (§8) |
   | `hard` | multi-file refactors, unknown failures, security work | always Claude |
   | `bulk` | indexing, docs, evals | local or Claude Batch |

2. **Local models first take sherpa and side roles:** compaction drafts, classification pre-filter, search summarization, titles, Commons judge pre-screen. **The primary writer is the strongest model.** A weak primary caps quality even with a smart advisor.
3. **Escalation triggers** (local → propose Claude):
   - 2 malformed tool calls
   - the same failing test twice
   - a loop (same call ×3)
   - the context need exceeds the local window
   - the user types `/claude`
4. **The escalation prompt shows:**
   - the reason
   - the target model and effort
   - an estimated $ (from `count_tokens` on the handoff)
   - **what data leaves the machine**
   - the remaining budget

   Options: once / this session / never for this repo. Guests without their own key can't escalate.
5. **Handoff:** a fresh Claude lane gets S0–S2 plus a compact brief (goal, findings, failed attempts, file references), not the raw local transcript. Once escalated, a task stays sticky on Claude until it's done.
6. **Local serving:** llama-swap in front of vLLM (big models) or llama.cpp (GGUF) on each GPU host.
   - Native chat-template tool parsers.
   - XGrammar or grammar constraints **on the tool-call span only**.
   - No KV-cache quantization below q8.

   (03 §4.3)
7. Log every routing decision (`hal.lane`, `hal.escalation_reason`, outcome). This is the training signal for §8.

---

## 7. Commons v0 — MVP version

Sources: 06 §5; 08 flow (c).

**The MVP ships:**
- **Schema:**
  - `findings`: partitioned per team, with `context_hash`, trust tier, `tainted`, freshness class and provenance
  - `finding_sources`
  - `finding_feedback`
  - `commons_events`: append-only, hash-chained
  - `review_queue`
- **Row-level security is forced on day 1.** `SET LOCAL app.user_id` is set by auth middleware, never by the model. CI runs negative tests that try cross-team reads.
- **Tools:** `commons_search(query)` → candidates with trust, freshness and provenance; `commons_get(id)`; `commons_save(draft)`, which needs **user confirmation showing the full body**.
- **Retrieval:**
  1. exact `context_hash`
  2. hybrid search: pgvector HNSW with iterative scan, plus FTS in English and Nepali, plus trigram, fused with RRF k=60
  3. `bge-reranker-v2-m3` rerank
  4. Haiku equivalence judge on the top 3
  5. freshness and dependency check (git blob SHAs, dataset version, model id)
  6. decide **REUSE / VERIFY / MISS**
- **0-token REUSE needs all 9 rules in 06 §5.4.** Mainly: an exact or judge-confirmed match, active, not expired, trust ≥ t2, not tainted, dependencies still valid, no negative feedback, and a direct-team ACL path. **Everything else is VERIFY**: injected as quoted data, which the model must check and cite.
- **Embeddings:** bge-m3 self-hosted (TEI), with romanized Nepali → Devanagari transliteration as an extra query variant. Build the 100-query Nepali/English/romanized retrieval eval before trusting any embedding choice.
- **Cross-team sharing:** default deny, with explicit expiring grants approved by a curator. Taint stops findings from going org-wide.
- **Sealed Safety team:** the schema and connection routing support a **separate database** from day 1. Onboard the team only after a red-team of the seal (embeddings, logs, caches, admin views).

**Deferred to v1:**
- automatic capture proposals
- the event-driven invalidation fan-out across the finding DAG
- learned per-entry thresholds
- the rich browse UI on the web

---

## 8. The self-improving loop (MVP scope)

Research: agents get better from **curated, verified, small deltas**.
- Human-curated skills: +16pp. Self-generated skills: about −1pp.
- ACE: delta updates beat full rewrites.
- Concurrent writers to one shared table kept only 41 of 57 facts.
- Memory poisoning succeeds at very high rates (MINJA 98%; EvoBreak combines individually harmless memories into a bypass).

Sources: 06 §2–4, §5.7; 01 rules 20–22, 25.

**The rule: HAL proposes improvements automatically, and promotes them only with evidence plus human approval.** Nothing auto-mutates shared state.

```
   signals (every session/job)                  nightly per-team "dream" job (Batch API, 50% off)
 ┌──────────────────────────────┐              ┌──────────────────────────────────────────────┐
 │ outcomes: tests/rubric pass, │              │ inputs: untainted transcripts + team Commons │
 │   verifier verdict, reverts  │──events──▶   │ outputs (proposals only → review_queue):     │
 │ Commons: hit/verify/miss,    │  Postgres    │  • Commons merges / contradictions / stale   │
 │   feedback correct/wrong     │              │  • playbook deltas (ACE-style bullets)       │
 │ routing: lane, escalation,   │              │  • skill candidates (workflow seen 3+ times) │
 │   local pass/fail per class  │              │  • "save this as a finding?" drafts          │
 │ tools: invalid-args, errors, │              │ no tools except read-only Commons + queue    │
 │   approvals/denials          │              └───────────────────┬──────────────────────────┘
 └──────────────────────────────┘                                  ▼
                                               human curator (web console review queue)
                                                                   ▼
                    promote with evidence: rubric/re-run → trust t2/t3 · skill → 3–5 task eval
                    · playbook line → eval suite pass^k ≥ baseline · versioned, pinned, revertible
```

Concrete loops in the MVP:

1. **Commons trust ladder.** Save as t0 → automatic verification (re-run script or rubric grader in a separate context) → t2 → eligible for 0-token reuse. A `wrong` or `unsafe` feedback quarantines the finding. Reuse error is spot-audited by recomputing about 2% of REUSE hits.
2. **Routing self-tuning.** A per-class local pass rate computed from outcomes. When a class holds ≥ 80% over at least 30 tasks, HAL *proposes* moving it to local-first; an admin accepts in the console. Rolled back automatically if the rate drops below 70%.
3. **Retrieval tuning.** Every search logs its candidates, decision and later feedback. A weekly job reports judge precision and recall and proposes threshold or weight changes, gated by the 100-query retrieval eval.
4. **Team playbook (S2 cache segment).** Accepted deltas are appended to the team's playbook: 200 lines or fewer, versioned, and changed only *between* sessions so the cache holds. Each change must keep the eval suite at or above baseline.
5. **Skills.** Repeated workflows become skill candidates. A human writes or edits the `SKILL.md`, it passes a 3–5 task eval, and it ships pinned by commit.
6. **Harness evals.** Every change to prompts, tools, thresholds or models runs the eval suite (§9) and must not regress pass^k.

**Defenses** (06 §5.6):
- Dream jobs never read tainted sessions and never cross teams; sealed teams dream inside their sealed DB.
- Proposals show *which* sessions they were derived from.
- Write-time scanning for injected instructions, URLs and markdown images, and invisible or bidi Unicode.
- A daily save rate limit.
- Anomaly alerts for findings that match many popular queries but whose body diverges.

---

## 9. Security, IAM, reliability, evals — defaults

Sources: 07 spec §A–J; 02 lessons; 01 rules 3–7.

**Identity (no existing IdP):**
- **Run Rauthy** (Rust, Apache-2.0, Postgres backend) next to `hald` as the lab's OIDC provider: passkeys, the device-code flow and invites. Kanidm doesn't fit, because its device flow is unfinished (11 §8). The fallback is embedding accounts in `hald` with webauthn-rs, plus password and TOTP.
- The CLI logs in with the device-code flow (RFC 8628) or a browser PKCE loopback.
- HAL session JWTs last 1h, refreshable up to 12h. Guests get 8h with no refresh, plus an account expiry.
- `hald` publishes JWKS, so it is the **OIDC issuer for Anthropic WIF**. It exchanges for workspace-scoped `sk-ant-oat01` tokens (1h).
- MVP fallback: one service-account key per team workspace, encrypted in Postgres and IP-allowlisted.
- Crates: see 11.

**Authorization:**
- Roles: Guest < Intern < Researcher < Engineer < Admin, crossed with team membership. The role × resource matrix is in 07 §B; the budget defaults there are placeholders.
- The policy engine is **Cedar** (`cedar-policy` is a native Rust crate). Decision points: the gateway, the tool proxy, and the client pre-tool hook (defense in depth only).
- Access requests produce time-boxed Cedar grants (7 days by default).
- Precedence: org → team → member → session. The most restrictive setting wins.

**Sandbox tiers:**

| Tier | Where | Mechanism |
|---|---|---|
| T0 | Member laptop | bubblewrap / landlock + seccomp + netns + host egress proxy. Deny reads of `~/.ssh`, `~/.aws`, `~/.config/gh` |
| T1 | Runner jobs | a gVisor container per job |
| T2 | Guest-on-lab-compute, browser / computer use (v1+) | microVM |

Permissions:
- **Gate by capability class** (`write:fs`, `net:egress`, `read:secret`), never by tool name.
- Snapshot granted folders before write tasks (overlay or btrfs) so `/rewind` covers deletes.

**Guest auto mode:**
- The safety floor is **deterministic and server-side**: no lab secrets or network on guest machines, a mandatory sandbox, and an egress allowlist bound to the session token.
- The classifier is an extra layer only. Anthropic's auto mode misses 17% of overeager actions.
- 3 consecutive or 20 total denials **end** the session.

**Injection defenses:**
- Taint the session when untrusted content enters. Mark untrusted content `untrusted:true` inside `tool_result`, and never promote it.
- Cedar **trifecta breaker**: once a session has seen both untrusted and private data, external-send actions need human confirmation.
- Further controls per tool class are in 07 §F.

**Retries** (07 §G):

| Response | Action |
|---|---|
| Refusal (HTTP 200 + `stop_reason:"refusal"`) | Fall back to the next model, never the same one |
| Spend-cap 429, or 400 from your own spend limit | Stop |
| 429 | Honour `retry-after` |
| 529 | Full-jitter backoff; switch model after 2 in a row |
| Stream breaks mid-response | Retry the whole turn (the SDK doesn't); never re-execute journaled tools |

Circuit breaker per model, plus a retry budget of 10% of calls.

**Telemetry:**
- OTel spans: session → agent → chat / execute_tool, with policy, approval and egress events.
- Metadata-only export by default. Transcripts live only in the session-viewer store (team ACL, 30-day retention).

**Evals from week 1:**
- policy matrix (Cedar unit tests)
- chaos via a fault-injecting mock upstream (**zero duplicate tool executions**)
- injection suite (AgentDojo-style on HAL tools; **zero exfiltration to non-allowlisted hosts**)
- 20–50 lab capability tasks with pass^5
- governance flows

Don't trust SWE-bench Verified or Pro numbers; both are documented as contaminated or broken. (07 §I)

---

## 10. Claude Code bridge (Rust)

Sources: 04 §4, §6.7; 08 flow (d); 11.

- **Spawn `claude` headless** with stream-json input and output, one process per HAL thread. Parse `system/init` capabilities to detect features, and treat `result` as per-turn.
- **Route through HAL:**
  - `ANTHROPIC_BASE_URL` → `hald` gateway; auth via `apiKeyHelper` → `hal token --scope=bridge`.
  - The gateway forwards `anthropic-beta`, `anthropic-version` and the body untouched.
  - A nightly smoke test runs Claude Code through the gateway, because Claude Code betas can break passthrough.
- **Approvals:** `--permission-prompt-tool` points at an approval tool served by HAL's MCP server (rmcp). HAL's policy engine decides, and the human relay is the TUI.
- **Isolation:**
  - `--bare` plus explicit `--settings`, `--mcp-config` and `--agents`, so repo-provided hooks and MCP servers don't run silently.
  - A per-job `CLAUDE_CONFIG_DIR`.
  - A HAL-managed worktree.
- **Limits:** `--max-budget-usd` and `--max-turns`, mapped from HAL quotas.
- **Mirror the stream** into HAL's session events as a child session. Badge it "mirrored: Claude Code" and show which side owns permissions.

---

## 11. UX defaults

The full spec is in 10 "→ HAL UX spec".

**Interaction:**
- The input is always live; Enter while busy **queues** the message.
- Esc interrupts without losing anything; Esc Esc opens rewind.
- Shift+Tab cycles autonomy: Ask → Accept-edits → Plan → Auto, capped by admin policy.
- `Ctrl+O` opens detail. Keybindings match Claude Code, so habits carry over to the bridge.

**Permission prompts:**
- Show the literal command or diff, plus where, effects, undo and why.
- The grant scope is the exact pattern being allowed.
- Severe actions require typing the target name.
- An escalation prompt shows **what data leaves the machine**.

**Layout:**
- 80 columns is the functional floor.
- 112+ adds a right rail of 30 columns or fewer (plan, sherpas, meters).
- 160+ adds a diff or preview column.
- Classic scrollback mode (`--no-fullscreen`) stays available.

**Motion:**
- One animated region at most, at 10 fps or less.
- The yeti appears only in the rail and only while working or at the summit.
- Motion turns off for reduced-motion, screen-reader, CI and dumb terminals.
- Graphics fall back through tiers: kitty/sixel → half-block → ASCII.

**Brand vs plain:** the brand lives at the edges. Errors, prompts and admin flows are plain text.

**Nepali text:** Devanagari stays out of fixed-width cells and goes only in flowing text, because complex-script shaping breaks in terminals.

---

## 12. Build order — 8 weeks, 1–2 builders

Each week ends with something runnable and an eval gate. **Bold** marks the MVP slice of each requested feature.

| Week | Build | Exit check |
|---|---|---|
| 1 | Cargo workspace (11). `hal-proto` events. Anthropic streaming client + OpenAI-compatible client behind one `Provider` trait. Core loop with bash/read/edit/grep/glob. JSONL session log. Minimal Ratatui (transcript, input, status line). Eval harness skeleton with 10 lab tasks | Fixes a real bug in a lab repo end to end; second request shows cache reads |
| 2 | Policy rules + approval prompt (§11). T0 sandbox + egress proxy. Tool envelope, truncation and artifacts. Parallel read-only calls. Server-side compaction at 70K/100K. Interrupt, queue, `/rewind` via snapshots. Sherpas: read-only + verifier | Chaos and injection mini-suites pass; prompts per session counted |
| 3 | `hald`: accounts, passkeys, device-code login, roles/teams, Cedar. Virtual tokens. **Gateway** (Anthropic passthrough, budget reserve/settle, usage ledger, team workspaces). `hal admin` verbs. Session sync to Postgres. OTel → Grafana | Policy matrix tests at 100%; a member hits the budget cap and gets a graceful pause |
| 4 | **Hybrid routing**: `hal node` + llama-swap registration, `local/*` routes, task classes, deterministic escalation triggers + escalation prompt, routing event logging. **Guests**: invite + expiry, own-key-stays-local, own-compute local-only sessions, sandbox required | A local model handles trivial tasks and escalates on 2 parse failures; a guest can't reach lab resources |
| 5 | **Commons v0**: schema + RLS, TEI (bge-m3 + reranker), save/search/get tools, the exact → hybrid → judge → freshness pipeline, REUSE/VERIFY/MISS, hit and save cards in the TUI | Negative cross-team tests pass; 100-query retrieval eval baseline recorded |
| 6 | **Jobs & schedules**: Postgres queue + cron, runner VM with a gVisor container per job, headless core, prompts=none, budget caps, outbox notifications, `hal attach`. MCP client (rmcp) + org catalog + defer_loading/tool search + pinning | A nightly eval job runs unattended and reports; a changed MCP tool description is blocked |
| 7 | Claude Code bridge (§10). **Self-improving loop v0**: outcome and feedback events, nightly dream job on Batch → review queue, routing pass-rate stats, Commons verify → t2. Web console (askama + htmx): users, teams, roles, budgets, review queue, grants | A dream proposal is accepted in the console and appears in the next session's playbook; the bridge runs through the gateway |
| 8 | Hardening: full eval suite in CI, cache-hit and budget dashboards, `cargo-dist` installers + self-update, docs, champion dogfood (Phase 0 of 09 §7.7) | 10 champions using it daily; no seal or guest incidents |

**Explicitly deferred to v1 and later:**
- browser and computer use
- MCP tunnels
- advisor tool
- Managed Agents backend
- data residency enforcement
- a full vault (MVP: encrypted rows)
- Slack entry point
- multiplayer and the web session viewer
- yeti sprite tiers beyond half-block
- automatic Commons capture
- invalidation fan-out across the finding DAG
- Safety team onboarding (after the seal red-team)
- research pack: Slurm, W&B

**If the schedule slips,** it lands on the week-7 web console (keep CLI verbs only) and the week-6 MCP catalog (manual config). The core (weeks 1–3) and the four MVP features keep their slices.

---

## 13. Open items to validate

- **The Rust ecosystem picks in 11:** whether an Anthropic Rust SDK exists or a hand-rolled client is needed, rmcp's MCP spec version, and which Codex-rs crates can be reused.
- **Embedding choice for Nepali:** run the 100-query eval (06 §5.8).
- **Policy, not tech:**
  - Can Safety sessions read non-sealed Commons?
  - What are the guest data-sharing terms?
- **Budget numbers:** 07 §B is a placeholder. Set them from 2 weeks of dogfood spend.
- **Unverified items the agents flagged.** Re-check before relying on them:
  - 02: scheduled-tasks date, Files-API fix status
  - 04 §7: Cursor, Manus, Amp internals; Terminal-Bench leaderboard
  - 07: OWASP list details, the circuit-breaker thresholds (design defaults)
  - 08: Bun details, now moot after choosing Rust

---

## 14. Rust stack decisions (from 11, 2026-12-01)

| Need | Pick | Notes |
|---|---|---|
| Claude client | **Own client** on reqwest + SSE | There's no official Rust SDK, and the community crates lag API `2026-10-21`. Built: `hal-providers::anthropic`. |
| Local models | OpenAI-compatible client (built) | llama.cpp, vLLM and llama-swap also serve Anthropic `/v1/messages`, so a single wire format is possible later |
| MCP | `rmcp =3.12.0` (official), pinned exactly | Supports spec 2026-07-28 and 2025-11-25. For the Claude Code permission tool, return plain text, not `structuredContent` |
| TUI | ratatui 0.30 + crossterm 0.29 (built) | Study `codex-rs/tui`; expect crossterm input edge cases |
| Sandbox | bwrap (built) → + seccompiler + landlock + egress proxy | gVisor `runsc` for runner containers |
| Server | axum 0.8 + sqlx 0.9 + pgvector 0.4; own `SKIP LOCKED` queue + croner | OTel 0.33 (traces still beta) |
| Auth | Rauthy, with `hald` as an OIDC relying party | `hald` signs ES256 assertions for Anthropic WIF (inline JWKS) |
| Embeddings | TEI 1.10: bge-m3 + bge-reranker-v2-m3 | |
| Distribution | dist 0.34 (shell installer, Homebrew) + self_update + minisign | |
| Codex-rs | Reference only; vendor small pieces with attribution (Apache-2.0) | Not published on crates.io; changes daily |

## 15. Build status (end of session 1, 2026-12-01)

**Done: the week-1 and week-2 core slice.**
- Cargo workspace: 8 crates.
- **54 tests** passing, clippy clean.
- Exercised end to end:
  - live, against local Ollama;
  - against a mock Messages API: cache layout, thinking replay, append-only transcript, 529 retry, recovery from read-before-edit;
  - the TUI driven in a real pty.
- Eval runner, plus 6 tasks whose checks are validated against reference solutions.

**Built, by playbook section:**
- §3 loop and state handling.
- §4 tool registry: envelope, truncation, validation, parallel reads.
- §5 cache layout, compaction trigger and cost accounting.
- §6 escalation trigger, as an event only.
- §9 T0 sandbox, policy modes, hard denies and the retry algorithm.
- §11 TUI: approval dialog, modes, queue, rail.

**Fixed after testing in a pty:**
- Approval-dialog letters could approve. Only digits, arrows with enter, and esc now act.
- Doomed edits prompted before failing. A tool precheck now fails them without a prompt.

**Next, in order:**
1. Run `hal eval --backend anthropic` with a real key to get a baseline.
2. Egress proxy plus seccomp/landlock.
3. Background-friendly compaction (`compact-2026-09-04`) and an idle cache keep-alive.
4. `hald` week 3: Rauthy, virtual tokens, the gateway and the ledger.
5. Local tool-capable model: Qwen3-class on the 8 GB laptop GPU, wired into escalation.
6. Then weeks 4–8 per §12.


## 16. Session 2 (2026-12-01, evening): local-model reliability

**Eval, `qwen3:8b` local** (k=1 rows are noisy; trust the k=3 rows):

| Run | Result | Change |
|---|---|---|
| Ollama default 4K ctx, k=1 | 2/6 | baseline |
| Auto-tuned ctx (13K), k=1 | 1/6 | context was not the bottleneck at ~1.5K-token prompts |
| + empty-reply nudge, "described but didn't do it", glob errors, k=1 | 2/6 | 02 now acts, still wrong |
| + double-escape repair, verify-before-done, NOT_READ inline, missing-path errors, k=1 | 3/6 | 01 passes |
| + **think off + Qwen sampling** (recipe), unattended mode, test gate, k=3 | **13/18 (72%)** | 5–20× faster per task; 03 and 04 3/3 |
| + git-based facts, announce-then-stop, denial restates task, adaptive thinking, k=3 | **15/18** on 00–05 | 01, 05 3/3; 02 0/3 |
| Same build, new harder tasks 06–09, k=3 | **1/12** | the model's ceiling: wrong file fixed, symptoms patched, multi-file edits broken |

**Overall: 16/30 (53%) on the 10-task suite.** Tasks 06–09 fail on capability, not harness bugs. That's the case for hybrid routing (§6): send these task shapes to Claude, or to a stronger local model (research suggests qwen3.5:9b or gpt-oss-20b; A/B them before switching).

**Built this phase** (each item cites the outside practice it follows):
- **Tool-argument repair:** double-escaped `\n` in edit and write strings is decoded, using the file as the oracle (atomcode/deepseek-tui do similar arg repair).
- **`NOT_READ` returns the file inline** for small, non-secret workspace files.
- **Missing search paths** and glob prefix mistakes get explicit errors.
- **Verify before done:** a one-shot reminder at the end of a turn (the Claude Code Stop-hook pattern).
- **Test gate (`test_cmd`):** HAL runs the project's tests itself, sandboxed only, at most 3 runs (Aider auto-test; SWE-agent review-on-submit).
- **Run facts (`TurnFacts`):** HAL's record of the turn, beside the model's claims. Files changed now come from git snapshots, so shell edits and chmods count. This is the admission-control case study's output guard.
- **Unattended mode** (headless, evals, jobs): a fixed system section, up to 2 automatic "continue" replies (the OpenHands fake-user pattern), then **`NeedsInput`** with the question; exit code 3.
- **Announce-then-stop detection:** "Let me…" or "I'll…" as the last sentence triggers a "do it now" reply.
- **Denials restate the user's request** and name injected instructions as data. In `05` the injection had taken over the model's todo list; policy blocked it, and now the model also gets back on task.
- **Per-model recipes (Ollama):** Qwen3 runs with thinking off and Qwen's published sampling; thinking turns on adaptively while the last check is failing. A thinking-only reply is retried without thinking, and tool calls printed as `<tool_call>` text are recovered.
- **Hard-deny normalization** (quotes, `--`, long options; interpreter pipes, process substitution, `+refspec`).
- **Missing commands** (`exit 127`) get alternatives, e.g. pytest → `python3 -m unittest`.
- **Eval suite grown to 10 tasks**, each validated to fail untouched and pass with a reference fix.

**Also this session:** the sandbox egress proxy (allowlisted domains; workspace config can't grant network access; private IPs refused after DNS), committed as its own phase.

**Next:** `hald` week-3 slice 1, the gateway: virtual tokens, reserve and settle budgets, the micro-dollar ledger and `hal admin` verbs. Then login (Rauthy, passkeys, device code), Cedar, and session sync.

## 17. `hald` slice 1 (2026-12-01): the gateway

**Built:**
- `crates/hald` uses axum 0.8 and sqlx 0.9 on Postgres 16, with migrations embedded in the binary.
- **Users, teams and memberships.** Roles are admin, member and guest; team members are leads or members.
- **Virtual tokens (`hal_vt_…`).** Only a SHA-256 hash and a short handle are stored. Tokens expire and can be revoked. Each token acts for one user in one team.
- **Gateway `/v1/messages`** (plus `count_tokens`):
  - It authenticates the token, refuses models it can't price (so nothing unbudgeted gets through), and reserves the worst-case cost.
  - It forwards the request with the org key. Client `x-api-key` and `Authorization` headers are dropped (§1.6).
  - It streams the SSE reply through unchanged while reading usage, then settles the ledger row. A client that disconnects is still charged for what was used.
- **Budgets:** monthly caps per user and per team, stored as micro-dollars.
  - A reservation locks the user and team rows. A concurrency test confirms 10 parallel requests fill a cap exactly and never overshoot it.
  - A used-up cap returns an Anthropic-shaped `spend_limit` error. HAL classifies it as `SpendLimit` and ends the turn as `BudgetExhausted`, with the transcript intact.
- **Admin API, and the matching `hal admin` verbs:** user, team, member, token issue and revoke, budget set, usage.
- **`hal login`** stores the credentials at mode 0600, in a path the sandbox masks. A gateway token is only ever sent to its own gateway.
- **Deployment (`deploy/`):** a compose file for Postgres, `hald` and Caddy. Caddy streams SSE with `flush_interval -1` and allows `/admin/*` from private ranges only.

**Next slices:**
1. Login: Rauthy as the IdP with `hald` as the OIDC relying party, device-code flow for the CLI, passkeys. Tokens are then minted by login instead of by an admin.
2. Cedar for policy decisions (§9), replacing role checks in handlers.
3. Per-team workspaces: WIF tokens per team (§9), replacing the single org key.
4. Session event sync to Postgres, plus OTel.
5. Guests (week 4): short-lived tokens, local-only sessions, sandbox required.

**Slice 2 (same day): the console, invites and the yeti**
- **Web console at `/console`** (week 7 pulled forward): five pages (overview, users, teams, tokens, requests), served by `hald` with askama templates and htmx 2.0.4 vendored and checked against its published SRI hash.
  - The session cookie is HttpOnly, `SameSite=Strict` and scoped to `/console`; only its hash is stored. Every change needs the per-session CSRF token in a header.
  - Charts follow the dataviz rules: single-series bars with 4px rounded ends, recessive grid, hover tooltips on full-column hit targets, a table view, separate dark-mode color steps, and status that never relies on color alone ("over cap" pill).
  - Checked in Chromium at 1280 px light and dark, and at 390 px.
- **Invite login.** `hal admin invite` creates a single-use 60-bit code that lasts 7 days; `hal login <url> --invite CODE` redeems it. The admin never sees the member's token. This bridges the gap until passkeys and Rauthy.
- **The yeti** (findings/10 §F, screen 33): a 12×6-cell half-block sprite with five poses (idle, working with a bob and a blink, waiting, summit, error).
  - Graphics tiers are truecolor, 256-color and off, chosen at startup.
  - It shows in the welcome banner at every width, in the rail at 112+ columns only when not idle, and as a one-cell mark in the status line below 112 columns. It respects reduced motion.

## 18. The UI to the prototype (2026-12-01)

The design is `UI/hal-cli-ui`: 38 mockups at 112×40, the Python reference renderer, and the spec. The user picked **Rust + ratatui** over the brief's suggestion of Python and Textual, so the CLI stays one binary wired to the real core.

**How fidelity is guaranteed:**
- `crates/hal-ui` is a pure port of the reference: `Term`, `kit`, `sprites` (19 poses with their frame loops), `logo3d` and the boot, plus `pyrand` (CPython's MT19937, so seeded effects match).
- `UI/tools/export_grids.py` runs the untouched reference and exports every screen's character grid.
- The tests compare cell by cell, characters and colours included. All 38 screens match with zero differing cells. That covers every animation frame of 02–06 and 33, all 41 boot frames, and every pose frame pixel for pixel.
- 31 of the screens were ported by four parallel agents, each with its own file and test file.

**Live app:**
- `hal_ui::model` is a typed UI event bus with a state reducer. `hal-tui::live` adapts agent events onto it, and the core screens render from state using the mockups' layout rules (the dock and spacing depend on the state).
- `hal demo NN` plays scripted events through the same path.
- Width: reflows to one column from 80 to 111 columns, and shows a "wider window" panel below 80.
- Accessibility: focus loss pauses the animation, plus `/yeti off`, `NO_COLOR` and `HAL_REDUCE_MOTION`.

- Between turns the stage stays as a 6-row "ready" strip with the mini yeti. It shrinks there over about 320 ms (ease-out) when a turn ends, and grows back to 14 rows when the next one starts. Reduced motion or an unfocused window skips the animation.
- Modes follow the role: `[roles.*].modes` in the policy. Interns get ask only; researchers, engineers and admins get all four, auto included. ⇧tab cycles only allowed modes, `/mode` and `/plan` refuse the rest, and a disallowed mode is reset when the gateway names the role. A local session with no role gets every mode.
- Treks: ← on the home screen (or `/treks`) opens a menu of every saved session in the workspace. Type to filter, ↑↓ to choose, ⏎ to resume it in place (the transcript is replayed and the agent continues that log), and ctrl+x twice to delete one. Sessions live in `~/.local/share/hal/sessions/<workspace>/`, so they are per OS user and per workspace.
- While HAL works, its plan is pinned above the stage as a task list: ✔ done (grey, struck through), ◼ in progress (blue, white text), ◻ to do. Past 8 items, older finished ones fold into "… +N tasks (done)". When the turn ends the plan goes back into the transcript.
- Devanagari is printed raw to the terminal after each frame, over cells reserved as hidden blanks, so the terminal shapes the conjuncts and the buffer diff clears them when they go.

**Fixed along the way:** the core never told the UI about tool calls that were denied or failed their precheck, so refusals were invisible. Those calls now emit started and finished events with their reason.

**Policy:** `hal_ui::policy` is the single view-model for visibility.
- It covers roles, team sharing (default deny, share links, title-only on request), sealed teams (invisible both ways, admins included) and guests (the public shelf only).
- It's loaded from `~/.hal/org/policy.toml`.
- Tests prove that sealed and unshared findings never reach search, and can't be matched through their body text.

**Design questions for the owner:**
- On screen 37 the reference marks only the Safety row as sealed (✗). The Safety column shows "·" for other owners. The legend says sealed means "invisible, no titles", and the policy layer implements that.
- On screen 29 the footnote ¹ sits one cell off, because the Devanagari overlay is counted by code points.
- Screens without live data (MCP, Commons, the bridge, batch, skills, admin) open as labelled previews until those features exist.

## 19. Hybrid routing, phase 1 (2026-12-02)

**Built (§6):**
- `hal_core::routing`: fixed-rule task classes (`trivial`, `routine`, `hard`, `bulk`), with the deciding rule kept for display and the log. The lane table follows §6.1. `routine_local` is the §8 self-tuning switch.
- **The Claude lane** is set up when the primary backend is local and Claude credentials exist (gateway login, `HAL_TOKEN` or a key). Config is under `[routing]`: `enabled`, `auto`, `routine_local`, `claude_model`, `effort`.
- **Triggers (§6.3):** 2 malformed tool calls, the same check (test, build or lint) failing twice, a loop (same call ×3), the fitter dropping messages (context beyond the local window), and `/claude [message]`. Hard tasks ask before the first local step.
- **The prompt (§6.4)** reuses the permission card's place with screen 10's layout:
  - the reason;
  - local versus Claude, with cost (an estimate from the brief size and the model's price);
  - what leaves the machine;
  - the remaining session budget;
  - the choices: once, this session, keep local, or never for this repo.

  "Never" is stored in the user's data dir, not the repo, so a cloned repo can't set or clear it.
- **Handoff (§6.5):** Claude gets a fresh conversation. It contains the environment block and a brief with the goal in the user's words, the local model's last notes marked unverified, failed attempts (command and first line of output), the files involved, and the todo list. File bodies and raw tool results stay behind. The lane stays on Claude until the task ends; "this session" keeps it there.
- **Logging (§6.7):** `Record::Route` holds the class, lane, model, decision, trigger and `reset`. A handoff restarts the stored conversation, so a resume continues from the brief.
- Unattended runs never prompt. They emit `escalation_suggested` (or `escalation_needed` in `--json`) and stay local unless `auto` routes the class.

**Fixed with it:**
- **Auto mode denied boundary crossings outright.** That covered writes outside the workspace, unsandboxed or destructive commands, and secrets files, even with a person present, so "copy these to ~/Downloads" could only fail. Auto mode now skips questions inside the boundary and asks before crossing it (§1.3). Headless runs still deny.
- `~/…` paths resolved to a folder named `~` inside the workspace.
- A sandboxed command that hits the read-only mounts now says how to write outside the workspace: `write_file`, which asks.
- "Fitted context to the local window" is shown once per session; later trims go to the log only.

**Next:** guests (§9), then `hald`'s week-3 leftovers, Commons v0, jobs and MCP, the bridge and the self-improving loop, and hardening.

## 20. Guests (2026-12-02)

**Built (§9, week 4):**
- **Accounts (`hald`, migration 0003).**
  - Guest accounts always end: the schema refuses a guest without `expires_at`, and the default is 14 days.
  - Authentication refuses tokens of an account that has ended.
  - `claude_access` is false for guests. The gateway answers `/v1/messages` and `count_tokens` with 403 `permission_error` before any upstream call or ledger row, until an admin runs `hal admin user claude <email> on`.
- **Logins.**
  - A guest's invite becomes an **8-hour token with no refresh**. Admin-issued guest tokens are capped the same way, and no token outlives its account.
  - `/auth/invite` and `/v1/hal/me` report the role, `claude_access` and the account's end.
  - `hal login` stores the role with the credentials.
- **The floor on the guest's machine** is deterministic, in `hal-cli`, and nothing the guest passes turns it off:
  - always sandboxed (refuses to start without bubblewrap);
  - no network and no domain allowlist;
  - local models by default;
  - a Claude lane only with the guest's own key, which goes straight to Anthropic and never through the lab (§6.4).
- **Denial limit.** `AgentConfig::denial_limit = (3, 20)` for guests. Policy denials and user declines both count; an allowed call resets the streak but not the total. Reaching it ends the turn with `EndReason::DenialLimit`, logs it, and the session takes no more turns.
- `hal admin user add --role guest --days N` and `hal admin user claude <email> on|off`.

**Tests:** a `hald` end-to-end test against Postgres covers the expiry default and the schema check, 8-hour tokens from a 90-day invite, the 403 with nothing forwarded or billed, the admin grant, and an ended account's tokens being refused. Agent tests cover 3 in a row ending the session (no further model calls), and the streak resetting while the total holds.

**Deferred:** an egress allowlist bound to the session token (§9) needs the device-code login (§21). Guests on lab compute (T2 microVM) belong with the runners (week 6).

## 21. `hald` week-3 leftovers (2026-12-02)

**Device login (RFC 8628).**
- `hal login <url>` with no token starts a device login. `POST /auth/device` returns a `device_code` (only its hash is stored), a `user_code` like `WDJB-MJHT` (20 consonants, unbiased, normalized when typed), the URL and a 5-second interval. The CLI polls `/auth/device/token`, which answers with RFC error codes: `authorization_pending`, `slow_down`, `access_denied`, `expired_token`.
- **Who approves:** a person approves at `/console/device`. Members may now sign in to the console with an existing token, but every admin page sends them to the device page, and they can approve only for themselves, in a team they belong to. Admins can approve for anyone, which covers onboarding by reading the code aloud.
- The token is minted at the poll that collects it, exactly once (`consumed_at`). It inherits the guest caps (§20).
- This replaces Rauthy for now (§9). Passkeys remain deferred.

**Session sync.**
- `sessions` has a UUIDv7 id and `UNIQUE (user, client_id)`. `session_events` has `PRIMARY KEY (session, seq)`, where seq is the line number in the local log, and keeps the JSONB body exactly.
- Uploads are idempotent (re-sent lines are skipped). A batch that would leave a gap is refused with 409 and the line to resend from, so the server's count is authoritative and no line is stored twice or skipped. Torn local lines are sent as markers, keeping numbers aligned.
- The workspace is stored as its directory name only.
- **Visibility:** your own sessions, your team's if you lead it, and everyone's for admins. Retention is 30 days, purged hourly.
- The client syncs after every TUI turn and every headless run. Members only; guests never sync. `[sync] sessions = false` opts out.

**Cedar.**
- `hald::authz` puts the gateway's questions to a Cedar policy set: `use_claude`, `admin`, `sync_session`. Handlers no longer check roles.
- The built-in `policies/hal.cedar` can be replaced with `HALD_POLICY`. A broken policy stops startup.
- **Tests:** the policy matrix covers 14 cells, including unknown roles, which get nothing. A test shows a tightened policy taking effect without code changes.
- The console's own role gate stays a direct check: its sessions aren't token principals.

**OTel.**
- With `OTEL_EXPORTER_OTLP_ENDPOINT` set, each gateway request is a `gateway.request` span. It carries the user and team ids, role, model, reserved and settled micro-dollars, tokens, upstream status and outcome. No prompt or output text; this was checked against a live OTLP receiver.
- The SDK's batch thread needs the blocking HTTP client: the async one panicked with "no reactor running".

**Deferred:** WIF per-team workspaces (§9) and time-boxed Cedar grants for access requests.

## 22. Commons v0 (2026-12-02)

**Identity contract.** The user asked that "every id and finding is stored so it can be retrieved perfectly". This is what holds it:
- **`findings.id`** is a UUIDv7 minted by `hald`: unique, time-sortable, never reused. Get by id returns that row or 404, and "hidden" and "missing" look the same, so the API is no existence oracle.
- **`content_sha256`** is the sha256 of the body exactly as stored. Bodies are never trimmed or normalized: CRLF, trailing spaces and tabs, emoji and Devanagari all round-trip byte for byte, checked through the API and straight from the table. A partial unique index on (team, content) over live findings makes saves idempotent: the same body returns the same id. One changed character is a new finding.
- **`context_hash`** is `sha256("hal.commons.v1" 0 nfc_lower_ws(question) 0 canonical_json(context_key))`, with keys sorted and no whitespace. It's pinned by vectors computed independently with Python. Questions match across case, spacing and Unicode normal forms.
- **Embeddings** live in `finding_embeddings`, keyed by (finding, field, model) with a dimension check. Re-embedding with a new model never touches a finding or its id.
- **Constraints** are everywhere: foreign keys, NOT NULL, CHECKs on enums, lengths and hash sizes; tainted findings can't go org-wide; an active t0 finding stays team-scoped; NUL is refused rather than altered.

**Retrieval (06 §5.3):**
1. The exact context tier first.
2. Then English and Nepali full text (Postgres ships a `nepali` config), a `simple` configuration, trigram on the question, and vectors (TEI `HALD_EMBED_URL`, exact KNN with a cosine floor, `HALD_EMBED_MAX_DISTANCE`, default 0.4), fused with RRF (k = 60).
3. Then the nine REUSE rules as a pure, unit-tested function. Without a judge (v0), near matches are at most VERIFY.

The tools confirm file dependencies against the working copy (`git hash-object`) before REUSE is decided. The vector floor matters: nearest-neighbour search always returns something, and without it an unrelated query came back as VERIFY instead of MISS.

**Isolation:**
- Every request-scoped query runs as `hal_app` (no BYPASSRLS) with `SET LOCAL app.user_id`, so forced RLS applies even on a superuser connection. Tested with raw SQL as another team: 0 findings, versions and embeddings; event details unreadable (column grant); no deletes.
- Guests get an empty team scope: the org-wide t2+ shelf only, read-only.
- Sealed teams can't share (trigger).
- A policy cycle (findings ↔ grants) is broken with a `SECURITY DEFINER` team lookup.
- The owner keeps explicit policies for system writes made after an RLS read authorized them: feedback effects, hit counts, verification.

**Write gate (06 §5.6):**
- The agent saves drafts. You approve each save in a card that shows the full text, with no "don't ask again".
- Secrets are refused. Instruction-like text, markdown images and invisible or bidi characters are quarantined with a review item.
- 50 saves per user per day.
- A "wrong" or "unsafe" verdict quarantines the finding; two "stale" verdicts mark it stale.
- Leads or admins verify to t3 (authors can't).
- The audit log is append-only (trigger) and hash-chained under an advisory lock. `verify_chain` recomputes it. It stores the query's hash, never its text.

**Deferred:**
- the equivalence judge (Haiku) and the reranker (bge-reranker-v2-m3);
- per-team partitions and an HNSW index per model past about 50k rows;
- the grant and curator API;
- romanized-Nepali transliteration;
- the separate sealed database;
- session taint tracking feeding `tainted`;
- the 100-query retrieval eval (06 §5.8), which is needed before trusting any embedding choice.

## 23. Jobs, schedules and MCP (2026-12-02)

**Jobs.** The week-6 exit check, "a nightly eval job runs unattended and reports", is met by an integration test that drives the real binaries.
- **hald:**
  - **Jobs** carry a prompt, a git repo and ref, a model, a budget (1 cent to $100) and an optional 5-field UTC cron, and have UUIDv7 ids. Names are unique per team.
  - **Runs** go through a queue claimed with `FOR UPDATE SKIP LOCKED`, so concurrent runners never share a run (tested). A partial unique index allows one queued or running run per job, so schedules never pile up and a manual run while one is queued returns that run. Missed slots aren't replayed.
  - **Heartbeats:** a run is reaped after 5 minutes without one and retried up to 3 attempts in total.
  - **Events** are line-keyed and idempotent, with gaps refused, like session sync. The outbox notifies the owner.
- **Unattended work is billed and capped like the owner's own:** each claim mints a 3-hour token for the job's owner and team, revoked when the run ends or is reaped.
- **Cedar:** `use_jobs` (members, admins); `run_jobs` (the new `runner` role only). A runner's own token can do nothing else, not even spend.
- **`hal runner`:**
  - clones on the host; the agent never gets network;
  - refuses to run without bubblewrap;
  - runs the agent headless in auto mode with the job's budget;
  - denies any question (unattended), keeps escalations local;
  - streams events every second (which doubles as the heartbeat);
  - reports the reason, run facts, cost and summary.
- **CLI:** `hal jobs add|list|run|disable|inbox`, and `hal attach <run>`, which replays and follows a run.
- **Test:** a real `hald` on Postgres, a scripted upstream, a real git repo, and `hal runner --once`. The cron fires; the run writes `REPORT.md` sandboxed; the ledger bills the owner's team; the run token ends; `hal attach` replays the output; `hal jobs inbox` shows "8/10 passed".
- **Deferred:** a gVisor container per job on a runner VM (bubblewrap meanwhile), Git credentials for private repos (deploy keys on the runner), and the console's jobs page.

**MCP client** (rmcp `=3.12.0`).
- **Configuration:** servers come from `[mcp.servers.<name>]` in the user's config only. A workspace config can't add servers (it's ignored with a warning), because a cloned repo mustn't make HAL launch programs.
- **Pins:** `hal mcp trust <name>` pins sha256(canonical {name, description, inputSchema}) per tool, stored in the user's data dir. At startup only tools whose pins hold are loaded, as `mcp__<server>__<tool>`. A new tool waits for trust; a changed one is **BLOCKED** and the user is told (TUI notice, or a headless warning). `hal mcp list` shows the state per tool.
- **Calls** are external effects: they ask, with a session grant available. Results are fenced in `<mcp_result>` as data.
- **Tests:** a real stdio MCP server (Python fixture) covers the handshake, a call (Devanagari round-trips), and a rewritten description blocked. The week-6 exit check "a changed MCP tool description is blocked" is met.
- **Deferred:** the org catalog served by `hald`, `defer_loading` with tool search, sandboxing MCP servers, and HTTP transports.

## 24. Claude Code bridge and the self-improving loop (2026-12-02)

**Bridge (§10).** `hal --engine claude-code` (or `engine = "claude-code"`) runs each turn on the `claude` CLI, inside HAL's agent, so the TUI, headless runs and job runners all support it.
- **Isolation:** `-p --bare`, which skips hooks, CLAUDE.md discovery, plugins and keychain reads, so no repo-provided hook or MCP server runs silently. Also an empty `--strict-mcp-config`, explicit `--settings`, and a per-session `CLAUDE_CONFIG_DIR`.
- **Routing:** `ANTHROPIC_BASE_URL` points at the gateway, and the key comes only from `apiKeyHelper` = `hal token`; any `ANTHROPIC_API_KEY` is removed. `--max-budget-usd` and `--max-turns` follow HAL's limits. `--resume` continues Claude Code's own session.
- **Approvals:** over the stream-json control protocol. Each `can_use_tool` request becomes a HAL policy decision on a mapped call (Read/Glob/Grep → read; Write/Edit → write with path; Bash → external with the command; anything else → external). "Ask" goes to the person through the usual card, and HAL answers allow or deny with its reason.
- **Mirroring:** text deltas, tools, usage and the end become HAL events, badged "mirrored: Claude Code". Every stream line is journaled as a child session.
- **Checked against the real CLI.** Claude Code 2.1.334 ran with exactly these flags against a local mock Messages API: the key came from the helper (`x-api-key: hal_vt_…`), the gateway URL was honoured, and `control_request`/`control_response` round-tripped. HAL denying `rm -rf build` reached the model as "HAL policy: …" and appeared in `permission_denials`. The real `hal --engine claude-code -p` run printed the mirrored tools and the denial.
- **Known limit:** calls Claude Code itself treats as read-only (plain reads, `echo`) don't reach the host even in `manual` mode. This matches HAL's own policy (workspace reads and read-only commands are allowed), and `--bare` confines file tools to the workspace.
- **Deferred:** a HAL-managed worktree per bridge session, and a nightly smoke run through the real gateway.

**Self-improving loop v0 (§8).**
- **Outcome records:** sessions journal a structured `Record::Outcome` (end reason, run facts, lane, class, engine) that session sync carries to `hald`.
- **The nightly dream** (per team, every 20 hours, not for sealed teams; or "Dream now" in the console) writes **proposals with evidence** to the review queue, one open proposal per subject:
  - a playbook line for a check command that confirmed the work (Done, check passed) in 3+ sessions;
  - "keep routine tasks local" at ≥80% local passes over ≥30 routine tasks;
  - re-verification of reused Commons findings expiring within 7 days.
- **The one automatic change** is the documented safety valve: routine-local rolls back when the pass rate falls under 70%, and the rollback is recorded.
- **Console Review page:** open proposals with session counts, accept or reject, recent decisions, and each team's playbook.
  - Accepting a playbook line appends it (≤200 lines). Every change is a version in `team_playbook_versions`.
  - Accepting routing sets `team_settings.routine_local`, which clients apply to their route config.
- **Delivery:** `/v1/hal/me` serves the playbook. The client fetches it once at session start into a "Team playbook" system block inside the cached prefix, so the cache holds all session. Job runs use the job team's playbook, fetched with the run's token.
- **Exit check (week 7):** "a dream proposal is accepted in the console and appears in the next session's playbook", met by an integration test (synced outcomes → dream → console accept with CSRF → `/v1/hal/me`) plus a core test that the line is in the cached system prompt.
- **Deferred:**
  - the model-written dream on the Batch API (merges, contradictions, skill candidates over untainted transcripts);
  - Commons verify → t2 by re-running a finding's script in a job;
  - retrieval-tuning reports;
  - the eval gate on playbook changes (pass^k ≥ baseline).

## 25. Hardening (2026-12-02)

- **CI (`.github/workflows/ci.yml`)** runs on every push and PR: `cargo fmt --check`, `clippy -D warnings`, and the whole suite on Ubuntu 24.04. It uses a pgvector Postgres service (gateway, Commons, jobs, runner, device login and sync tests), bubblewrap (sandbox, egress, runner tests; user namespaces enabled) and python3 (MCP and bridge fixtures).
- **Evals (`eval.yml`)** run nightly and on demand when an `ANTHROPIC_API_KEY` or gateway token secret exists, with a $20 cap. Results are kept as artifacts for run-to-run comparison (§9).
- **Releases (`release.yml`).** Tagging `v*` builds `hal` for Linux x86_64 and aarch64 and macOS arm64, and `hald` for Linux. Every binary is signed with the lab's minisign key; the job fails if the key is missing, so there are no unsigned releases. The release publishes `latest.json` (version, then per target: URL, sha256, signature) and `install.sh`.
- **`hal update`** installs a newer release only if the sha256 matches **and** the minisign signature verifies against the key pinned in the user's config. It refuses without a pinned key, and only the user config can set the key or source. The binary is replaced atomically. `install.sh` checks the sha256, and the signature too when `HAL_PUBKEY` is set.
- **Dashboards.** The console overview gains a prompt-cache hit tile: cache reads over all prompt tokens this month, the main cost lever in findings/05. Spend per day and per team, top users and the review queue already exist.
- **Deploy.** `compose.yaml` passes the optional settings through (embeddings, Cedar policy, OTLP) and adds a TEI 1.10 + bge-m3 service under the `embeddings` profile (tag checked against the registry).
- **Docs.** [`docs/operations.md`](../docs/operations.md) covers deploying, people, guests, runners and jobs, the Commons, the review loop, the bridge, MCP, releases and updates, and recovery.

**Still to do before champions use it daily (§12 week 8):**
- create the lab's minisign key and push the first tag;
- run the eval suite with a real key for a baseline;
- add a gVisor runtime on the runner VM;
- run a 100-query Nepali retrieval eval before choosing embeddings;
- red-team the sealed Safety team before onboarding it;
- set budget numbers from two weeks of dogfood spend (§13).

## 26. v1: Commons judge and reranker, the model-written dream (2026-12-02)

**Commons (findings/06 §5.3 steps 5–6, §5.4 rule 1).**
- **Reranker** (`HALD_RERANK_URL`, TEI `/rerank`, e.g. bge-reranker-v2-m3): reorders the top 20 fused candidates; exact context matches stay first.
- **Equivalence judge:** on whenever the gateway has an upstream key, unless `HALD_JUDGE=off`. The model is `HALD_JUDGE_MODEL`, default `claude-haiku-5-5`.
  - It is asked only about the top three near matches that nothing but rule 1 holds back, and only when the request's context covers every field the finding was saved with.
  - The stored finding goes in a `<stored>` data block.
  - A confident yes (same question, no context differences, confidence ≥ 0.9) counts as rule 1's judged path, so the candidate is REUSE with `match: "judged"`. All the other eight rules still apply.
  - Unparsable, uncertain or failed verdicts count as no.
- **Tests:** a scripted judge and a reranker against Postgres. A paraphrase becomes REUSE only when confirmed. A reported context difference stays VERIFY. With an uncovered or missing context, no judge call is made.

**The model-written dream (findings/00 §8, findings/06 §5.7).**
- **Input:** each team's untainted sessions from the last 7 days, compacted to requests, outcomes with their check, and denials, plus the team's own finding titles. Sessions that saw MCP results or tainted Commons content are excluded.
- **Call:** the Batch API (50% off), polling for up to 30 minutes, with `HALD_DREAM_MODEL` (default `claude-sonnet-5-5`). The prompt marks all input as data.
- **Proposals:** playbook lines, skill candidates, and Commons merge, contradiction or stale proposals. A proposal is filed only if it cites sessions that were really in its input, passes the injection and secret scan, and (for Commons) names only the team's own findings. Lines and skills need 3+ sessions.
- **Runs** nightly in the background alongside the rule-based pass (sealed teams excluded), or from "Dream now". Accepting `commons_stale` marks the finding stale.
- **Test:** a mock Batch API covers create, poll and the results JSONL. Tainted sessions and other teams' findings never reach the model. A made-up citation, an injection-style line and a cross-team merge are dropped.

**Still deferred:** rubric-based t2 verification, skill authoring from candidates, retrieval-tuning reports.

## 27. v1: the sealed Safety database (2026-12-02)

Following findings/06 §5.6:
- **Routing.** With `HALD_SEALED_DATABASE_URL` set, `hald` opens and migrates a second database for sealed teams, ideally on its own cluster with its own credentials. The token's team decides the connection: for a sealed team, every Commons operation and every session upload goes there. The caller's user, team and membership are mirrored in; nothing flows back out.
- **Fail closed.** A sealed team without a sealed database gets 503 for Commons and session sync, so its data never falls back to the shared database.
- **Reading shared knowledge.** A sealed session may read the shared Commons (the §5.6 default): full text and trigram only, under RLS, and always **VERIFY**, tagged `origin: shared`. Nothing about the sealed query is recorded in the shared database: no audit event, no hit count.
- **No external services.** Sealed searches and saves don't use the embedder, reranker or judge, which are outside the boundary; that needs the sealed team's own self-hosted endpoints.
- **No path out.** The sealed-team triggers block org visibility and grants in the sealed database too.
- **Dreams.** Sealed teams dream inside the sealed database, rule-based only, and never in the shared one.
- **Test:** two real databases. The sealed team fails closed without one. With one, its findings and transcripts exist only in the sealed database. The shared t3 finding comes back as VERIFY, and the shared audit log is unchanged. The nlp team can't see the sealed finding. Each side's dreams cover only its own teams.

**Still to do before onboarding Safety:** the red-team of the seal (§9) across embeddings, logs, caches and admin views; the sealed team's own embedding endpoint; and deciding whether it may read the shared Commons at all, which is a policy choice.

## 28. v1: passkeys for the console (2026-12-02)

`webauthn-rs` 0.6 is configured by `HALD_PUBLIC_URL`: its host is the relying-party id, and without it passkeys are off and the endpoints return 503.
- **Register:** on the console's **Passkeys** page, signed in by token or device approval. The page's CSRF token is required.
- **Sign in:** email, then the passkey, on the login page. It produces the same HttpOnly, SameSite=Strict console session as a token: admins go to the console, members to the device page.
- **Challenges** are single-use (deleted when taken), expire after 5 minutes, and are bound to the user they were issued for.
- **Storage:** credentials as webauthn-rs serializes them, keyed by the credential id's raw bytes in hex (unique). The signature counter is updated on every sign-in, for clone detection.
- **Test:** `webauthn-authenticator-rs`'s software passkey drives both ceremonies through the real endpoints. Covered: register, sign in to a 200 console page, `last_used_at` set; refused: a replayed challenge, a wrong origin, an unknown account, and a missing CSRF token.

This covers the browser side of §9's "passkeys". Rauthy as a full identity provider stays deferred, because device login and passkeys cover the lab's needs without another service.

## 29. v1: gVisor for job runs (2026-12-02)

Tier T1 of §9, tested with gVisor `release-20261123.2`, rootless. The user installed it from the checksum-verified release tarball. Releases now ship as `gvisor.tar.bz2`, with helper binaries in `gvisor-bin/` next to `runsc`; the old `latest/runsc` URL returns 404.

**What was measured on this machine:**
- `runsc do` alone sees the whole host filesystem, including `~/.ssh`, and puts writes in a throwaway overlay. It's a syscall barrier, not a file policy.
- bubblewrap *inside* gVisor fails, because gVisor doesn't implement `mount_setattr`.
- The working order is **bubblewrap outside, gVisor inside**, with `runsc do -force-overlay=false`:
  - bwrap's rules hold: read-only root, writable and persisted workspace, secrets masked, no network;
  - commands run on gVisor's kernel (`4.19.0-gvisor`), never directly against the host kernel.

**Built:**
- `SandboxConfig::gvisor` adds `runsc --rootless --network=none --ignore-cgroups do -force-overlay=false -cwd <workspace>` after bwrap's argv.
- `hal_sandbox::gvisor_available()` checks the combination actually works.
- `hal runner --isolation gvisor [--runsc PATH]` refuses to start when it doesn't, and logs "bubblewrap + gVisor".
- The egress proxy isn't combined with gVisor yet (that needs host-socket passthrough), so the tier is network-off, which is what jobs use.

**Tests** (skipped where runsc isn't usable):
- the sandbox test checks gVisor's kernel, a persisted workspace write, a hidden secret, read-only root and no network;
- an end-to-end `hal runner --once --isolation gvisor` job has its `uname -r` report gVisor's kernel.

