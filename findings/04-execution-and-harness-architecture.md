# 04 — Agent Execution Loops & Harness Architecture

Research date: 2026-12-01. Scope: how the leading harnesses run their loops, edit files, run shell, gate permissions, sandbox, delegate, persist and render, plus what that means for HAL.

How to read this:
- Every claim has a URL. "(unverified)" means I could not confirm the claim on a primary page during this pass.
- "(self-reported)" means a vendor benchmark that nobody independently reproduced.
- The web-search budget ran out partway through. After that I could only fetch URLs I already knew, so Cursor, Manus, Roo and the Amp internals are thin and marked to match.

---

## 0. Top findings

1. **The harness moves benchmark scores by 10 to 25 points on the same model.**
   - LangChain changed only the harness and took deepagents-cli from 52.8% to 66.5% on Terminal-Bench 2.0 (model fixed at gpt-5.2-codex). https://www.langchain.com/blog/improving-deep-agents-with-harness-engineering
   - Factory's Droid scored 58.8% with Opus 4.1 against Claude Code with Opus at 43.2%, and Codex CLI with GPT-5 at 42.8% (self-reported, Sept 2025). https://factory.com/news/terminal-bench
   - Harness-Bench found a 23.8-point gap between harnesses on the same task and model pool. https://huggingface.co/papers/2605.27922.md
2. **Production harnesses converge on the same core.** That core is a hand-rolled async loop, an exact unique-string-replace edit tool (or `apply_patch` for GPT models), and an OS-native sandbox (bubblewrap + seccomp on Linux, Seatbelt on macOS). A source study of 11 harnesses found that none uses an agent framework and none uses vector RAG for code. https://arxiv.org/abs/2609.00006
3. **Multi-agent works when reads are parallel and writes stay in one thread.**
   - Cognition (April 2026): read-only subagents, a clean-context reviewer and a "smart friend" model work. Parallel-writer swarms still don't. https://cognition.com/blog/multi-agents-working
   - Anthropic's research system scored +90.2% over a single agent, at roughly 15x the tokens of chat. Anthropic says coding is a weak fit for that pattern. https://www.anthropic.com/engineering/multi-agent-research-system
4. **The KV-cache is the main cost and latency lever.**
   - Keep the context append-only and the prefix stable, and don't add or remove tools mid-session. https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus
   - Codex does the same thing explicitly: each prompt is an exact prefix of the next. https://openai.com/index/unrolling-the-codex-agent-loop
5. **Approval fatigue is real.** Users accept 93% of manual permission prompts.
   - Anthropic's answer is to sandbox first (84% fewer prompts) and then run a classifier ("auto mode") for what's left.
   - https://www.anthropic.com/engineering/claude-code-auto-mode
   - https://www.anthropic.com/engineering/claude-code-sandboxing
6. **Driving Claude Code from another program is a supported, well-specified path.** It includes:
   - `claude -p` with bidirectional `stream-json`
   - `--permission-prompt-tool` / `canUseTool`
   - a `defer` hook decision for asynchronous approvals
   - `priority: now|next|later` steering
   - a `SessionStore` for resuming on another host

   https://code.claude.com/docs/en/headless

---

## 1. Harness-by-harness

### 1.1 Summary matrix

| Harness | Loop | Edit mechanism | Shell / sandbox | Permission model | Subagents | Persistence |
|---|---|---|---|---|---|---|
| **Claude Code / Agent SDK** | Streaming loop; read-only tools run concurrently, mutating tools run sequentially [1] | Exact unique-substring replace (Edit), plus Write [2] | Opt-in OS sandbox (`@anthropic-ai/sandbox-runtime`): bubblewrap + socat proxy on Linux, Seatbelt on macOS [3] | Rules → hooks → mode → classifier (auto) → user / `canUseTool` [1][4] | Agent tool; fresh or forked context; 20 concurrent by default; depth 3 [5] | JSONL transcripts under `~/.claude/projects/`; resume / fork; SessionStore mirror [6] |
| **Codex CLI** (Rust) | Tokio async state machine [2]; stateless Responses API calls, append-only [7] | `*** Begin Patch` DSL, Lark-grammar-constrained [2][8] | Vendored bwrap + seccomp on Linux (Landlock kept as legacy fallback), Seatbelt on macOS, MXC on Windows [9] | Starlark execpolicy → hooks → "Guardian" LLM reviewer (fails closed) → OS sandbox [2] | `spawn_agent` with ThreadId + mailbox; fork modes FullHistory / LastNTurns [2] | Thread rollouts; SQLite memory DB [2] |
| **Gemini CLI** (TS / Ink) | Async-generator loop with loop detection [2] | old/new string replace with cascade (exact → whitespace → regex → fuzzy), then an LLM "edit fixer" [2] | Seatbelt profiles, Docker/Podman, gVisor (runsc), LXC, Windows low-integrity [10] | 4 modes (PLAN, DEFAULT, AUTO_EDIT, YOLO) plus per-mode TOML policies [2] | Registry; A2A [2] | Shadow-git checkpoint before each file-modifying tool; `/restore` [11] |
| **OpenCode** (TS / Bun server + OpenTUI) | "Log-as-queue": the message log is the work queue, so it resumes after a restart [2] | Model-conditional: GPT models get `apply_patch`, others get SEARCH/REPLACE with a 9-stage replacer cascade; LSP diagnostics appended to results [2] | No OS sandbox; tree-sitter-parsed shell rules [2] | allow/ask/deny rules, last match wins; 3 identical calls trigger a `doom_loop` ask [2][12] | Child sessions with fresh context, always in the background [12] | SQLite; shadow-git snapshot per step [2][13] |
| **Aider** | Single agent plus up to 3 "reflections" on lint/test failures [2] | 13 formats (whole, diff, diff-fenced, udiff, editor-*); exact match, then fuzzy at 0.95 [2][14] | None | Minimal | None; architect/editor two-model split [15] | Recursive-halving chat summary [2] |
| **OpenHands** (V1 SDK) | Event-sourced conversation engine [16] | `str_replace_editor`, `apply_patch`, Gemini-style edit [2] | Docker / Apptainer / remote; opt-in [16] | Ensemble security analyzer (LLM risk + pattern + policy), worst case wins, fails closed [2] | Parallel delegation over conversation trees [2] | One file per event; tree with a movable head (replay / fork) [2] |
| **mini-swe-agent** | About 100-line linear loop; bash only; no tool-calling API [17] | sed/awk through bash | `subprocess.run`; swap in `docker exec` [17] | Cost and step limits | None | Trajectory = prompt history [17] |
| **Pi** | Functional core with steering queues [2] | Multi-edit exact replace; overlapping edits rejected [2] | None by design; sandbox-runtime or QEMU microVM as extensions [2] | None built in [2] | As an extension | Append-only JSONL tree (id/parentId) with `/tree`, `/fork` [2] |
| **Goose** (Rust) | Provider ↔ extension-manager loop [18] | Via MCP "developer" extension (unverified) | Not documented (unverified) | Configurable approvals (unverified) | Subagents with restricted extensions [18] | Sessions, YAML "recipes" [18] |
| **Cline / Roo** | Plan / Act modes [19] | `replace_in_file` SEARCH/REPLACE, plus `write_to_file` [19] | Host shell (VS Code terminal) | Per-action approval, plus auto-approve settings (unverified) | Roo "Orchestrator / boomerang" (unverified) | Shadow-git checkpoint after every tool use [19] |
| **Amp** | Multi-model; "Oracle" second-opinion subagent [20] | (unverified) | "Orbs": a cloud machine per thread [21] | (unverified) | Oracle, Librarian, Task (partly verified [20]) | Threads; handoff instead of compaction (sources conflict) [20] |
| **Cursor agent** | RL-trained Composer model inside the production harness; parallel tool calls [22] | (unverified) | Cloud sandboxes for background agents [22] | (unverified) | Parallel agents (unverified) | (unverified) |
| **Factory Droid** | Hierarchical prompting (tool descriptions / system prompt / system notifications) [23] | Minimal, simplified tool schemas [23] | Tracked background processes with cleanup [23] | (unverified) | (unverified) | (unverified) |
| **Warp** | Todo-list planning; model fallback [24] | (unverified) | Full-terminal control of REPLs and vim [24] | User approval (unverified) | (unverified) | (unverified) |
| **Manus** | Append-only context; logit masking over a tool state machine [25] | Files as memory [25] | Cloud VM sandbox per task (unverified) | n/a | (unverified) | `todo.md` recitation [25] |

Refs for the matrix:
- [1] https://code.claude.com/docs/en/agent-sdk/agent-loop
- [2] https://arxiv.org/html/2609.00006 (source-code study of 11 harnesses, 2026)
- [3] https://code.claude.com/docs/en/sandboxing
- [4] https://code.claude.com/docs/en/agent-sdk/user-input
- [5] https://code.claude.com/docs/en/sub-agents.md
- [6] https://code.claude.com/docs/en/agent-sdk/session-storage.md
- [7] https://openai.com/index/unrolling-the-codex-agent-loop
- [8] https://developers.openai.com/api/docs/guides/tools-apply-patch
- [9] https://openai.com/index/inside-the-codex-sandbox/
- [10] https://geminicli.com/docs/cli/sandbox/
- [11] https://geminicli.com/docs/cli/checkpointing/
- [12] https://opencode.ai/docs/agents/
- [13] OpenCode stack (Hono / Bun / SQLite), per a third-party architecture map (unverified): https://ggprompts.github.io/htmlstyleguides/architecture/opencode/index.html
- [14] https://aider.chat/docs/more/edit-formats.html
- [15] https://aider.chat/2024/09/26/architect.html
- [16] https://arxiv.org/html/2511.03690v2
- [17] https://github.com/SWE-agent/mini-swe-agent
- [18] https://mintlify.com/block/goose/concepts/architecture (third-party mirror)
- [19] https://docs.cline.bot/core-workflows/checkpoints
- [20] https://tessl.io/blog/amp-retires-compaction-for-a-cleaner-handoff-in-the-coding-agent-context-race
- [21] https://ampcode.com/manual
- [22] https://cursor.com/blog/composer
- [23] https://factory.com/news/terminal-bench
- [24] https://www.warp.dev/blog/terminal-bench
- [25] https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus

### 1.2 Claude Code + Agent SDK (the HAL substrate)

**Loop**
- Claude responds, the harness runs the requested tools and feeds results back, and this repeats until a response contains no tool calls. https://code.claude.com/docs/en/agent-sdk/agent-loop
- The SDK emits `SystemMessage(init | compact_boundary | …)`, one `AssistantMessage` per content block, a `UserMessage` with tool results, optional `StreamEvent`s, and a final `ResultMessage`. Same URL.
- Result subtypes: `success`, `error_max_turns`, `error_max_budget_usd`, `error_during_execution`, `error_max_structured_output_retries`. Same URL.
- Iterate the stream to the end. Events such as `prompt_suggestion` and task notifications can arrive *after* the result. Same URL; https://code.claude.com/docs/en/headless

**Parallel tool calls**
- Read-only tools (Read, Glob, Grep, MCP tools with `readOnlyHint`) run concurrently. Edit, Write and Bash run sequentially. Custom tools default to sequential. https://code.claude.com/docs/en/agent-sdk/agent-loop

**Permission evaluation order**
- Deny rules → permission mode → allow rules → `canUseTool` callback.
- A `PreToolUse` hook sees *all* calls, including ones auto-allowed earlier in the chain.
- https://code.claude.com/docs/en/agent-sdk/user-input

**Permission modes**
- `default` (labelled "manual"), `acceptEdits`, `plan`, `dontAsk`, `auto` (classifier), `bypassPermissions`.
- `-p` runs start in Manual mode since v2.1.302.
- https://code.claude.com/docs/en/agent-sdk/agent-loop ; https://code.claude.com/docs/en/headless

**Auto mode**
- Two-stage Sonnet 4.6 classifier. Stage 1 is a fast filter biased toward blocking. Stage 2 reasons step by step before deciding.
- The classifier sees only user messages and tool calls. Assistant prose and tool outputs are stripped ("reasoning-blind").
- Full-pipeline error rates: 0.4% false positives on real traffic, 17% false negatives on overeager actions, 5.7% false negatives on synthetic exfiltration.
- https://www.anthropic.com/engineering/claude-code-auto-mode

**Sandbox**
- Linux uses bubblewrap for the filesystem and socat to relay traffic to a host proxy. Commands run in a separate network namespace with no route out.
- The domain allowlist starts empty.
- Writes are limited to cwd, the temp dir and added dirs. Reads cover most of the machine, including `~/.ssh`. That broad read access is a known gap.
- Sandboxed commands are auto-allowed (independent of the permission mode).
- The `dangerouslyDisableSandbox` retry can be disabled with `allowUnsandboxedCommands: false`.
- https://code.claude.com/docs/en/sandboxing ; package: https://github.com/anthropics/sandbox-runtime

**Subagents**
- Fresh context by default. A "fork" mode inherits the parent's full context and tool pool.
- Foreground subagents block the parent. Background subagents run concurrently, and their permission prompts surface in the parent.
- Default limits: 20 concurrent (`CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS`) and nesting depth 3 (`CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH`).
- `isolation: worktree` gives a subagent its own git worktree.
- `AskUserQuestion` is always removed from subagents.
- https://code.claude.com/docs/en/sub-agents.md

**Coordination internals (from the source study)**
- Workers report back in `<task-notification>` blocks.
- Background and forked workers get only rule-based and classifier permission layers. Anything that would prompt becomes a denial.
- Compaction keeps a 13K-token buffer and restores up to 5 files (50K-token budget) afterward.
- https://arxiv.org/html/2609.00006

**Parallel surfaces**
- Five ways to run work in parallel: subagents, agent view (`claude agents`, run by a supervisor process), agent teams (experimental), dynamic workflows (a script that orchestrates subagents), and projects (cloud).
- `/batch` splits one change across 5 to 30 worktree subagents.
- https://code.claude.com/docs/en/agents.md

**Background sessions**
- A supervisor process runs them. State persists across auto-updates and sleep. A session that stops responding is restarted and continues its interrupted response.
- `claude agents --json` exposes session state to scripts.
- https://code.claude.com/docs/en/agent-view.md

**Checkpointing**
- Snapshots files edited by the file tools on every prompt; the last 100 checkpoints are kept.
- Not tracked: files changed only by Bash, and most subagent edits.
- https://code.claude.com/docs/en/checkpointing.md

**Fullscreen renderer**
- Alt-screen, virtualized (only visible messages are rendered), cell-diff writes. See §5.
- https://code.claude.com/docs/en/fullscreen.md

### 1.3 Codex CLI

**Loop**
- Calls the Responses API over SSE.
- Prompt order is `instructions`, `tools`, then `input`. `input` holds: a developer message with the sandbox and approval policy, AGENTS.md instructions, an environment message, then the user message.
- Calls are stateless. Codex does **not** use `previous_response_id`, which keeps Zero Data Retention (ZDR) possible. Encrypted reasoning items are carried forward between turns.
- Each request's prompt must be an exact prefix of the next, so model, tools, sandbox and cwd never change mid-conversation. Changes are *appended* as new messages instead.
- Compaction goes through `/responses/compact` and triggers automatically.
- https://openai.com/index/unrolling-the-codex-agent-loop

**Sandbox**
- One cross-platform API: command, cwd, env, permission profile, optional network proxy.
- Linux: bwrap mount namespace + seccomp-bpf + `no_new_privs`. Codex vendors bwrap but prefers a system `bwrap` on PATH.
- macOS: Seatbelt `(deny default)`. Windows: MXC.
- `codex-network-proxy` runs HTTP and SOCKS5 with a domain allowlist. It resolves DNS only after the allow decision.
- The `exec_command` tool takes `sandbox_permissions: use_default | with_additional_permissions | require_escalated`.
- MCP servers are not sandboxed; `codex sandbox` can wrap them.
- https://openai.com/index/inside-the-codex-sandbox/

**Modes and approvals**
- Modes: `read-only` / `workspace-write` / `danger-full-access`.
- Approvals: `on-request` / `never`. `untrusted` is retired.
- `approvals_reviewer: auto_review` routes eligible prompts to a reviewer agent.
- https://learn.chatgpt.com/docs/sandboxing

**App-server protocol (the model for HAL's bridge)**
- JSON-RPC 2.0 over stdio, or WebSocket (experimental).
- Primitives: thread / turn / item. Each item goes `item/started` → deltas → `item/completed`.
- **Approvals are server-initiated JSON-RPC requests** to the client, for example `item/commandExecution/requestApproval`.
- `generate-ts` / `generate-json-schema` produce versioned schemas.
- https://developers.openai.com/codex/app-server

**Crates of interest**
- `core`, `exec`, `app-server(-protocol)`, `linux-sandbox`, `bwrap`, `apply-patch`, `execpolicy`, `network-proxy`, `hooks`, `memories`.
- https://github.com/openai/codex/tree/main/codex-rs

### 1.4 Edit formats: what the evidence says

**Exact unique-substring replace is the dominant edit format.** Claude Code, Mistral Vibe, OpenHands and Pi use it. Mistral Vibe *migrated away* from fuzzy SEARCH/REPLACE within a quarter. https://arxiv.org/html/2609.00006

**Fuzzy cascades exist as recovery, not as the primary path:**
- Gemini CLI: exact → whitespace → regex → fuzzy, then an LLM fixer.
- OpenCode: 9-stage replacer.
- Hermes: 9 strategies, escalating to a whole-file write after 3 failures.
- https://arxiv.org/html/2609.00006

**Model-conditional formats are a real pattern:**
- GPT models are trained on `apply_patch`. OpenCode gives GPT models `apply_patch` and removes edit/write for them.
- Aider has picked formats per model since 2023. udiff curbed GPT-4 Turbo "laziness", and diff-fenced exists for Gemini.
- https://arxiv.org/html/2609.00006 ; https://aider.chat/docs/more/edit-formats.html

**Architect/editor split (reasoning model plans, cheap model edits):**
- SOTA 85% on Aider's editing benchmark (o1-preview + DeepSeek / o1-mini). https://aider.chat/2024/09/26/architect.html
- R1 + Sonnet reached 64% on Aider polyglot at 14x lower cost. https://aider.chat/2025/01/24/r1-sonnet.html
- Relevant to HAL's local + Claude hybrid.

**Fix edit failures at the harness level:**
- Factory: reducing per-call tool errors gave "multiplicative gains" in full-task completion. https://factory.com/news/terminal-bench
- Cline added multiple diff formats to cover model-specific quirks. https://cline.bot/blog/improving-diff-edits-by-10

### 1.5 Sandboxing landscape (Linux focus)

| Approach | Used by | Pros | Cons |
|---|---|---|---|
| bubblewrap + seccomp + userns netns + host proxy | Claude Code [3], Codex [9] | No daemon; native toolchains work; ms startup; per-command | Needs userns (disabled on some distros) [9]; broad reads by default [3]; programs that ignore proxy env vars can't connect [3] |
| Landlock + seccomp | Codex legacy [9] | Unprivileged, kernel-native | Codex moved off it as the default [9] |
| Docker / Podman container | Gemini CLI [10], OpenHands [16], mini-swe-agent [17] | Strong FS isolation, reproducible images | Breaks host toolchains [9]; daemon; slower |
| gVisor (runsc) | Gemini CLI [10] | User-space kernel shrinks the syscall surface | Perf overhead; must be configured explicitly [10] |
| microVM (Firecracker / QEMU) | Pi extension [2]; Vercel Sandbox (Firecracker) | Strongest isolation for untrusted / background work | Boot time and image management (unverified numbers) |
| Remote machine | Amp Orbs [21], Cursor cloud [22], CC cloud sessions | Blast radius is off the host; survives laptop close | Credential brokering needed |

Cloud credential pattern: git credentials never enter the sandbox. A proxy validates a scoped token and the operation (for example, push only to the configured branch), then attaches the real token. https://www.anthropic.com/engineering/claude-code-sandboxing

Simon Willison's three options for unattended agents: sandbox it, run it on someone else's computer, or accept the risk ("most people choose option 3"). Scope credentials to staging and cap budgets. https://simonwillison.net/2025/Sep/30/designing-agentic-loops/

---

## 2. Key essays and findings

- **Cognition, "Don't Build Multi-Agents" (June 2025).**
  - Principles: "Share context, and share full agent traces" and "Actions carry implicit decisions."
  - Default to a single-threaded linear agent, plus a compression model for long histories.
  - Flappy Bird failure: two subagents split the task, one drifted to a Mario-style background and the bird didn't move like Flappy Bird's.
  - Praised Claude Code's narrow, non-parallel, question-answering subagents.
  - https://cognition.com/blog/dont-build-multi-agents
- **Cognition, "Multi-Agents: What's Actually Working" (April 2026).**
  - What works: read-only subagents; a generator-verifier reviewer with a clean context (Devin Review finds about 2 bugs per PR, 58% of them severe); a cross-vendor "smart friend" model; manager/child delegation through an internal MCP.
  - What fails: a weak primary with a strong advisor, because "quality ceiling was set by the primary"; parallel-writer swarms.
  - https://cognition.com/blog/multi-agents-working
- **Anthropic multi-agent research system.**
  - Opus lead with Sonnet workers: +90.2% over a single agent.
  - Token usage explained 80% of performance variance on BrowseComp.
  - Agents use about 4x chat tokens; multi-agent about 15x.
  - 3+ parallel tools cut research time by up to 90%.
  - The plan is saved to memory because context is truncated past 200K tokens.
  - Agents resume from checkpoints; rainbow deploys keep running agents alive.
  - Coding is a poor fit.
  - https://www.anthropic.com/engineering/multi-agent-research-system
- **Anthropic, "Building effective agents."**
  - Workflows: chaining, routing, parallelization, orchestrator-workers, evaluator-optimizer.
  - Simplicity first; design the agent-computer interface; poka-yoke tools (absolute paths fixed SWE-bench errors).
  - https://www.anthropic.com/research/building-effective-agents
- **Anthropic, "Effective context engineering."**
  - Context rot and the "attention budget."
  - Techniques: compaction (maximize recall first), tool-result clearing, structured notes, subagents returning 1,000 to 2,000-token summaries, just-in-time retrieval.
  - https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents
- **Anthropic, "Effective harnesses for long-running agents."**
  - An initializer agent writes `init.sh`, a progress file, a JSON feature list (200+ items, all failing) and an initial git commit.
  - The coding agent does one feature per session, starts each session with a startup routine and end-to-end checks, and verifies in a browser.
  - JSON is used because the model is less likely to tamper with it than with Markdown.
  - https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents
- **Anthropic, "think" tool.** A mid-task scratchpad: τ-bench airline 0.370 → 0.570 with a tuned prompt; +1.6% on SWE-bench. https://www.anthropic.com/engineering/claude-think-tool
- **Manus, "Context Engineering."**
  - KV-cache hit rate is "the single most important metric."
  - Input:output tokens average 100:1; cached input is 10x cheaper ($0.30 vs $3 per MTok).
  - Append-only context, deterministic serialization, no timestamps in the prefix.
  - Mask tools with logits instead of removing them; prefix tool names (`browser_`, `shell_`).
  - Use the filesystem as restorable memory; recite `todo.md` (about 50 tool calls per task); keep errors in context; vary templates to avoid few-shot ruts.
  - https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus
- **LangChain "Deep Agents".** Four parts: detailed system prompt, a no-op todo/planning tool, subagents, a filesystem. "Primarily inspired by Claude Code." https://www.langchain.com/blog/deep-agents
- **LangChain, harness engineering (Feb 2026).** Changes that took Terminal-Bench 2.0 from 52.8 to 66.5:
  - self-verification guidance in the prompt
  - PreCompletionChecklist middleware
  - LoopDetection middleware (counts edits per file)
  - reasoning sandwich xhigh → high → xhigh (xhigh alone scored 53.9% because of timeouts; high alone 63.6%)
  - environment context injection at startup
  - time-budget warnings
  - trace-analyzer skill
  - https://www.langchain.com/blog/improving-deep-agents-with-harness-engineering
- **OpenAI, "Harness engineering" (Feb 2026).**
  - About 1M lines of code with zero written by hand; about 1,500 PRs merged; 3.5 PRs per engineer per day.
  - AGENTS.md of about 100 lines used as a "map"; versioned plans in `docs/`.
  - Custom linters whose messages tell the agent how to fix the problem.
  - Per-worktree app instance plus an ephemeral logs/metrics/traces stack the agent queries with LogQL and PromQL.
  - Agent-to-agent review loop ("Ralph Wiggum Loop"); single runs of 6+ hours; background cleanup ("garbage collection") agents.
  - https://openai.com/index/harness-engineering/
- **OpenAI, "Unrolling the Codex agent loop."** See §1.3. https://openai.com/index/unrolling-the-codex-agent-loop
- **HumanLayer, 12-factor agents.**
  - Own your prompts, your context window and your control flow.
  - Tools are structured outputs; unify execution state and business state.
  - Launch / pause / resume through simple APIs; contact humans through tool calls.
  - Compact errors into context; small focused agents; trigger from anywhere.
  - The agent as a stateless reducer; pre-fetch context.
  - https://github.com/humanlayer/12-factor-agents
- **Thorsten Ball, "How to build an agent."** Under 400 lines; read_file, list_files and edit_file (string replace); "an LLM, a loop, and enough tokens." https://ampcode.com/how-to-build-an-agent
- **Simon Willison.**
  - Definition: "An LLM agent runs tools in a loop to achieve a goal." https://simonwillison.net/2025/Sep/18/agents/
  - Designing agentic loops: clear success criteria, shell over MCP, AGENTS.md examples. https://simonwillison.net/2025/Sep/30/designing-agentic-loops/
- **Geoffrey Huntley, "Ralph Wiggum."**
  - The whole technique: `while :; do cat PROMPT.md | claude-code; done`.
  - One item per loop; specs reloaded every loop; `fix_plan.md`; backpressure from tests, builds and type checks.
  - The main context schedules; subagents do search.
  - Fails toward placeholder code; greenfield projects only.
  - https://ghuntley.com/ralph/
- **mini-swe-agent.** Bash only, `subprocess.run`, linear history; >74% on SWE-bench Verified. https://github.com/SWE-agent/mini-swe-agent
- **Harness source study (11 systems, 2026).**
  - Loop sophistication does not predict benchmark score.
  - Skills now lead MCP in adoption (9/11 vs 8/11); ACP ships in 6/11.
  - Coordinator-worker appears independently in most systems.
  - "The competitive unit of the field is no longer the agent loop; it is the ecosystem surface around it."
  - https://arxiv.org/abs/2609.00006
- **Terminal-Bench / harness benchmarks.**
  - Factory Droid, Sept 2025, 58.8% (self-reported). Credited to:
    - three-tier hierarchical prompting (models "exhibit recency bias")
    - fewer tools with simpler schemas
    - environment bootstrap shown as shell output
    - tracked background processes
    - a plan tool
    - short default timeouts

    https://factory.com/news/terminal-bench
  - Warp, 52% on Terminal-Bench v0.1.1. Credited to full-terminal control of REPLs and vim, a todo list, and Sonnet 4 primary with Opus 4 planning plus fallback. Parallel tool calls on Opus did slightly worse. https://www.warp.dev/blog/terminal-bench
  - Meta-Harness (Stanford): an automatically searched harness reached #1 among Haiku 4.5 agents (37.6% vs Goose 35.5% and Terminus-KIRA 33.7%, per a secondary summary). https://arxiv.org/html/2603.28052v1
  - Droid 1.0 "Script mode" (Oct 2026): programmatic tool calling, i.e. JS run in a sandbox. Claimed 65.2% on "Terminal-Bench 4" with Opus 5.5, 17% fewer tokens than Claude Code, and a 312-tool cleanup cut from 3.1M to 61K tokens (self-reported, secondary sources only, unverified). https://www.marktechpost.com/2026/10/31/factory-droid-1-0-frontier-harness/
  - Vals.ai TB2 snapshot from June 2026: GPT 5.5 + Terminus 2 at 73.2%, Opus 4.8 at 70.0% (secondary source; the live leaderboard page didn't render). https://www.vals.ai/benchmarks/terminal-bench-2
- **METR Time Horizon 1.1 (January 2026).**
  - 50% time horizon doubles every ~196 days all-time, ~131 days since 2023, ~89 days since 2024.
  - Opus 4.5 at about 320 minutes.
  - Implication: HAL's loops must handle multi-hour autonomous runs, so budget for checkpoints, compaction and resume.
  - https://metr.org/blog/2026-1-29-time-horizon-1-1
- **Hamel Husain / Eugene Yan.** Not re-fetched this pass; their eval-first and error-analysis advice is the reasoning behind LangChain's trace-analyzer loop (unverified link).

---

## 3. Execution patterns

### 3.1 Single loop vs orchestrator-worker

**Default to a single writer thread.**
- Cognition (2025 and 2026), Anthropic ("coding is a poor fit" for multi-agent), and Pi, which ships single-agent on purpose.
- https://cognition.com/blog/multi-agents-working ; https://arxiv.org/html/2609.00006

**Use workers for:**
- read-only fan-out (search, docs, code exploration)
- an independent verifier or reviewer with a clean context
- partitioned writes in separate worktrees (`/batch` uses 5 to 30 worktree subagents)
- https://code.claude.com/docs/en/agents.md

**Worker → parent contract:**
- Return a condensed summary of 1,000 to 2,000 tokens. https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents
- In Claude Code, workers return structured notifications. https://arxiv.org/html/2609.00006
- Use Codex's fork modes (`FullHistory`, `LastNTurns(N)`) when the child needs the parent's decisions. That addresses Cognition's "share context" principle. https://arxiv.org/html/2609.00006

### 3.2 Plan-then-execute and todo lists as attention anchors

- **Todo tool as a no-op anchor:** Claude Code (TaskCreate / TaskUpdate), Deep Agents `write_todos`, Factory's plan tool, Warp's todo list, Manus `todo.md`.
- **Recitation fights lost-in-the-middle:**
  - https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus
  - https://www.langchain.com/blog/deep-agents
  - https://factory.com/news/terminal-bench
  - https://www.warp.dev/blog/terminal-bench
- **Plan mode as a permission mode:** `plan` makes edits require approval; Claude asks questions through `AskUserQuestion`. https://code.claude.com/docs/en/agent-sdk/user-input
- **Reasoning sandwich:** spend high effort on planning and verification, lower effort on implementation. https://www.langchain.com/blog/improving-deep-agents-with-harness-engineering
- **Externalize the plan to disk:** a JSON feature list, a progress file and git commits survive context resets. https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents

### 3.3 Parallelism limits

- **Inside a turn:** run read-only tools concurrently and mutating tools sequentially. https://code.claude.com/docs/en/agent-sdk/agent-loop
- **Across agents:** Claude Code defaults to 20 concurrent subagents and depth 3. https://code.claude.com/docs/en/sub-agents.md
- **Backpressure:** cap parallelism for builds and tests. Fanning out validation creates "bad form back pressure." https://ghuntley.com/ralph/
- **Cost:** multi-agent uses about 15x chat tokens. https://www.anthropic.com/engineering/multi-agent-research-system
- **Parallel tool calls can hurt:** Warp saw slight regression with them on. https://www.warp.dev/blog/terminal-bench

### 3.4 Durable execution / checkpointing

| System | Model | HITL | Fit for HAL |
|---|---|---|---|
| Temporal | Workflow = deterministic loop; Activities = LLM and tool calls; event-history replay doesn't re-call the LLM; child workflows per plan step | Signals (not covered in the post) | Heavy server; best for fleet-scale jobs. https://temporal.io/blog/of-course-you-can-build-dynamic-ai-agents-with-temporal |
| DBOS | **Library, not a server**; Postgres checkpoints; `@DBOS.workflow` / `@DBOS.step` | `DBOS.recv` with timeout / `DBOS.send` | Good model for an embedded job runner. https://www.dbos.dev/blog/durable-execution-crashproof-ai-agents |
| Restate | Journals LLM and tool results; Virtual Objects (one per key, interactions queued) for session state | Durable promise / awakeable; **the process can shut down while it waits for approval** | Good for webhook-triggered agents. Note: parallel tool calls aren't supported out of the box because replay is non-deterministic. https://restate.dev/blog/durable-ai-loops-fault-tolerance-across-frameworks-and-without-handcuffs/ |
| Inngest AgentKit | Step-durable functions, networks / routers | `waitForEvent` (unverified) | https://agentkit.inngest.com/ (unverified details) |
| Claude Code native | JSONL transcript plus `--resume`; SessionStore mirror (S3 / Redis / Postgres adapters, best-effort `append` with up to 3 tries, dedupe by `uuid`) | `defer` (process exits; resume later) | Cheapest path for the bridge. https://code.claude.com/docs/en/agent-sdk/session-storage.md |
| OpenHands / Pi / OpenCode | Event-sourced or append-only JSONL tree (parentId), movable head; log-as-queue | — | Pattern to copy for HAL's own sessions. https://arxiv.org/html/2609.00006 |

### 3.5 Human-in-the-loop approval relay

**In-process callback (`canUseTool`)**
- Answers: allow with optional `updatedInput`, deny with a message, or "approve and remember" by echoing back `suggestions`.
- The callback can stay pending forever.
- https://code.claude.com/docs/en/agent-sdk/user-input

**Out-of-process approval (`defer`)**
- A `PreToolUse` hook returns `permissionDecision: "defer"`. The run ends with `stop_reason: "tool_deferred"` and a `deferred_tool_use` field naming the pending call.
- The host collects the answer, then resumes.
- Constraints: only in `-p` mode, and only when the turn has a single tool call.
- When deciding hooks disagree, precedence is `deny` > `defer` > `ask` > `allow`.
- https://code.claude.com/docs/en/hooks.md

**MCP approver (`--permission-prompt-tool mcp__srv__tool`)**
- The tool returns exactly one text block: `{"behavior":"allow"[, "updatedInput":…]}` or `{"behavior":"deny","message":…}`.
- It must return no `structuredContent`.
- https://code.claude.com/docs/en/errors.md

**Notifications**
- A `PermissionRequest` hook can fire Slack or push notifications while Claude waits. https://code.claude.com/docs/en/agent-sdk/user-input

**Unattended runs**
- `--permission-prompts none` (or the `permissions.denyInsteadOfPrompting` setting) denies anything that would prompt and removes `AskUserQuestion`.
- Denials show up as `permission_denied` events and in `permission_denials` on the result.
- https://code.claude.com/docs/en/headless

**Server-initiated approvals (Codex app-server)**
- An approval is a JSON-RPC *request* the client must answer. This is a clean protocol model for HAL's TUI ↔ engine split. https://developers.openai.com/codex/app-server

### 3.6 Interrupt and mid-turn steering

- **Agent SDK `SDKUserMessage.priority`:**
  - `next` (default): Claude reads the message after the current tool calls finish.
  - `later`: held until the turn ends, then sent as a new turn.
  - `now` with `origin: {kind:"human"}`: running shell commands, subagents, MCP calls and WebFetch move to the background and Claude reads the message immediately (v2.1.286+). Otherwise `now` interrupts the turn.
  - https://code.claude.com/docs/en/agent-sdk/typescript.md
- **`interrupt()`:** ends the response with `error_during_execution` and keeps the session open. With the `interrupt_receipt_v1` capability it returns the messages that were pending. https://code.claude.com/docs/en/agent-sdk/streaming-vs-single-mode.md
- **Signals:** SIGINT ends the turn cleanly. SIGTERM exits with code 143, leaves the turn unfinished and kills the Bash process tree. `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1` continues the turn on resume. https://code.claude.com/docs/en/headless
- **`shouldQuery:false`:** injects context without spending a model call. https://code.claude.com/docs/en/agent-sdk/typescript.md
- **Pi:** the loop is built around steering queues. https://arxiv.org/html/2609.00006

### 3.7 Hooks (Claude Code event surface)

**Events**
- `SessionStart`, `Setup`, `UserPromptSubmit`, `UserPromptExpansion`, `PreToolUse`, `PermissionRequest`, `PermissionDenied`
- `PostToolUse`, `PostToolUseFailure`, `PostToolBatch`, `Notification`, `MessageDisplay`
- `SubagentStart/Stop`, `TaskCreated/Completed`, `Stop`, `StopFailure`, `TeammateIdle`, `InstructionsLoaded`
- `ConfigChange`, `CwdChanged`, `FileChanged`, `WorktreeCreate/Remove`, `Pre/PostCompact`, `Pre/PostModelSwitch`, `Elicitation(Result)`, `SessionEnd`

**Handler types:** `command`, `http`, `mcp_tool`, `prompt` (single-turn model judge), `agent` (experimental).

**Semantics**
- Exit code 2 blocks; exit code 1 is a non-blocking error.
- A Stop hook with `decision:block` keeps Claude working. This is how to build a pre-completion checklist.
- `asyncRewake` wakes Claude when the hook exits 2.
- https://code.claude.com/docs/en/hooks.md

**Codex** mirrors Claude Code's hook event names and adds `PostCompact`. https://arxiv.org/html/2609.00006

### 3.8 Compaction strategies (pick deliberately)

| Harness | Trigger | Keeps |
|---|---|---|
| Claude Code | Near the limit, with a 13K-token buffer | Summary plus up to 5 restored files (50K tokens) [2] |
| Codex | `model_auto_compact_token_limit` | Server-side `/responses/compact` item list [7] |
| Gemini CLI | At 50% of the limit | Newest 30% verbatim [2] |
| OpenCode | Near the input limit | Incremental summary merged with the previous one; last 2 user turns; prune protects 40K [2] |
| Pi | Window − 16K | 20K recent; summaries merged iteratively; a hook can veto [2] |
| Hermes | 50% − max_tokens | Rotates to a child session (parent_session_id); no history lost [2] |
| Amp | Handoff to a new thread with a goal instead of summarizing (sources conflict) [20] | — |

Advice:
- Put persistent rules in CLAUDE.md, because it is re-injected after compaction. Use a `PreCompact` hook to archive the full transcript. https://code.claude.com/docs/en/agent-sdk/agent-loop
- Tool-result clearing is the "safest lightest touch" form of compaction. https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents

---

## 4. Driving Claude Code programmatically (current flags, verified 2026-12-01)

### 4.1 Core invocation

```bash
claude -p \
  --input-format stream-json --output-format stream-json --verbose \
  --include-partial-messages --replay-user-messages \
  --permission-mode default --permission-prompt-tool mcp__hal__approve \
  --mcp-config ./hal-mcp.json --strict-mcp-config \
  --append-system-prompt-file ./hal.md \
  --max-budget-usd 5 --max-turns 200 \
  --session-id <uuid> | --resume <id|path.jsonl> [--fork-session] \
  [--bare] [--worktree name] [--forward-subagent-text] [--json-schema '{…}']
```

| Flag | Meaning (from the CLI reference) |
|---|---|
| `-p/--print` | Non-interactive; exit code 0 on success. Since v2.1.302 starts in Manual mode. Rejects `--bg`. |
| `--output-format text\|json\|stream-json` | `json` includes `total_cost_usd`, `session_id`, `structured_output`. |
| `--input-format text\|stream-json` | Bidirectional streaming. Lets you queue messages mid-turn. |
| `--include-partial-messages` | `stream_event` deltas (needs stream-json + `--verbose`). |
| `--replay-user-messages` | Echoes stdin user messages back for acknowledgement. |
| `--permission-mode` | `default\|manual\|acceptEdits\|plan\|auto\|dontAsk\|bypassPermissions` |
| `--permission-prompt-tool` | MCP tool that answers prompts. Claude Code waits up to `MCP_TIMEOUT` (30 s) for the server to connect. |
| `--permission-prompts host\|none` | `none` denies anything that would prompt (v2.1.259+). |
| `--allowedTools / --disallowedTools / --tools` | Rule syntax `Bash(git diff *)`. `--tools` restricts the available tool set. |
| `--resume / --continue / --fork-session / --session-id` | `--resume` accepts an ID or a `.jsonl` path and works across directories. `--continue` skips `-p` and SDK sessions. |
| `--no-session-persistence` | Ephemeral run. |
| `--max-turns / --max-budget-usd` | Caps (print mode). The budget includes subagents. |
| `--json-schema` | Validated `structured_output`. |
| `--agents <json\|file>` | Define subagents at launch. |
| `--bare` | Skips discovery of hooks, skills, plugins, MCP, CLAUDE.md and auto memory. Needs `ANTHROPIC_API_KEY`. Recommended for scripts; will become the default for `-p`. Hooks do NOT run. |
| `--forward-subagent-text` | Emits subagent text and thinking blocks with `parent_tool_use_id` set. |
| `--worktree/-w` | Isolated git worktree. |
| `--bg` | Background agent under the supervisor (not with `-p`). |
| `--fallback-model a,b` | Fallback chain when the primary model is overloaded. |
| `--effort low…max` | Reasoning effort. |

Sources: https://code.claude.com/docs/en/cli-reference ; https://code.claude.com/docs/en/headless

### 4.2 Stream events to handle

| Event | What to do with it |
|---|---|
| `system/init` | Model, tools, `mcp_servers`, `mcp_server_errors`, `plugins`, `plugin_errors`, and the `capabilities` array. Feature-detect from `capabilities` instead of version strings (for example `interrupt_receipt_v1`). |
| `assistant` / `user` | Carry `parent_tool_use_id` for subagent nesting. |
| `stream_event` | Text deltas. |
| `system/api_retry` | Includes `attempt`, `retry_delay_ms`, and `error` (one of `rate_limit\|overloaded\|…`). |
| `system/compact_boundary` | Compaction happened. |
| `permission_denied` | A call was denied. |
| `result` | Can be followed by task notifications that start another turn. **Find each result by type; don't exit on the first one.** |

Source: https://code.claude.com/docs/en/headless

### 4.3 Gotchas

- Without `--bare`, `-p` loads the project's `.claude/settings.json` hooks and `.mcp.json` servers **even in untrusted folders**, with no trust dialog. https://code.claude.com/docs/en/headless
- A `-p` run waits up to 10 minutes (`CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`) for background work before exiting. https://code.claude.com/docs/en/headless
- Piped stdin is capped at 10MB. Pass large inputs as file paths. https://code.claude.com/docs/en/headless
- `defer` is ignored when the turn has more than one tool call. When resuming a deferred session, pass `--permission-mode` again. https://code.claude.com/docs/en/hooks.md

### 4.4 Agent SDK vs shelling out

**Use the SDK (TS `@anthropic-ai/claude-agent-sdk`, Python `claude-agent-sdk`) if HAL's engine is TS or Python.** It gives you:
- `canUseTool` with an `AbortSignal`
- in-process hook callbacks
- `interrupt()`, `setPermissionMode()`, `getContextUsage()`, `stopTask()`, `reinitialize()` after a transport gap
- `prewarm()` and spare processes for zero-spawn latency
- `SessionStore` for multi-host resume
- custom in-process MCP tools via `createSdkMcpServer`
- The SDK bundles a native Claude Code binary, so no separate install is needed.

https://code.claude.com/docs/en/agent-sdk/typescript.md ; https://code.claude.com/docs/en/agent-sdk/agent-loop

**Shell out to `claude -p` with stream-json if HAL's core is Rust or Go.**
- Host an MCP server that exposes `approve`, and pass it with `--permission-prompt-tool`.
- Or use `defer` hooks for asynchronous approval.
- The SDK's internal control channel (initialize / interrupt / can_use_tool control requests over stdio) is not documented as a stable public wire protocol, so don't reimplement it. Prefer documented flags, or run a thin TS sidecar on the SDK (unverified that it's unstable; inferred from docs that mention only an `initialize` control request).

---

## 5. Terminal UI performance

**Ink (React reconciler for terminals)**
- Used by Claude Code and Gemini CLI. Gemini CLI's use of Ink is unverified.
- Classic Ink redraws the whole dynamic region, which causes flicker and scroll-jumps. Claude Code's issue #769 has been open since April 2025 with about 300 reactions. A community comment blames whole-viewport redraws.
- https://github.com/anthropics/claude-code/issues/769

**Claude Code's fix is a second renderer ("fullscreen", default for new users since May 2026). It:**
- draws on the alternate screen buffer
- keeps only visible messages in the render tree, so memory stays flat
- writes only changed cells
- probes for synchronized output at startup (tmux ≤3.6 lacks it, so flicker under tmux)
- falls back to full repaint for ConPTY hosts (`CLAUDE_CODE_ALT_SCREEN_FULL_REPAINT`)
- provides an escape hatch: transcript mode `[` dumps everything to native scrollback, `v` opens it in `$EDITOR`
- has a "jump to bottom" button with a new-message count, and pauses auto-follow while you're scrolled up

https://code.claude.com/docs/en/fullscreen.md

**Ratatui (Rust; immediate mode)**
- Double buffer: each draw diffs the current frame against the previous one, writes the diff, then swaps buffers.
- Codex's TUI is believed to use ratatui; the crate listing was truncated, so unverified.
- https://ratatui.rs/concepts/rendering/under-the-hood/

**Bubble Tea v2 (Go)**
- New "Cursed Renderer".
- v2.1.2: "no longer redraws when there's nothing to draw"; the frame ticker stops when idle.
- https://github.com/charmbracelet/bubbletea/releases

**OpenCode**
- Abandoned Go/Bubble Tea for **OpenTUI** (Zig core with a C ABI, a SolidJS/React reconciler on Bun FFI) in 1.0, citing "performance and capability issues." The new TUI talks to the same HTTP/SSE server.
- https://newreleases.io/project/github/sst/opencode/release/v1.0.0 ; https://github.com/sst/opentui

**Textual (Python)**
- Segment-based compositor (handles wide characters); updates only changed regions; one pass to escape codes.
- A spatial-map grid (100 × 20 tiles) makes scroll cost independent of widget count.
- https://textual.textualize.io/blog/2024/12/12/algorithms-for-high-performance-terminal-apps/

**Recommendations for HAL** (design inferences, not sourced claims):
1. Decouple the token stream from paint. Accumulate deltas into a model and paint on a fixed frame clock (about 30 to 60 fps, idle at 0), as the Bubble Tea and Claude Code renderers do.
2. Wrap each frame in synchronized output (DEC mode 2026) when the terminal supports it.
3. Use the alt screen with a virtualized transcript, plus an explicit "dump to scrollback" command.
4. Freeze completed markdown and diff blocks and re-render only the streaming tail.
5. Compute diff hunks and syntax highlighting off the paint path and cache them per tool-call ID.
6. Keep the engine headless (server or app-server protocol) so the TUI, IDE, web and the job runner are all clients. OpenCode, Codex and Goose all do this.

---

## 6. → HAL execution blueprint

### 6.1 Architecture

```
            ┌─────────── clients ────────────┐
 TUI (Ratatui/Bubble Tea/Ink-fullscreen) · Web · Webhook ingress · Scheduler · CLI one-shot
            └───────────────┬────────────────┘
          JSON-RPC (stdio/WS) — thread/turn/item + server-initiated approval requests (Codex app-server shape)
                            │
                    ┌──── HAL engine ────┐
                    │ Session store: append-only event log (JSONL/SQLite), id/parentId tree → resume/fork/rewind
                    │ Turn runner (state machine below)       │
                    │ Policy engine: rules → hooks → classifier → human (relay)       │
                    │ Model router: local (Ollama/llama.cpp) ↔ Claude; escalation rules│
                    │ Tool host: fs/edit, shell(sandboxed), browser/computer, MCP     │
                    │ Sherpa manager (subagents)  ·  Job runner (durable)             │
                    │ Backends: native loop | Claude Code bridge (Agent SDK / claude -p)│
                    └───────────────────────────────────────────────────────────────┘
```

### 6.2 Turn loop (pseudocode)

```python
def run_turn(session, user_msg):
    log.append(UserMsg(user_msg))                      # append-only; durable before model call
    plan_anchor_refresh(session)                       # todo list re-injected at tail (Manus recitation)
    while True:
        if budget.exceeded() or turns.exceeded(): return finish("error_max_*")
        ctx = build_context(session)                   # stable prefix: system+tools fixed for session; deltas appended
        if ctx.tokens > compact_threshold: ctx = compact(session)   # PreCompact hook; archive full log
        resp = model_router.call(ctx, effort=effort_for_phase(session.phase))   # reasoning sandwich
        log.append(resp)                               # journal LLM result (durable step)
        calls = resp.tool_calls
        if not calls:
            if stop_hooks.block(session): log.append(SystemNote(stop_hooks.reason)); continue  # pre-completion checklist
            return finish("success")
        for batch in partition(calls, key=lambda c: c.read_only):         # read-only concurrent, writes serial
            decisions = [policy.decide(c) for c in batch]                  # allow/deny/ask/defer
            if any(d.ask for d in decisions):
                await relay.request_approval(...)                          # server-initiated RPC; may suspend+persist
            results = run(batch, sandbox=profile_for(c))                   # bwrap+seccomp+proxy
            log.append(results)                                            # errors kept verbatim (compact form)
        loop_detector.check(session)                   # same-file edit count / identical calls → inject nudge or ask
        drain_steering_queue(session)                  # priority now/next/later semantics
```

### 6.3 Turn state machine

```
IDLE → PREPARING(context build, compaction?) → STREAMING(model) → 
  ├─ no tools → VERIFYING(stop hooks/checklist) → DONE | back to PREPARING
  └─ tools   → GATING(policy per call) → [AWAITING_APPROVAL (persisted; may SUSPEND process)] → 
               EXECUTING(read-only parallel | mutating serial; background-able) → RECORDING → PREPARING
Any state --interrupt(now)--> INTERRUPTING → (background running tools) → PREPARING with steering msg
Any state --SIGTERM--> PERSIST+KILL_TREE → SUSPENDED (resumable)
Error paths: API_RETRY(backoff, emit event) · TOOL_ERROR(keep in ctx) · BUDGET/TURN_LIMIT → DONE(error_*)
```

Sources for the states:
- `api_retry`, `tool_deferred`, interrupt semantics: https://code.claude.com/docs/en/headless ; https://code.claude.com/docs/en/hooks.md
- `priority` semantics: https://code.claude.com/docs/en/agent-sdk/typescript.md

### 6.4 Sherpa (subagent) policy

1. **One writer per worktree.** Sherpas that write get `isolation: worktree` and a disjoint file set; the parent merges. https://code.claude.com/docs/en/sub-agents.md ; https://cognition.com/blog/multi-agents-working
2. **Default sherpa = read-only** (search, docs, log triage, web). It returns a summary of at most about 2,000 tokens, and the full transcript goes to disk. https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents
3. **Context transfer is explicit.** Choose fresh, fork-full, or fork-last-N per spawn (Codex `SpawnAgentForkMode`). https://arxiv.org/html/2609.00006
4. **Verifier sherpa** with a clean context reviews the diff against the spec before "done", and its findings are filtered against user instructions. https://cognition.com/blog/multi-agents-working
5. **Limits:** concurrency ≤ cores and rate limit (Claude Code defaults: 20 concurrent, depth 3; HAL should start at 4 to 8 and depth 2). Budget is shared across the tree. https://code.claude.com/docs/en/sub-agents.md ; https://code.claude.com/docs/en/agent-sdk/agent-loop
6. **Local models + escalation:**
   - Local models suit sherpa roles: routing, read-only search summarization, title and commit messages, compaction drafts, classifier pre-filter.
   - **The primary writer should be the strongest model.** A weak primary with a smart advisor capped quality ("quality ceiling was set by the primary").
   - Escalate as a *capability router*: send planning, ambiguous edits and repeated failures to Claude.
   - https://cognition.com/blog/multi-agents-working
7. **Background sherpas can't prompt.** Their would-be prompts surface in the parent UI tagged with the sherpa's name, or resolve to deny when unattended. https://code.claude.com/docs/en/sub-agents.md ; https://arxiv.org/html/2609.00006

### 6.5 Permission / approval architecture

Layered, deny-wins, decided per call:
1. **Static rules** (allow/ask/deny with tree-sitter-parsed shell prefixes, last-match or deny-precedence). https://opencode.ai/docs/agents/ ; https://arxiv.org/html/2609.00006
2. **Hooks** (pre-tool, exit code 2 or JSON decision; HTTP hooks for org policy). https://code.claude.com/docs/en/hooks.md
3. **Sandbox auto-allow:** commands that stay inside the sandbox profile don't prompt (84% fewer prompts). https://www.anthropic.com/engineering/claude-code-sandboxing
4. **Classifier ("auto")** for boundary crossings. It sees only user messages and tool calls, not tool outputs, and fails closed. https://www.anthropic.com/engineering/claude-code-auto-mode ; https://arxiv.org/html/2609.00006
5. **Human relay** as a server-initiated request to whichever client is attached (TUI, phone, Slack). If nobody is attached, persist the request and suspend (`defer` semantics), so the process can exit. https://developers.openai.com/codex/app-server ; https://code.claude.com/docs/en/hooks.md
6. **Grants are scoped:** once, this session, or persisted rule. An allow can carry a modified input. https://code.claude.com/docs/en/agent-sdk/user-input
7. **Unattended jobs** run with "prompts=none": deny and tell the model not to retry. https://code.claude.com/docs/en/headless

### 6.6 Sandbox choice for Linux

**Interactive / local (default)**
- bubblewrap (mount ns, read-only root, writable workspace and tmp) + seccomp (block `connect`/`bind` unless proxied; block AF_UNIX creation) + `no_new_privs` + userns netns + a host HTTP/SOCKS proxy with a domain allowlist (deny wins; resolve DNS only after the allow decision).
- Reuse `@anthropic-ai/sandbox-runtime` or study `codex-rs/linux-sandbox` and `network-proxy` rather than writing your own.
- Add deny-read for `~/.ssh`, `~/.aws`, `~/.config/gh` etc. Both vendors leave broad reads on by default, which is a known exfiltration gap.
- https://openai.com/index/inside-the-codex-sandbox/ ; https://code.claude.com/docs/en/sandboxing

**Background, scheduled and webhook jobs, or untrusted inputs**
- microVM (Firecracker) or gVisor container per job, with a credential-brokering proxy (git push gated to a branch).
- https://geminicli.com/docs/cli/sandbox/ ; https://www.anthropic.com/engineering/claude-code-sandboxing

**Browser / computer use**
- Run in a separate VM or container with its own network policy. Treat page content as prompt injection.
- Manus-style per-task VM (unverified for Manus specifically).

**MCP servers**
- Wrap them in the same sandbox. Codex notes they are unsandboxed by default. https://openai.com/index/inside-the-codex-sandbox/

### 6.7 Claude Code bridge

- **Preferred: an Agent SDK sidecar (TypeScript).** One process per HAL thread, started with `prewarm()`. It maps:
  - `canUseTool` → HAL relay
  - SDK hooks → HAL policy engine
  - `priority` → HAL steering
  - `interrupt()`
  - `SessionStore` → HAL's session DB
  - `--forward-subagent-text`-equivalent options to render sherpas

  The SDK bundles the Claude Code binary. https://code.claude.com/docs/en/agent-sdk/typescript.md ; https://code.claude.com/docs/en/agent-sdk/session-storage.md
- **Fallback: raw CLI** using the §4.1 invocation.
  - Approvals through a HAL-hosted MCP `approve` tool (`--permission-prompt-tool`), or `defer` hooks plus `--resume` for asynchronous approvals.
  - Parse `system/init.capabilities` to feature-detect.
  - Treat `result` as per-turn, not end-of-process.
  - https://code.claude.com/docs/en/headless ; https://code.claude.com/docs/en/hooks.md
- **Isolation:**
  - Run with `--bare` plus explicit `--settings`, `--mcp-config` and `--agents` so repo-provided hooks and MCP don't run silently. Note that hooks then come only from SDK callbacks, not files.
  - Run in a HAL-managed worktree (`--worktree`, or set `cwd`).
  - Set `CLAUDE_CONFIG_DIR` per job to keep transcripts private.
  - https://code.claude.com/docs/en/headless ; https://code.claude.com/docs/en/agent-sdk/session-storage.md
- **Limits:** `--max-budget-usd` (counts subagents; may overshoot by one response) and `--max-turns`. Map them to HAL quotas. https://code.claude.com/docs/en/agent-sdk/agent-loop

### 6.8 Job runner (batch, background, scheduled, webhooks)

Model it on DBOS (library, not server) or Restate (journal + suspend). Don't run Temporal until HAL goes multi-host.
- https://www.dbos.dev/blog/durable-execution-crashproof-ai-agents
- https://restate.dev/blog/durable-ai-loops-fault-tolerance-across-frameworks-and-without-handcuffs/

```
jobs(id, kind{interactive|batch|cron|webhook}, spec, state{queued|running|awaiting_approval|suspended|done|failed},
     session_id, worktree, sandbox_profile, budget_usd, deadline, idempotency_key, lease_owner, lease_expiry)
steps(job_id, seq, type{llm|tool|approval|subjob}, input_hash, output, status)   # journal; replay skips completed
```

- **Every LLM call and every side-effecting tool call is a journaled step.**
  - On crash, replay from the journal without re-calling the LLM.
  - Side-effecting tools need idempotency keys.
  - https://temporal.io/blog/of-course-you-can-build-dynamic-ai-agents-with-temporal
- **Approval is a durable await.** The process can exit, and a webhook or TUI answer resumes the job (Restate awakeable, DBOS `recv`, Claude Code `defer`).
- **Leases with heartbeats.** A supervisor restarts stuck jobs and resumes interrupted turns, as Claude Code agent view does. https://code.claude.com/docs/en/agent-view.md
- **Background processes the agent spawns** (dev servers) are tracked per job and reaped on completion. Use short default timeouts. https://factory.com/news/terminal-bench
- **Cron and webhooks** enqueue jobs with the "prompts=none" policy, a capped budget and a fresh worktree. Results are delivered as artifacts plus a summary. https://code.claude.com/docs/en/headless
- **Deploys:** rainbow-style, so in-flight jobs finish on the old version. https://www.anthropic.com/engineering/multi-agent-research-system

### 6.9 Ranked 20 execution best practices

1. **Own the loop, keep it small, and journal everything.** Hand-rolled loop, append-only event log, no agent framework. https://arxiv.org/abs/2609.00006 ; https://github.com/humanlayer/12-factor-agents
2. **Treat the harness as the main lever; measure it.** Run Terminal-Bench / Harbor-style evals plus trace analysis for each harness change. https://www.langchain.com/blog/improving-deep-agents-with-harness-engineering ; https://factory.com/news/terminal-bench
3. **Keep a stable prefix and an append-only context** for KV-cache hits. Never change tools or system prompt mid-session; append the change as a message instead. https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus ; https://openai.com/index/unrolling-the-codex-agent-loop
4. **One writer thread; parallelize only reads and verification.** https://cognition.com/blog/multi-agents-working ; https://www.anthropic.com/engineering/multi-agent-research-system
5. **Sandbox first (FS + network together), then prompt.** Cuts prompts 84% and makes autonomy safe. https://www.anthropic.com/engineering/claude-code-sandboxing ; https://openai.com/index/inside-the-codex-sandbox/
6. **Layered permissions (rules → hooks → classifier → human), deny wins, fail closed.** https://arxiv.org/html/2609.00006 ; https://www.anthropic.com/engineering/claude-code-auto-mode
7. **Make approvals asynchronous and durable** (suspend and resume, not a blocked process). https://code.claude.com/docs/en/hooks.md ; https://restate.dev/blog/durable-ai-loops-fault-tolerance-across-frameworks-and-without-handcuffs/
8. **Exact unique-string-replace edits, with per-model formats** (`apply_patch` for GPT) and a fuzzy cascade only for recovery. https://arxiv.org/html/2609.00006 ; https://aider.chat/docs/more/edit-formats.html
9. **A todo/plan tool re-injected near the tail** as an attention anchor. https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus ; https://www.langchain.com/blog/deep-agents
10. **Backpressure: the agent must run tests, builds and typechecks itself; block "done" with a Stop-hook checklist.** https://ghuntley.com/ralph/ ; https://www.langchain.com/blog/improving-deep-agents-with-harness-engineering
11. **Clean-context verifier/reviewer before completion.** https://cognition.com/blog/multi-agents-working ; https://openai.com/index/harness-engineering/
12. **Subagents return compressed summaries (≤2K tokens) and write details to files.** https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents
13. **Externalize state to disk:** progress file, JSON feature list, git commits per unit of work. https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents
14. **Keep errors in context, in compact form; detect doom loops** (edits per file, identical calls). https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus ; https://www.langchain.com/blog/improving-deep-agents-with-harness-engineering ; https://arxiv.org/html/2609.00006
15. **Bootstrap environment context at session start** (cwd tree, toolchains, OS), shown as shell output. https://factory.com/news/terminal-bench ; https://www.langchain.com/blog/improving-deep-agents-with-harness-engineering
16. **Few tools with simple schemas; poka-yoke the arguments** (absolute paths). https://factory.com/news/terminal-bench ; https://www.anthropic.com/research/building-effective-agents
17. **Reasoning budget by phase** (high for plan and verify, lower for implementation) plus time-budget warnings. https://www.langchain.com/blog/improving-deep-agents-with-harness-engineering
18. **Steerable turns:** mid-turn queueing with now/next/later priority; interrupt keeps the session; background long tools instead of killing them. https://code.claude.com/docs/en/agent-sdk/typescript.md ; https://code.claude.com/docs/en/agent-sdk/streaming-vs-single-mode.md
19. **Worktree per parallel task plus per-worktree app and observability instances** the agent can query. https://openai.com/index/harness-engineering/ ; https://code.claude.com/docs/en/agents.md
20. **Headless engine with a typed client protocol; renderer decoupled from the stream** (alt-screen, virtualized, cell-diff, synchronized output). https://developers.openai.com/codex/app-server ; https://code.claude.com/docs/en/fullscreen.md ; https://ratatui.rs/concepts/rendering/under-the-hood/

---

## 7. Gaps / follow-ups

The web-search budget ran out, so these need a second pass:
- **Verify:**
  - Cursor agent sandbox and permission internals
  - Manus VM architecture
  - Amp's current compaction-vs-handoff behaviour and its Oracle model
  - Roo Orchestrator
  - Goose permission and sandbox model
  - Inngest AgentKit HITL API
  - the live Terminal-Bench 2.x leaderboard (the page renders client-side)
  - Hamel Husain / Eugene Yan agent-eval posts
  - Claude Code's official statement on classic-renderer flicker numbers
- **Still to extract:** the 18 recommendations and the 90-line minimum-viable-harness scaffold in arXiv 2609.00006 (the full HTML is 295K characters and those sections weren't reached). Worth reading in full: https://arxiv.org/html/2609.00006
