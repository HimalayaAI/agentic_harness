# 05 — Performance, Context Management & Cost

Track: latency, cost, quality-per-token for HAL (Claude managed/own keys + local GPU models, ask-before-escalate routing).
Research date: 2026-12-01. "Docs (fetched 2026-12-01)" = page fetched live today from platform.claude.com; those pages carry no per-page date, so the fetch date is the date of record. Claims I could not confirm from a primary source are marked **(unverified)**.

---

## 1. Claude API — current facts that drive HAL design

### 1.1 Model lineup & prices (USD / MTok)

Source: Pricing — https://platform.claude.com/docs/en/about-claude/pricing (fetched 2026-12-01)

| Model (ID) | Input | 5m write | 1h write | Cache read | Output | Batch in/out | Notes |
|---|---|---|---|---|---|---|---|
| Fable 5.2 (`claude-fable-5-2`) | 8 | 10 | 16 | 0.20 (0.025×) | 40 | 4 / 20 | thinking always on; fast mode $16/$80 |
| Opus 5.5 (`claude-opus-5-5`) | 4 | 5 | 8 | 0.20 (0.05×) | 20 | 2 / 10 | default effort **medium**; fast mode $8/$40 |
| Sonnet 5.5 (`claude-sonnet-5-5`) | 2 | 2.50 | 4 | 0.10 (0.05×) | 10 | 1 / 5 | default effort high |
| Haiku 5.5 (`claude-haiku-5-5`) ≤100K prompt | 0.10 | 0.125 | 0.20 | 0.01 | 0.50 | 0.05 / 0.25 | default effort medium |
| Haiku 5.5 >100K prompt | 0.50 | 0.625 | 1 | 0.05 | 2.50 | 0.25 / 1.25 | whole request repriced if prompt (incl. cache reads) >100K |

- All four have 1M context; 1M context billed at standard rate (no long-context premium) except Haiku 5.5's 100K step. Docs, Pricing (fetched 2026-12-01).
- `inference_geo: "us"` = 1.1× on every token category. Docs, Pricing (fetched 2026-12-01).
- Tokenizer since Opus 4.7 produces ~30% more tokens for the same text; always count with the target model ID. Docs, Pricing + Token counting (fetched 2026-12-01).
- Tool-use system prompt overhead: 286 tokens on Opus 5.5 / Sonnet 5.5 / Haiku 5.5; bash tool +325; text editor +974 tokens. Docs, Pricing (fetched 2026-12-01).
- Web search $10/1K searches; web fetch no surcharge (cap with `max_content_tokens`; avg page ~2.5K tokens). Docs, Pricing (fetched 2026-12-01).
- API-behaviour deltas that matter for a harness (Claude API skill reference, cached 2026-11-03, consistent with docs fetched today): Opus 5.5 and Sonnet 5.5 reject `thinking: disabled` (400) and forced `tool_choice` `any`/`tool` (400) — use `auto` + `strict: true`; Sonnet 5.5's "thinking off" is `thinking: {type: "between_tools"}` (only at effort ≤ high); no assistant prefill on any current model.

### 1.2 Prompt caching (the #1 lever)

Sources: Prompt caching — https://platform.claude.com/docs/en/build-with-claude/prompt-caching (fetched 2026-12-01); Pricing (fetched 2026-12-01); Cost-optimization guide — https://platform.claude.com/docs/en/about-claude/models/optimizing-for-cost-and-intelligence (fetched 2026-12-01).

- **Prefix match**, render order `tools → system → messages`; any byte change at position N invalidates every breakpoint ≥ N.
- **Min cacheable prefix:** 512 tokens on Fable 5.2, Opus 5.5, Sonnet 5.5, Haiku 5.5 (and Fable/Mythos 5.x, Opus 5). 1,024 on Opus 4.8/Sonnet 5/Sonnet 4.6; 2,048 Opus 4.7; 4,096 Opus 4.6/4.5/Haiku 4.5. Shorter prefixes silently don't cache.
- **Breakpoints:** max 4 per request; automatic caching (top-level `cache_control`) uses one slot and moves forward each turn. 1h entries must precede 5m entries.
- **Lookback:** each breakpoint searches back ≤20 positions; consecutive `tool_use` blocks = 1 position, consecutive `tool_result` blocks = 1 position. A turn adding >20 positions (long sequential loops, many text/image blocks) silently misses → add an intermediate breakpoint ~every 15 positions.
- **TTL:** 5m default or `"ttl":"1h"`; lifetime counted from request *start*, refreshed free on every read. Write = 1.25× (5m) / 2× (1h); read = 0.1× generally, **0.05× Opus 5.5 & Sonnet 5.5**, 0.025× Fable 5.1/5.2.
- **Invalidation hierarchy:** tool defs / model switch → everything; `speed`, web-search toggle, citations toggle, system prompt → system+messages; `tool_choice`, images, thinking params, top-level `effort` → messages (and on some models tools+system). Speed change (fast↔standard) = cache miss (Fast mode docs).
- **Cache-preserving escape hatches** (current models; Claude API skill cached 2026-11-03 + docs): mid-conversation `role:"system"` messages instead of editing `system` (no beta; not on Sonnet 5); `tool_addition`/`tool_removal` blocks instead of editing `tools` (beta `mid-conversation-tool-changes-2026-07-01` / `inline-tools-2026-09-15`); per-message effort via `{"role":"system","content":[],"output_config":{"effort":…}}` (beta `mid-conversation-output-config-2026-07-01`); turn-scoped reminders with `clear_at:"next_user_message"` (beta `mid-conversation-system-clear-at-2026-08-21`) — never delete earlier copies.
- **Isolation:** caches per *workspace* on the Claude API (per org on Bedrock/Google-managed); never cross-org. → per-member workspaces = no cross-member cache sharing.
- **Concurrency:** an entry is readable only after the first response *starts streaming*; N parallel identical-prefix requests all pay full price. Fan-out pattern: send 1, await first token, then fire N−1.
- **Pre-warm:** `max_tokens: 0` request writes the cache and returns immediately, zero output billed; rejected with `stream:true`, structured outputs, forced tool_choice, top-level `compaction`, or inside Batches. Must match real traffic's `thinking`/`effort`.
- **Diagnostics:** `diagnostics: {previous_message_id: …}` on every request (beta `cache-diagnosis-2026-04-07`) names where two requests diverged (model/system/tools/messages).
- **Usage accounting:** `input_tokens` = uncached tail only. Total prompt = `input_tokens + cache_creation_input_tokens + cache_read_input_tokens`; `usage.cache_creation.ephemeral_5m_input_tokens / ephemeral_1h_input_tokens` split writes by TTL.
- **Measured (Anthropic, cost guide fetched 2026-12-01):** healthy agent loops read median **84%** of input from cache, top decile ≥94%; below ~80% look for a cache-breaker. Caching cut cost 3.3× (Opus 5.5, SWE-bench Pro), 3.1× (Sonnet 5.5), 7.3× (Sonnet 5.5 triage agent). 1h TTL break-even ≈ one >5-min pause per 30 turns; at 1-in-10 pauses the 5m-only config cost 54% more.
- **Latency:** launch post (2024-08-14) claimed up to 85% latency cut for long prompts; 100K-token book chat TTFT 11.5 s → 2.4 s; 10-turn chat ~10 s → ~2.5 s. https://www.anthropic.com/news/prompt-caching (2024-08-14; old models — treat magnitudes as indicative).
- **Rate-limit multiplier:** cache reads don't count toward ITPM (only uncached input + cache writes do) — 2M ITPM at 80% hit rate ≈ 10M total input/min. Docs, Rate limits — https://platform.claude.com/docs/en/api/rate-limits (fetched 2026-12-01).

### 1.3 Context window management features

| Feature | Shape / header | Key facts | Source |
|---|---|---|---|
| **On-demand compaction** (preferred) | `"compaction":{"type":"summarize","instructions"?}`, beta `compact-2026-09-04` | Separate request returns one signed `compaction` block (`stop_reason:"compaction"`); you put it **first** in `messages` and drop the summarized messages. Uses request's model/system/tools/thinking; `max_tokens` caps the summary call (allow several K). `instructions` ≤16,384 chars **replaces** default prompt. Billed in `usage.iterations`. Can't combine with `context_management` on the same request. Images/docs/fetched URLs in summarized range are lost. Not with message threads. | https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand (fetched 2026-12-01) |
| **Keep-tail** | no param — you choose the cut; send only older turns to the compaction call, then `[block, …kept turns]` | Cut between a reply and the next user message, never splitting tool_use/tool_result; kept turns keep thinking valid if system/tools unchanged. | https://platform.claude.com/docs/en/build-with-claude/compaction-keep-recent-turns (fetched 2026-12-01) |
| **Background compaction** | same block, requested while work continues; swap in when it arrives | Turns taken after the compaction request follow the block unchanged. | Compaction overview https://platform.claude.com/docs/en/build-with-claude/compaction (fetched 2026-12-01) |
| **Threshold compaction** | `context_management.edits:[{"type":"compact_20260112","trigger":{"type":"input_tokens","value":N},"pause_after_compaction"?, "instructions"?}]`, beta `compact-2026-01-12` | Default trigger 150K, **min 50K**; runs inside the request that crosses it (adds latency to that turn); recent turns not kept verbatim unless you pause and reinsert. Put `cache_control` on the compaction block and at end of system. | https://platform.claude.com/docs/en/build-with-claude/compaction-threshold (fetched 2026-12-01) |
| **Context editing** | beta `context-management-2025-06-27`; `clear_tool_uses_20250919` (trigger default 100K input tokens, keep 3 tool uses, `clear_at_least`, `exclude_tools`, `clear_tool_inputs`), `clear_thinking_20251015` (keep N thinking turns or `"all"`; list first) | Server-side only, client history untouched; each clear invalidates the cache from that point and costs a re-write → use `clear_at_least`. Pairs with memory tool (auto warning before clearing). `count_tokens` returns pre/post counts. | https://platform.claude.com/docs/en/build-with-claude/context-editing (fetched 2026-12-01) |
| **Message threads** | `thread:{type:"create"|"continue"}`, beta `message-threads-2026-08-12` | Server holds the conversation (expires 5 min after last request); continue sends only new messages → smaller requests, lower/steadier TTFT, same price. Fixed fields (model, thinking, output_config, tools…) must not change. **No on-demand compaction, most context editing, batches, token counting.** Best-effort: keep own copy & replay on `thread_not_found`. | Claude API skill `shared/message-threads.md` (cached 2026-11-03) |

Measured (Anthropic cost guide, fetched 2026-12-01): compaction trigger at **90K instead of 150K → 70% less cost per request** (10K-token turns); long run: compaction −32%, client pruning −39%; short run: context editing **+73%** cost; context editing changed nothing on the long run. → Context editing is a *window* tool, not a savings tool.

Preserved thinking (Opus 5.5, Sonnet 5.5, Haiku 5.5, Fable 5.1/5.2): thinking blocks are bound to model+conversation; any client-side edit of `system`, `tools`, or earlier messages invalidates later thinking (and on enforced accounts — all accounts on Fable 5.2, accounts created ≥2026-08-31 on Opus/Sonnet 5.5 — is rejected unless `prefix_mismatch_behavior:"drop_block"`). Server-side clearing/compaction don't count as edits. **HAL's history must be append-only.** Claude API skill (cached 2026-11-03); https://platform.claude.com/docs/en/build-with-claude/preserved-thinking (not re-fetched — (unverified) details beyond the skill).

### 1.4 Effort, thinking, task budgets, fast mode

- **Effort** (`output_config.effort`: low/medium/high/xhigh/max) scales *all* output tokens incl. tool calls; lower = fewer, more consolidated tool calls, less preamble. Defaults: Opus 5.5 & Haiku 5.5 **medium**, others high. Setting the default explicitly = omitting it (no cache impact). Sonnet 5.5: start `medium` for agentic coding, `medium`/`low` for chat; agentic coding `max_tokens` 128K + stream. Haiku 5.5: `medium` default, `low` for chat/short tool tasks (more likely to skip checks at low). Fable 5.2: start `high`; `xhigh` only where measured. https://platform.claude.com/docs/en/build-with-claude/effort (fetched 2026-12-01)
- **Measured effort sweep, Opus 5.5 SWE-bench Pro:** low 87.4% @ $0.11/task; medium 92.8% @ $0.21; high 95.3% @ $0.29; xhigh 96.7% @ $0.74. **Run low, re-run failures at high → ~97% @ $0.17** (≈40% cheaper than all-high). Opus 5.5 @low $0.12/solved vs Sonnet 5.5 @high $0.11/solved (same solve rate). Sonnet 5.5 medium ≈7 pts below high for 59% of cost. Cost guide (fetched 2026-12-01).
- **Adaptive thinking** is the only thinking mode on current models; thinking display default `"omitted"` (empty text → looks like a pause when streaming); use `display:"summarized"` or `"updates"` (beta `thinking-display-updates-2026-08-18`, between-tool progress notes) for agent UI. Thinking is billed regardless of display. Claude API skill (cached 2026-11-03).
- **Task budgets** (beta `task-budgets-2026-03-13`; Opus 5.5, Sonnet 5.5, Haiku 5.5, Fable 5.2; **not** Sonnet 5): `output_config.task_budget:{type:"tokens",total,remaining?}`, **min 20,000**; advisory (model sees countdown, paces, finishes gracefully), covers one agentic turn (until a user message without tool_results); counts generated tokens + new tool results, not resent history. Changing it mid-task breaks cache; pass `remaining` only after *you* rewrite history (client compaction). Too-small budgets → refusal-like scoping down. Size from p90–p99 of measured per-task spend. Hard cap is still `max_tokens`. https://platform.claude.com/docs/en/build-with-claude/task-budgets (fetched 2026-12-01)
- **Fast mode** (`speed:"fast"`, no beta on Opus 5.5/Fable 5.2): up to **2.5× output tokens/s, not TTFT**; same model/intelligence; 2× price on Opus 5.5 ($8/$40); separate rate limit + ramp limits (`anthropic-fast-*` headers); speed change = cache miss; not with Batch or Priority. Fallback: `max_retries=0`, on 429 retry without `speed`. https://platform.claude.com/docs/en/build-with-claude/fast-mode (fetched 2026-12-01)
- **Service tiers:** legacy. Priority Tier no longer sold and **not supported on any 5.x model**; `service_tier` irrelevant for HAL. https://platform.claude.com/docs/en/api/service-tiers (fetched 2026-12-01)

### 1.5 Batch, token counting, rate limits

- **Message Batches:** 50% off every token (stacks with cache multipliers); ≤100,000 requests or 256 MB per batch; most finish <1 h, expire at 24 h (expired not billed); results kept 29 days; no `max_tokens:0`; use 1h cache TTL for shared context; not ZDR-eligible; batch queue limits 200K/300K/500K requests (Start/Build/Scale); not subject to ramp limits. https://platform.claude.com/docs/en/build-with-claude/batch-processing + rate-limits (fetched 2026-12-01)
- **Token counting** `POST /v1/messages/count_tokens`: free, separate RPM (5K/10K/20K by tier), estimate only, no caching logic; rejects server tools, MCP connector, url/file image/doc sources; with context editing returns pre/post counts; ignores `compaction`. https://platform.claude.com/docs/en/build-with-claude/token-counting (fetched 2026-12-01)
- **Rate limits** (token bucket; per model class): Opus 5.5 / Sonnet 5.5 / Haiku 5.5 — Start 4K RPM / 2M ITPM / 400K OTPM; Build 10K / 5M / 1M; Scale 13K / 10M / 2M. Fable 5.2 Start 500K ITPM / 100K OTPM. OTPM counts actual tokens (high `max_tokens` costs nothing). **Ramp limits** cap growth per minute (`error_code: ramp_limit_exceeded`) — stagger bulk/startup bursts. Monthly spend caps: Start $500, Build $1,000, Scale $200,000; cap hit → 429 `enforced_spend_limit_reached`, **no retry-after** (don't retry); a *self-set* org/workspace spend limit → **400** `invalid_request_error` "You have reached your specified … API usage limits". Workspace RPM/ITPM/OTPM/spend limits configurable (Console or Rate Limits API). https://platform.claude.com/docs/en/api/rate-limits (fetched 2026-12-01)

---

## 2. Context-engineering research (what to do with the window)

| Finding | Evidence | Implication for HAL |
|---|---|---|
| **Context rot**: accuracy degrades as input grows even on trivial tasks; degrades faster with lower query–target similarity and with distractors; haystack structure matters. 18 models. | Chroma, Hong/Troynikov/Huber, https://research.trychroma.com/context-rot (2025-07) | 1M window ≠ license to fill it. Keep active context small; compact early. (Chroma sells retrieval — mild bias.) |
| **Lost in the middle**: U-shaped accuracy (primacy/recency); long-context variants no better at *using* context; QA saturates long before retriever recall. | Liu et al., TACL 12:157–173, https://aclanthology.org/2024.tacl-1.9 (2024; arXiv 2023-07) | Put task statement/current plan at the end (latest turn / mid-conversation system msg), stable rules at the start. |
| **NoLiMa**: without literal overlap, 11/13 models fall below 50% of short-context score at 32K; GPT-4o 99.3→69.7. | Modarressi et al., ICML 2025, https://arxiv.org/abs/2502.05167 (2025-02, rev.) | Semantic retrieval from deep context is weak → prefer just-in-time tool retrieval over stuffing. |
| **Manus lessons**: KV-cache hit rate is *the* production metric; stable prefix (no second-precision timestamps), append-only, deterministic serialization; **mask tools (logit masking / prefixes like `browser_`, `shell_`) instead of removing them**; file system as unlimited, restorable context (drop page body, keep URL); recite goals (todo.md) at the end; keep errors in context. | Yichao "Peak" Ji, https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus (2025-07-18) | Claude has no logit masking via API → equivalent is: fixed superset tool list + `defer_loading`/tool search, or `tool_addition` blocks, never editing `tools`. |
| **Anthropic context engineering**: smallest set of high-signal tokens; right-altitude system prompt; minimal non-overlapping tools; JIT retrieval via references (paths/links); compaction preserving decisions/bugs/impl details (tune recall then precision); **clearing old tool results is the "lightest touch" compaction**; structured notes (NOTES.md/todo); sub-agents return condensed 1,000–2,000-token summaries. | https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents (2025-09-29) | Directly the HAL architecture. |
| **Tool design**: Claude Code caps tool responses at **25,000 tokens** by default; paginate/filter/truncate with sensible defaults; `response_format: concise|detailed` (concise ≈⅓ tokens: 72 vs 206). | https://www.anthropic.com/engineering/writing-tools-for-agents (2025-09-11) | Adopt hard per-result cap + concise mode on every HAL tool. |
| **Observation masking ≈ LLM summarization** (SWE-agent, SWE-bench Verified): masking ~52% cheaper than raw agent and +2.6% solve (Qwen3-Coder 480B); summarization doesn't consistently beat masking; hybrid −7%/−11% further; observations ≈84% of an avg turn's tokens. | Lindenbauer et al. (JetBrains), "The Complexity Trap", https://arxiv.org/abs/2508.21433 (2025-08, NeurIPS'25 DL4C) | Cheapest win is dropping stale tool output, not summarizing it. On Claude 5.5 models do it **server-side** (context editing) or via compaction, never by client-side rewriting (preserved thinking). |
| **ACE (Agentic Context Engineering)**: context as evolving "playbook" via generate→reflect→curate with small delta updates; avoids brevity bias & context collapse from repeated rewriting; +10.6% agent / +8.6% finance benchmarks; −86.9% adaptation latency. | Zhang et al., https://arxiv.org/abs/2510.04618 (2025-10, ICLR 2026) | Use for HAL's per-project memory/playbook files (append deltas, don't rewrite); keep them in the cached prefix, updated between sessions only. |
| **Tool-result offloading / JIT retrieval**: Manus (FS as context), Anthropic (references not payloads), Claude cost guide: data file via code execution 25/25 correct @ $0.40 vs pasted 7/25 @ $5.01; tool search over 502 tools $1.02 → $0.56/run. | Manus (2025-07-18); Anthropic (2025-09-29); cost guide (fetched 2026-12-01) | Big outputs → file + pointer; big tool catalogs → `defer_loading` + tool search (>~10K schema tokens). |

---

## 3. Latency

**Model of task time** (Claude API skill latency guide, cached 2026-11-03): `task time ≈ calls × TTFT + output_tokens ÷ OTPS + time outside the model` → levers: fewer calls, shorter TTFT (caching, smaller uncached tail, threads), fewer output tokens (effort, concise output, no between-tool commentary), faster output (fast mode / smaller model), less outside time (parallel/speculative tools).

| Lever | Facts | Source |
|---|---|---|
| Streaming | Doesn't cut total time; cuts perceived wait to first visible output. With thinking display `omitted`, first visible text comes after thinking → set `summarized`/`updates` in UI. Required for large `max_tokens` (SDK HTTP timeouts). | Claude API skill (cached 2026-11-03) |
| Eager tool-input streaming | `eager_input_streaming: true` per client tool (no beta) streams tool inputs as generated; client must validate partial/invalid JSON. | Claude API skill (cached 2026-11-03) |
| Parallel tool calls | Run concurrently; return **all** results in **one** user message (splitting teaches the model to stop parallelizing). Start read-only tools at each `content_block_stop`. | Claude API skill (cached 2026-11-03) |
| LLMCompiler | Planner + task-fetching + parallel executor: up to 3.7× latency speedup, 6.7× cost saving, ~9% accuracy vs ReAct. | Kim et al., ICML 2024, https://arxiv.org/abs/2312.04511 (2023-12) |
| Speculative tool execution | PASTE: −48.5% avg task time, 1.8× tool throughput (https://arxiv.org/abs/2603.18897, 2026-03); Speculative Actions: up to −20% latency at 40–55% next-action accuracy (ICLR 2026, https://www.cs.columbia.edu/~kkaffes/papers/speculative-actions-iclr26.pdf); speculative tool calls in-engine: helps long tools, overhead can exceed gain on short ones (https://arxiv.org/abs/2512.15834, 2025-12); TomasuLLM 1.31× SWE-bench Verified / 1.35× Terminal-Bench 2.0 (https://arxiv.org/abs/2609.38201) — figures from abstracts **(unverified beyond abstracts)**. | as cited |
| Prompt caching TTFT | see §1.2 (85% max claim, 11.5 s→2.4 s at 100K). | Anthropic 2024-08-14 |
| Message threads | lower/steadier TTFT on long loops by not re-uploading history; measure on top of caching. | §1.3 |
| Fast mode | 2.5× OTPS, no TTFT change, 2× price. | §1.4 |
| Effort | lower effort = fewer/shorter calls; "tell the model time matters + show elapsed time" (append as new message): DRACO −47% time, −60% cost, −4.1 pts. | Cost guide (fetched 2026-12-01) |
| Model cascades / routing | **RouteLLM**: >85% cost cut on MT-Bench, 45% MMLU, 35% GSM8K at 95% of GPT-4 quality; 14–26% of calls to strong model on MT-Bench. https://lmsys.org/blog/2024-07-01-routellm/ (2024-07-01), ICLR 2025. **FrugalGPT** cascade: "match the performance of the best individual LLM (e.g. GPT-4) with up to 98% cost reduction" or +4% accuracy at equal cost (abstract) — Chen/Zaharia/Zou, https://arxiv.org/abs/2305.05176 (2023-05-09); per-task spread 50–98% is from secondary sources **(unverified)**. Both predate agentic workloads (single-shot QA). | as cited |
| Anthropic's caveat on cascades | Measure the strongest model at lower effort *before* building a cascade: caches are model-scoped (cascade forfeits reuse), lower effort on newest models often ≥ prior-gen at high effort; advisor pattern +1.7 pts at ~2.1× cost (noise-level); orchestrator Opus 5.5 + Sonnet 5.5 subagents ≈⅓ cheaper at similar score on defect search; Haiku 5.5 subagents −32% cost/attempt, −4 pts pass. | Cost guide (fetched 2026-12-01) |
| Semantic answer caching | Same-request reuse only. Pitfalls: correct/incorrect hits have overlapping similarity distributions so a global threshold errs (vCache, ICLR 2026, https://arxiv.org/abs/2502.03771); GPTCache 233 vs MeanCache 89 false hits on 700 queries (https://arxiv.org/abs/2403.02694, 2024); 0.8 cosine "worked" only on one dataset (https://arxiv.org/abs/2411.05276). Agent turns depend on repo state, tool outputs, and history → near-zero safe hit rate. | as cited |

→ For HAL: **no semantic answer cache for agent turns.** Exact-match caching of *deterministic tool results* (file reads keyed by path+mtime/hash, `git log` keyed by HEAD, web fetch keyed by URL+ETag) is safe and cuts outside-model time.

---

## 4. Local inference for the hybrid backend

Gaps in this section: there is no primary SGLang benchmark on consumer GPUs, no per-quant numbers for tool-calling quality, and few routing studies set in agentic workloads. Read vendor scores as upper bounds (see 4.5).

### 4.1 Engines: one model on the same GPUs

Setup: Qwen3.8-27B at 4-bit, a 474-token prompt, 256 output tokens. Versions: vLLM 0.31.0, llama.cpp v0.6.0, Ollama 0.35.1. Source: https://computingforgeeks.com/ollama-vs-vllm-vs-llama-cpp/ (updated 2026-11-29; I re-checked the headline numbers on 2026-12-01).

| GPU | Engine | 1-stream tok/s | 32-concurrent total tok/s | TTFT @32 |
|---|---|---|---|---|
| RTX 4090 24 GB | vLLM W4A16 | 54.3 | 300 | 8.6 s |
| | llama.cpp UD-Q4_K_M | 49.5 | 306 | 6.5 s |
| | Ollama Q4_K_M (MTP draft off / default on) | 39.9 / 76.2 | 39 | 101.7 s |
| RTX 5090 32 GB | vLLM (+MTP 3 tok) | 85.7 (135.3) | 936 | 2.3 s |
| | llama.cpp | 77.8 | 369 | 6.6 s |
| | Ollama (off / MTP) | 76.8 / 129.7 | 74 | 54.1 s |
| L40S 48 GB | vLLM / llama.cpp / Ollama | 43.7 / 39.1 / 20.0 | 554 / 241 / 20 | 3.0 / 6.4 / 200 s |

- **Ollama runs one parallel slot for this architecture.** Under concurrency it queues requests, so TTFT grows linearly.
- **vLLM is short of memory on 24 GB.** Only about 17K tokens of KV cache fit, so it plateaus at about 300 tok/s, and MTP did not fit.
- **Prefix caching did not help vLLM here.** vLLM showed a 0% prefix-cache hit rate in this test, while llama.cpp did benefit from its cache.
- **TensorRT-LLM against vLLM** (RTX 5090, NVFP4; https://computingforgeeks.com/tensorrt-llm-vs-vllm/, 2026-10-13):

  | Measure | TRT-LLM | vLLM |
  |---|---|---|
  | 1-stream tok/s | 73.0 | 68.5 |
  | TTFT at 1 request | 121 ms | 169–177 ms |
  | 32-concurrent tok/s | 1,361 (FP8 KV) | 1,195 (BF16 KV) |

  - vLLM's first start took 718 s for kernel compilation.
  - TRT-LLM needs YAML and KV tuning.
  - **Verdict:** the gain is not worth TRT-LLM's operational cost for HAL.
- **Feature matrix.**

  | | Tool calling | Structured output | APIs | Concurrency |
  |---|---|---|---|---|
  | vLLM | `--enable-auto-tool-choice --tool-call-parser {hermes, qwen3_xml, openai, mistral, glm45/47, kimi_k2…}` (1) | xgrammar / guidance (2) | OpenAI | Continuous batching, TP/PP |
  | SGLang | `--tool-call-parser` (qwen3_coder, gpt-oss, glm47, gemma4, …, auto) (3) | xgrammar / outlines / llguidance | OpenAI | Continuous batching, TP |
  | llama.cpp `llama-server` | Jinja templates | GBNF, `--json-schema` (4) | OpenAI + **Anthropic Messages** | `-np` slots |
  | Ollama | Native, parallel calls | JSON schema `format` (5) | OpenAI + Anthropic Messages since 2026-01-16 (6) | `OLLAMA_NUM_PARALLEL` (default 1 on non-MLX) |
  | TabbyAPI / ExLlamaV3 | OpenAI-style | JSON / regex / EBNF | OpenAI | TP + expert-parallel on consumer GPUs |

  Sources: (1) https://docs.vllm.ai/en/latest/features/tool_calling.html, 2026-11-25. (2) vLLM structured-outputs docs, 2026-11-26. (3) SGLang server args docs. (4) llama.cpp `tools/server/README.md`. (5) The schema-format detail is **(unverified)**. (6) ollama.com blog. Sources (3) and (4) were accessed 2026-12-01.
- **Forced tool choice in vLLM.** `required` and a named tool choice are grammar-constrained. That guarantees the call parses, but the docs say it is not necessarily a high-quality call. A plain `auto` can leak malformed markup into the content (vLLM tool_calling docs, 2026-11-25). HAL must validate every local tool call against its schema.

### 4.2 Prefix caching (this decides latency in a local agent loop)

- **Without a prefix cache, re-prefill grows quadratically.** Ten turns cost 55 units instead of 10; a hundred cost 5,050 instead of 100 (https://ollama.com/blog/open-models-long-horizon-agents, 2026-11-16).
- **The same things break the cache locally as on Claude:** timestamps or git status in the system prompt, an effort setting rendered into the first block, and tools added at the top.
- **Engine mechanisms.**

  | Engine | How it caches |
  |---|---|
  | SGLang | RadixAttention: radix tree of KV with LRU, plus cache-aware scheduling. Up to 6.4× throughput (https://arxiv.org/abs/2312.07104, 2023-12). |
  | vLLM | Automatic prefix caching: hash chain over full blocks. `cache_salt` isolates tenants (vLLM prefix-caching design doc, 2026-06-23). |
  | llama.cpp | `cache_prompt` is on by default. `--cache-ram` (8 GiB default) and `--slot-save-path` save to RAM and disk. `--cache-reuse N` is off by default and can be nondeterministic. |
  | Ollama | `OLLAMA_KEEP_ALIVE` defaults to 5 min; set -1 to keep the model loaded. **Default context is only 4096** (`OLLAMA_CONTEXT_LENGTH`). |

- **Hybrid-attention models (Qwen3.5/3.6/3.8 Gated DeltaNet) are a trap.** Their linear-attention state cannot roll back to an arbitrary prefix.
  - **vLLM** needs `--mamba-cache-mode align`, which is experimental. It also uses a forced block size of 784 tokens for the 27B, so a prompt shorter than one block gets no cache.
  - **llama.cpp** often prints "forcing full prompt re-processing" on these models; you only see it at `-lv 4`.
  - **SGLang** checkpoints the state every 8192 tokens.
  - **Status:** these issue and PR details are **(unverified)**. Sources: https://docs.lmcache.ai/recipes/qwen3_5.html; https://vincentschmalbach.com (2026-11-10); https://arxiv.org/abs/2609.33477 (SuffixReplay, 2026-09-27).
  - **What HAL must do:** log cached against processed prompt tokens on every local turn, pin each session to one slot or node, and diff the rendered token IDs between turns.

### 4.3 Speculative decoding

| Method | Reported gain | Source |
|---|---|---|
| EAGLE-3 | Up to 6.5×, about 1.4× over EAGLE-2 | https://arxiv.org/abs/2503.01840 (2025-03) |
| Medusa-1 / Medusa-2 | 2.2× / 2.3–3.6× | https://arxiv.org/abs/2401.10774 (2024-01) |
| Prompt-lookup n-gram | 2–4× on input-grounded edits and QA | https://github.com/apoorvumang/prompt-lookup-decoding (2023-11) |
| SuffixDecoding | Up to 5.3× on SWE-Bench and Text-to-SQL agent traces | https://arxiv.org/abs/2411.04975 (v3 2025-10) |
| Qwen3.8-27B MTP, vLLM on 5090 | 85.7 → 135.3 tok/s (1.58×) | computingforgeeks (2026-11-29) |
| Ollama MTP draft | about 1.9× on 4090, 1.7× on 5090 | computingforgeeks (2026-11-29) |

- **Engine support:**
  - **vLLM:** draft_model, ngram, suffix, eagle3, mtp.
  - **SGLang:** EAGLE / EAGLE3 / NEXTN / NGRAM.
  - **llama.cpp:** `--spec-type draft-mtp | draft-eagle3 | ngram-*`.
- **Where it pays.** A single-user agent loop is memory-bound, which is the best case for speculative decoding. Expect about 1.5–1.9× from MTP, and more from n-gram or suffix methods when the model echoes code or tool output.

### 4.4 Quantization

- **GGUF bits per weight:** Q4_K_M 4.89, Q5_K_M 5.70, Q6_K 6.56, Q8_0 8.50 (llama.cpp quantize README, accessed 2026-12-01).
- **Gemma 3 27B MMLU** (BF16 = 71.5): Q4_K_M 71.23 (15.4 GB), Q6_K 71.87, Q3_K_XL 70.87. Unsloth says tool calling breaks down at very low bits, so stay at UD-Q2_K_XL or above (https://unsloth.ai/docs/basics/unsloth-dynamic-2.0-ggufs, 2026-11).
- **By format:**
  - **FP8 (W8A8):** effectively lossless.
  - **INT8:** costs 1–3%.
  - **W4A16 (AWQ/GPTQ-class):** the best single-user choice (https://arxiv.org/abs/2411.02355, ACL 2025).
  - **Reasoning models:** lossless at W8A8 and W4A16, risky below (https://arxiv.org/abs/2504.04823, COLM 2025).
  - **NVFP4 (Blackwell):** about 4.5 effective bits, ≤1% loss against FP8 on DeepSeek-R1 (https://developer.nvidia.com/blog/introducing-nvfp4-for-efficient-and-accurate-low-precision-inference/, 2025-06-24).
- **KV cache quantization.** q8_0 halves KV memory with very small loss (Ollama FAQ). FP8 KV, however, cut vLLM throughput on hybrid Qwen3.8 (computingforgeeks, 2026-10-13). Validate it for each model.
- **Memory math.** Weights in GB ≈ parameters in billions × bits per weight ÷ 8.
  - **Qwen3.8-27B weights:** Q4_K_M about 16.5 GB, NVFP4 21.9 GB, FP8 about 28 GB.
  - **Its KV cache:** only 16 of its 64 layers are full attention, so the cache is about 64 KiB per token in BF16. That puts 128K of context at about 8 GiB, or about 4 GiB with FP8 or q8 KV. The sub-track derived this from the model card.
  - **A dense 30B-class model:** about 256 KiB per token, so 128K needs about 32 GiB.

### 4.5 Open models for agentic coding that fit 24–48 GB (late 2026)

| Model | License / context | Vendor score | Independent score | Fit |
|---|---|---|---|---|
| Qwen3.8-27B (2026-08), dense hybrid with built-in MTP | Apache-2.0, 262K | TB2.1 73.0, SWE-Pro 61.7 (HF card) | **TB 4.0: 5.6** (Artificial Analysis via https://gpuwerk.com/blog/best-open-weight-coding-models/, 2026-11-07) | 24 GB Q4 / 32 GB NVFP4 / 48 GB FP8 |
| Nanbeige4.3-33B | Apache-2.0, 512K | TB2.1 80.9, SWE-Pro 60.3 (HF card) | **TB 4.0: 29.8**, best small model on that board (gpuwerk) | Q4_K_M 20.8 GB |
| Qwen3.6-27B (2026-04-22) | Apache-2.0, 262K | SWE-V 77.2 | **SWE-rebench: 31.2%** (gpuwerk) | as Qwen3.8 |
| Qwen3.6-35B-A3B MoE (2026-04-17) | Apache-2.0 | SWE-V 73.4, TAU3 67.2 | SWE-rebench 24.7% | about 21 GB Q4; fast decode |
| Devstral Small 2 24B (2025-12-09) | Apache-2.0, 256K | SWE-V 68.0 (https://mistral.ai/news/devstral-2-vibe-cli) | – | 24 GB |
| GLM-4.7-Flash 30B-A3B (2026-01-19) | MIT | SWE-V 59.2, τ² 79.5 | – | 24 GB |
| Gemma 4 31B / 26B-A4B (2026-04-02) | Apache-2.0, 256K | SWE-V 52.0 / 17.4 (from Qwen's comparison table) | – | 24–32 GB |
| gpt-oss-20b / 120b (2025-08-05) | Apache-2.0, 128K, MXFP4 | 20b SWE-V 60.7 **(unverified)** | – | 16 GB / 80 GB |

- **Vendor and independent scores diverge by large margins.** Qwen3.8-27B reports 73 on TB2.1 but scored 5.6 on independent TB 4.0. Qwen3.6-27B reports 77 on SWE-V but scored 31 on SWE-rebench.
- **Public boards are stale.** BFCL V4 (2026-04-12) lists none of the 2026 small models; its best open model near this size is xLAM-2-32b at 54.7%, against 77.5% for Claude Opus 4.5. The SWE-bench Verified board was last updated 2026-02-26. HAL must run its own task-class eval before trusting a local model.
- **Parser flags:**
  - **Qwen3.x and Nanbeige:** `--reasoning-parser qwen3 --tool-call-parser qwen3_coder`. Current vLLM docs list the parser as `qwen3_xml`, so check which name your version uses.
  - **gpt-oss:** `openai` in vLLM, `gpt-oss` in SGLang.
  - **GLM:** `glm47`.

### 4.6 Routing and escalation research (local → cloud)

| Work | Signal | Result |
|---|---|---|
| FrugalGPT (2023-05) | Cascade with a learned answer scorer | Matches GPT-4 at up to 98% lower cost |
| AutoMix (https://arxiv.org/abs/2310.12963) | Few-shot self-verification plus a POMDP router | Over 50% compute saved at comparable quality |
| Hybrid LLM, Ding et al. (https://arxiv.org/abs/2404.14618, ICLR 2024) | Router predicting difficulty and quality gap | Up to 40% fewer large-model calls with no quality drop |
| BEST-Route (https://arxiv.org/abs/2506.22716, ICML 2025) | Routing plus best-of-n on the small model | Up to 60% cost cut for under 1% quality loss |
| RouteLLM | See §3 | See §3 |
| Token-level deferral, Gupta et al. (https://arxiv.org/abs/2404.10136) | Per-token uncertainty | Beats sequence-level confidence, which is length-biased |
| Arch-Router 1.5B (https://arxiv.org/abs/2506.16655) | Domain/action taxonomy | No numbers in the abstract |

All of these results come from single-turn QA, not multi-step tool use. Combined with the rebench gaps in 4.5, expect weaker transfer to agent loops.

### 4.7 Default local stack for HAL

| VRAM | Engine | Model / quant | Key flags |
|---|---|---|---|
| 24 GB (4090) | **llama.cpp `llama-server`**, one user per box | Qwen3.8-27B UD-Q4_K_XL / Q4_K_M (about 17 GB). Alternatives: Qwen3.6-35B-A3B Q4 for speed, Devstral Small 2, GLM-4.7-Flash | `--jinja -c 131072 -ctk q8_0 -ctv q8_0 --spec-type draft-mtp -np 1 --cache-ram 16384` |
| 32 GB (5090) | vLLM | Qwen3.8-27B NVFP4 (about 135 tok/s with MTP), or Nanbeige4.3-33B Q4_K_M | `--speculative-config '{"method":"mtp",...}' --enable-prefix-caching --mamba-cache-mode align --enable-auto-tool-choice --tool-call-parser qwen3_coder --reasoning-parser qwen3`; BF16 KV |
| 48 GB (RTX 6000) | vLLM or SGLang | Qwen3.8-27B FP8, full 262K context, MTP | as above |
| 96 GB | vLLM | add gpt-oss-120b (MXFP4) as a second local tier | `--tool-call-parser openai` |
| Mac | Ollama, MLX backend | nvfp4 tags, MTP | `OLLAMA_CONTEXT_LENGTH` ≥ 65536, `OLLAMA_KEEP_ALIVE=-1` |

- **Interface.** HAL talks to every engine through the OpenAI-compatible endpoint. llama.cpp and Ollama also serve the Anthropic Messages API, so one client shape can cover both lanes.
- **Ollama** is a zero-config fallback only. Do not use it for concurrent use with Qwen3.x hybrids.
- **TensorRT-LLM:** skip it.

---

## 5. Cost governance

### 5.1 Token accounting (per request, per model price p)

```
cost = p.in   * input_tokens                              # uncached tail
     + p.w5m  * cache_creation.ephemeral_5m_input_tokens   # 1.25× in
     + p.w1h  * cache_creation.ephemeral_1h_input_tokens   # 2× in
     + p.read * cache_read_input_tokens                    # 0.05× on Opus/Sonnet 5.5
     + p.out  * output_tokens                              # includes thinking (output_tokens_details.thinking_tokens)
     + Σ usage.iterations[*]  (compaction / server-side steps; top-level counts exclude them)
     + server tools (web_search_requests × $0.01)
  × 1.1 if inference_geo="us";  × 0.5 if batch;  fast mode uses fast price table
```
Sources: Pricing, compaction pages, cost guide (all fetched 2026-12-01).

### 5.2 Budget controls available

| Layer | Mechanism | Hard? | Source |
|---|---|---|---|
| Per request | `max_tokens` (model never sees it; truncation = failed attempt) | hard | Task budgets doc (fetched 2026-12-01) |
| Per agentic turn | `task_budget` (≥20K, model-visible countdown) | advisory | §1.4 |
| Per workspace | Console/Rate-Limits-API workspace spend & rate limits (400 when hit) | hard | Rate limits doc (fetched 2026-12-01) |
| Per org | tier monthly cap / self-set limit | hard | same |
| Spend-limits API | `client.beta.organization.spend_limits` — Claude Enterprise; early-access preview for some Console orgs | hard | Claude API skill `admin-api.md` (cached 2026-11-03) |
| Managed Agents | session `budget` (hard $ cap, pauses `budget_reached`) — N/A to self-hosted HAL loop | hard | skill `managed-agents-core.md` (cached 2026-11-03) |
| Reporting | Usage & Cost Analytics API `GET /v1/organizations/analytics/usage|cost` (group by model, api_key_id, workspace_id, token_type…) | — | skill `admin-api.md` / cost-optimization.md (cached 2026-11-03) |

Batches can slightly overshoot workspace spend limits (batch doc, fetched 2026-12-01).

### 5.3 Observability standards

- **OTel GenAI semconv** (status: Development; moved to `open-telemetry/semantic-conventions-genai` repo, links reference semconv v1.41.0): span attrs `gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.conversation.id`, `gen_ai.agent.{id,name,version}`, `gen_ai.usage.input_tokens`, `gen_ai.usage.output_tokens`, `gen_ai.usage.cache_read.input_tokens`, `gen_ai.usage.cache_creation.input_tokens`, `gen_ai.usage.reasoning.output_tokens`. https://opentelemetry.io/docs/specs/semconv/attributes-registry/gen-ai/ (fetched 2026-12-01). Metrics `gen_ai.client.token.usage` (histogram, `{token}`, split by token type) and `gen_ai.client.operation.duration`; server TTFT/TPOT metrics exist in the spec repo **(unverified exact names)**; a third-party report says cache tokens aren't yet a metric dimension and that gen_ai metric definitions were deprecated in v1.42.0 **(unverified)** — https://dev.to/azena-ai/opentelemetrys-genai-semantic-conventions-are-not-stable-yet-heres-what-actually-shipped-in-2026-3mke.
- **Claude Code's OTel (copy its schema for HAL dashboards):** metrics `claude_code.cost.usage` (USD; attrs model, query_source, speed, effort), `claude_code.token.usage` (type ∈ input/output/cacheRead/cacheCreation; model), `claude_code.session.count`, `claude_code.active_time.total`, `claude_code.lines_of_code.count`, `claude_code.code_edit_tool.decision`; event `claude_code.api_request` with `cost_usd`, `duration_ms`, `input_tokens`, `output_tokens`, `cache_read_tokens`, `cache_creation_tokens`, `cache_creation_5m_tokens`, `cache_creation_1h_tokens`, `speed`, `effort`, `query_source`; `claude_code.api_error` with `status_code`, `attempt`. Env: `CLAUDE_CODE_ENABLE_TELEMETRY=1`, `OTEL_METRICS_EXPORTER`, `OTEL_LOGS_EXPORTER`, `OTEL_EXPORTER_OTLP_*`; prompt/tool/response content gated off by default. https://code.claude.com/docs/en/monitoring-usage (fetched 2026-12-01)

---

## → HAL performance playbook

### P1. Prompt layout (cache segments, in render order)

| Seg | Content | Stability | Breakpoint |
|---|---|---|---|
| S0 `tools` | Full, **fixed superset** of HAL tools, sorted by name, deterministic JSON (`sort_keys`), MCP tools behind `defer_loading` + tool search when schemas >~10K tokens. Modes never add/remove tools; rare additions via `tool_addition` blocks. | per HAL release | — (cached via S1) |
| S1 `system[0]` | HAL core: identity, safety/permission policy, tool-use conventions, output-format rules. **No dates, user names, model names, budgets, flags.** One variant per (model, effort-route). | per release | **BP1** `ttl:"1h"` |
| S2 `system[1]` | Project context: repo map, conventions file (CLAUDE.md-equivalent), ACE-style playbook. Updated only *between* sessions. | per project/day | **BP2** `ttl:"1h"` (≥512 tok else skip) |
| S3 `messages` | Append-only transcript: user turns, assistant turns (thinking blocks passed back unchanged), tool_results (pre-truncated, §P4). | per turn | **BP3** top-level automatic `cache_control` (5m) |
| S4 tail | Volatile state: date/time, git status, budget remaining, mode switches → `role:"system"` mid-conversation message (per-turn ones with `clear_at`), or text after tool_results. Never edit S0–S2 mid-session. | per request | none |
| spare | **BP4** reserved for long turns (>~15 positions since last BP) and for the compaction block. | — | as needed |

Rules: one model per conversation lane (caches are model-scoped); pin `thinking` + top-level `effort` per lane, change effort via per-message effort only; never toggle `speed` mid-lane; fork calls (subagents, summaries) copy parent `system`/`tools`/`model` bytes verbatim then append; CI check: second identical request must show `cache_read_input_tokens > 0`; send `diagnostics.previous_message_id` on every request in dev builds.

Workspace choice: per-member workspaces give hard Anthropic-side spend caps but no cross-member cache sharing; the shared S0+S1 prefix (~10–20K tokens) costs one 1h write per member per hour (~$0.08–0.16 on Opus 5.5) — acceptable; **use per-member workspaces** for managed keys.

### P2. Cache TTL choice

- S1/S2: **1h** (sessions restart through the day; shared across a member's parallel sessions on the same project).
- S3 tail during active loops: **5m** (turns start < 5 min apart; 1h buys nothing).
- Human idle: if the terminal is focused/session open, send a `max_tokens:0` keep-alive (same thinking/effort, non-streaming) at ~4m30s after the last request start, up to **20 min** of idle; then let it lapse. At Opus 5.5 read price ($0.20/MTok), a 100K-token keep-alive ≈ $0.02/ping vs re-writing 100K at $0.50 (5m) or $0.80 (1h). Stop keep-alives when the member's remaining budget < 10%.
- Long generations eat TTL (lifetime counts from request start) — if p90 turn > 4 min, set tail to 1h for that lane.
- Batch jobs: 1h on shared context.
- Fan-out subagents over a shared prefix: send one, await first token, then the rest.

### P3. Compaction thresholds & strategy

- Working-set target, not window: **keep active context ≤ ~100K tokens** for Opus/Sonnet 5.5 (context rot; Anthropic measured 90K vs 150K trigger → −70% cost/request), **≤ 90K on Haiku 5.5** (price step at 100K).
- Strategy: **on-demand + keep-tail + background** (`compact-2026-09-04`):
  - at **70K** total prompt (`input + cache_read + cache_creation + output` of last response) start a *background* compaction of everything except the last **3 turns** (cut only at user-message boundaries, no open tool calls);
  - swap the block in when it arrives (block first, then kept turns, then new turns); put a `cache_control` on the block;
  - hard ceiling **100K**: if no block yet, compact synchronously.
  - Custom `instructions` (replace default): keep task goal + acceptance criteria, decisions + rationale, files touched (paths), open bugs/TODOs, commands that worked/failed, user preferences; "do not call tools". Re-assert any mid-conversation system instruction / per-message effort after the swap (they are summarized away).
  - After compaction is the moment to change model/effort/tools if needed (cache is breaking anyway).
- Tool-result clearing (`clear_tool_uses_20250919`) only as a backstop for tool-heavy loops on models where compaction isn't used: `trigger` 80K, `keep` 4, `clear_at_least` 30K, `exclude_tools: ["todo","memory"]`; pair with memory tool. Never prune client-side on 5.5 models.
- Thinking clearing: leave default (keep all) for cache hits.
- Durable state outside the window: `.hal/NOTES.md` + todo list re-read just-in-time (Anthropic/Manus pattern).

### P4. Tool-result truncation sizes

| Result type | Inline cap | Overflow handling |
|---|---|---|
| Any tool (hard cap) | **8K tokens** (Claude Code uses 25K; HAL is tighter because observations ≈84% of turn tokens) | write full output to `.hal/out/<id>.txt`; inline head 60% + tail 40% + `[truncated N tokens → path, line count, grep hint]` |
| Shell/test output | 4K tokens; failures-first (strip passing tests, collapse repeated lines) | full log to file |
| File read | ranged reads, default 400 lines; whole-file only if < 4K tokens | pagination params `offset/limit` |
| Search/grep | 50 matches, path:line + 1 line context | `--page` |
| Web fetch | `max_content_tokens` 8K | store page; keep URL (restorable) |
| Images/screens | downscale ≤1280×720 (~1.2K tokens) | — |
| Every tool | `response_format: concise|detailed`, default concise (≈⅓ tokens) | — |

Truncate **before** first send (never rewrite a result already sent). Count with a local tokenizer estimate; reconcile with `usage`.

### P5. Routing policy local ↔ Claude (ask before escalate)

1. **Classify task** (local model, or rules): `trivial` (explain snippet, commit msg, grep/filter, format, small single-file edit), `routine` (multi-step but scoped), `hard` (multi-file refactor, debugging unknown failure, architecture, security-sensitive), `bulk/offline` (indexing, doc generation, eval runs).
2. **Default lane:** trivial → local; routine → local first if local model's measured pass-rate on that class ≥ 80% (HAL's own eval), else propose Claude; hard → propose Claude up front; bulk → local or Claude Batch (50%).
3. **Escalation triggers (local → propose Claude):** ≥2 malformed tool calls / JSON parse failures in a task; same failing test/command 2× after edits; loop detection (same tool+args 3×); context needed > local window budget (e.g. >32–64K); local self-check says "unsure"/low logprob confidence; user `/claude`.
4. **Ask prompt** shows: reason, model+effort proposed, estimated cost = `count_tokens(handoff)` × input price + p50 output for the task class × output price, and remaining member budget. Options: Claude (recommended model), cheaper Claude (Sonnet/Haiku), stay local.
5. **Handoff:** fresh Claude lane = S0–S2 + compact handoff note (goal, findings, failed attempts, file refs) — not the local transcript verbatim when it exceeds ~20K. **Sticky**: once on Claude the task stays on that model until done (cache + preserved-thinking).
6. **De-escalate** only at task boundaries (or immediately after a compaction).
7. Log `escalation_reason`, accepted/declined, and outcome; re-tune thresholds monthly.

### P6. Model / effort defaults per task type

| Task | Model | Effort | Notes |
|---|---|---|---|
| Interactive agentic coding (main lane) | Opus 5.5 | **medium** (default); auto re-run failed attempts at **high** | Opus 5.5 low→high-on-failure ≈97% @ $0.17 vs all-high 95.3% @ $0.29 |
| Long autonomous task (>30 min) | Opus 5.5 | high; xhigh only if eval shows gain | `max_tokens` 64K–128K, stream, `task_budget` = p90 of class (≥20K) |
| Chat / Q&A about code | Sonnet 5.5 | low–medium | or local |
| Search/read subagents | Haiku 5.5 (low/medium, keep <90K ctx) or Sonnet 5.5 medium | — | return ≤1.5K-token summaries |
| Classification/routing/extraction | local first; Haiku 5.5 low | — | Haiku $0.10/$0.50 |
| "Hardest problem" (explicit) | Fable 5.2 | high | $8/$40; cache read 0.025× |
| Nightly/bulk | Claude Batch (any model) or local | — | 50% off, 24h SLA |
| Latency-critical long outputs (opt-in) | Opus 5.5 `speed:"fast"` per lane | — | 2× price, 2.5× OTPS, separate limits |

Thinking display: `summarized` for chat, `updates` for agent progress. Set effort explicitly everywhere (defaults differ by model).

### P7. Budget enforcement algorithm

```
state per member: month_cap, day_cap, spent_month, spent_day, reserved
state per task:   task_cap ($), task_spent

before each Claude request:
  est_in  = last.input + last.cache_read + last.cache_creation + new_content_tokens   # or count_tokens() for first call / handoff
  est_cost_hi = price.in*uncached_part + price.read*cached_part + price.w5m*new_part
              + price.out * min(max_tokens, p95_output_for_class)
  if spent_month + reserved + est_cost_hi > month_cap: block → offer local
  if task_spent + est_cost_hi > task_cap: pause → ask "extend task budget by $X?"
  if spent_day + est_cost_hi > 0.8*day_cap: warn once; at 1.0 require confirm
  reserved += est_cost_hi
after response (or stream end):
  actual = cost(usage)  (incl. usage.iterations, server tools, speed, geo)
  reserved -= est_cost_hi; spent_* += actual; task_spent += actual
  emit OTel event; if actual > 1.5*est_cost_hi: log estimator drift
on 429 enforced_spend_limit_reached: stop, no retry; on 400 "specified ... usage limits": stop, surface workspace cap
on 429 rate/ramp with retry-after: backoff; fast-mode 429 → retry at standard speed
```
Backstops: Anthropic per-member workspace spend limit = month_cap × 1.1 (HAL enforces first; workspace cap catches bugs); `task_budget` set once per task for model pacing; `max_tokens` per request; nightly reconciliation against Usage & Cost Analytics API grouped by `workspace_id`/`api_key_id`. Own-key members: same algorithm, caps user-configurable.

### P8. Metrics to track (OTel, GenAI semconv names + `hal.*`)

| Metric | Definition | Target / alert |
|---|---|---|
| Cache hit rate | `cache_read / (input + cache_read + cache_creation)` per lane | ≥ 80% (Anthropic median 84%); alert < 70% |
| Cache write ratio | `cache_creation / total_input` per turn | ≈ one turn's delta; alert if ≈ full prompt (breaker) |
| $/task, $/solved task | by task class, model, effort, lane (local/Claude) | trend; compare to baseline |
| Tokens/turn | total input, uncached input, output, thinking (`reasoning.output_tokens`), tool-result tokens share | tool-result share < 60% after truncation |
| Turns/task, compactions/task | — | — |
| TTFT, time-to-first-visible, OTPS, task wall-clock | p50/p90 per model+speed | p90 TTFT regression alert |
| Local metrics | local tokens/s, TTFT, prefix-cache hit (engine), tool-call parse-failure rate, local pass-rate per class | parse failures > 5% → model/quant change |
| Escalation | rate, acceptance %, reason mix, post-escalation success | — |
| Errors | 429 (rate/ramp/spend), 529, refusals (`stop_details.category`), `max_tokens` stops | `max_tokens` stops > 1% → raise cap |
| Budget | spend vs cap per member/day/month, estimator drift | 80/100% notifications |

Emit per request: `gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.conversation.id`, `gen_ai.usage.{input,output,cache_read.input,cache_creation.input,reasoning.output}_tokens`, plus `hal.cost_usd`, `hal.effort`, `hal.speed`, `hal.lane`, `hal.task_class`, `hal.cache_ttl_split`, `hal.ttft_ms`, `hal.escalation_reason`.

---

## Source index (primary)
- Claude docs (all fetched 2026-12-01): pricing, prompt-caching, compaction (+on-demand, keep-recent-turns, threshold), context-editing, effort, task-budgets, fast-mode, rate-limits, batch-processing, token-counting, service-tiers, optimizing-for-cost-and-intelligence — under https://platform.claude.com/docs/en/…
- Claude API skill reference (cached 2026-11-03): prompt-caching.md, cost-optimization.md, latency-optimization.md, message-threads.md, admin-api.md.
- Claude Code monitoring: https://code.claude.com/docs/en/monitoring-usage (fetched 2026-12-01)
- Anthropic engineering: context engineering (2025-09-29), writing tools for agents (2025-09-11), prompt caching launch (2024-08-14)
- Research: Chroma context rot (2025-07); Liu et al. TACL 2024; NoLiMa ICML 2025; Manus (2025-07-18); Complexity Trap arXiv 2508.21433; ACE arXiv 2510.04618; RouteLLM (2024-07-01); FrugalGPT arXiv 2305.05176; LLMCompiler arXiv 2312.04511; PASTE arXiv 2603.18897; vCache arXiv 2502.03771; MeanCache arXiv 2403.02694.
