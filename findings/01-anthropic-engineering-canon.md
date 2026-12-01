# 01: The Anthropic engineering canon for agent harnesses

Research date: 2026-12-01. Scope: Anthropic engineering and research posts, claude.com blog posts and official docs that bear on building HAL.

**How this was verified.** Every source below marked **[fetched]** was fetched and read during this research. Numbers come from those pages, not from memory. Anything I could not fetch, or am recalling, is marked **(unverified)**. "→ Apply to HAL" lines and anything marked *(inference)* are my analysis, not Anthropic's claims.

**Note on URLs.** The engineering index currently links articles as `/research/<slug>`. The `/engineering/<slug>` URLs used below still resolve. Some older posts now redirect to claude.com or code.claude.com.

HAL areas referenced: **Loop** (core agent loop), **Tools/MCP** (tool layer and MCP manager), **Context** (caching, compaction, context editing), **Memory/Commons** (pgvector findings DB, memory), **Subagents**, **Security/IAM** (sandbox, permissions, roles, credentials), **Budgets**, **Bridge** (Claude Code CLI driver), **Jobs** (batch and scheduled), **Routing** (local-model hybrid escalation), **CU** (browser and computer use), **Skills**, **Evals/Obs** (evals and observability).

---

## A. Foundations

### 1. Building effective agents [fetched]
- URL: https://www.anthropic.com/engineering/building-effective-agents
- Date and authors: 2024-12-19, Erik Schluntz and Barry Zhang. The page now carries a banner saying the tooling has changed and pointing to the Managed Agents docs.
- **Workflows vs agents:** workflows run LLMs through predefined code paths. Agents choose their own process and tools. Start with a single optimized LLM call (retrieval plus examples). Add complexity only when measured outcomes improve.
- **Five workflow patterns:**
  - Prompt chaining, with programmatic gates between steps.
  - Routing: easy queries go to Haiku, hard ones to Sonnet.
  - Parallelization, by sectioning or voting. Example: a guardrail screen running in parallel with the answer call beats one call doing both.
  - Orchestrator-workers, where subtasks are decided at runtime.
  - Evaluator-optimizer, used only when the criteria are clear and feedback measurably helps.
- **Autonomous agents** need ground truth from the environment at each step, checkpoints for human input, and stop conditions such as a maximum number of iterations. Errors compound, so test in sandboxes.
- **Frameworks:** start with direct API calls, since most patterns fit in a few lines. Hidden prompts inside frameworks are a common source of bugs.
- **Agent-computer interface (ACI):**
  - Use formats the model has seen in natural text. Avoid diffs that need line counts and code escaped inside JSON.
  - Give the model room to think before it commits.
  - Write tool docs as if for a junior developer, with examples, edge cases and boundaries against similar tools.
  - "Poka-yoke" the tools so mistakes are hard to make.
- **Concrete fix:** relative paths broke once the agent left the root directory, so the tools were changed to require absolute paths. The team spent more time optimizing tools than the overall prompt.
- → Apply to HAL: **Loop, Routing, Tools/MCP**. Build HAL's core as a plain loop rather than on a framework. Implement the routing pattern for local→Claude escalation. Require absolute paths in every file tool.

### 2. Raising the bar on SWE-bench Verified with Claude 3.5 Sonnet [fetched]
- URL: https://www.anthropic.com/engineering/swe-bench-sonnet
- Date and author: the page reads 2025-01-06. Erik Schluntz.
- **Result:** 49% on SWE-bench Verified, against a previous state of the art of 45%. Under the same scaffold, the old 3.5 Sonnet scored 33% and Claude 3 Opus 22%.
- **Minimal harness:** a prompt, a Bash tool and an edit tool. The prompt suggests a workflow (explore, reproduce, edit, rerun, check edge cases) without forcing transitions. The loop runs until the model stops or the 200k context is exhausted.
- **Bash tool:** persistent shell, no internet, pip and apt mirrors. The tool guidance covers `sed` line ranges, avoiding huge output and backgrounding long commands.
- **Edit tool:**
  - Commands: `view`, `create`, `str_replace`, `insert`, `undo_edit`.
  - `str_replace` only applies when `old_str` matches exactly once; otherwise it errors and the model retries. It was the most reliable edit method.
  - `create` fails if the file exists. `view` lists directories two levels deep.
- **Cost:** successful runs sometimes took hundreds of turns and more than 100k tokens.
- **Failure modes:**
  - Grading noise from environment setup.
  - Hidden tests: the model believes it succeeded when it hasn't.
  - Fixes at the wrong level of abstraction.
  - No image viewing (hurt Matplotlib tasks).
- → Apply to HAL: **Tools/MCP**. Ship a str_replace-style edit tool with a unique-match rule and create-if-absent semantics as HAL's default file editor. Budget for 100k+ token runs.

### 3. Building agents with the Claude Agent SDK [fetched]
- URL: https://claude.com/blog/building-agents-with-the-claude-agent-sdk (308 redirect from anthropic.com/engineering)
- Date and author: 2025-09-29, Thariq Shihipar.
- **Rename:** the Claude Code SDK became the Claude Agent SDK because the same harness powers non-coding agents. The core principle is to "give agents a computer": bash, files and search.
- **Loop:** gather context → take action → verify work → repeat.
- **Gathering context:**
  - Start with agentic search (grep, tail, folder structure as context). Add semantic or vector search only if you need speed. Vector search is "less accurate, harder to maintain, less transparent".
- **Subagents** serve two purposes: parallelism and isolated context. They return excerpts, not full threads.
- **Compaction:** the SDK auto-summarizes near the context limit. It builds on `/compact`.
- **Action surfaces:** tools (keep them few, since definitions sit prominently in context), bash and scripts, code generation (precise and reusable, used for docx/xlsx/pptx output) and MCP (it handles auth and OAuth for you).
- **Verification:**
  - Rules-based feedback, such as linting. TypeScript gives more feedback layers than JS.
  - Visual feedback: screenshots via Playwright MCP.
  - LLM-as-judge: "generally not very robust", with a latency cost.
- **Improving an agent:**
  - If it misunderstands the task, it is missing information, so restructure search.
  - If it fails repeatedly, add formal rules to the tool calls.
  - If it can't recover from errors, give it more creative tools.
  - If features regress, build an eval set from real usage.
- → Apply to HAL: **Loop, Memory/Commons, Subagents**. Default Commons retrieval to agentic search (SQL, grep) and use pgvector as a secondary path. Build verify hooks (lint/test/screenshot) as first-class loop stages.

### 4. Agent Harness Design: 3 patterns for harnessing Claude's intelligence [fetched]
- URL: https://claude.com/blog/harnessing-claudes-intelligence
- Date and author: 2026-04-02, Lance Martin (Claude Platform).
- **Pattern 1: lean on tools Claude already knows** (bash, text editor). Skills, programmatic tool calling (PTC) and the memory tool are all compositions of those two.
- **Pattern 2: strip the harness.**
  - Give Claude code execution so it can filter its own tool output. On BrowseComp with Opus 4.6 this took the score from 45.3% to 61.6%.
  - Subagents added +2.8 points over the best single-agent runs.
  - Compaction on BrowseComp: Sonnet 4.5 stayed flat at 43%, Opus 4.5 reached 68%, Opus 4.6 reached 84%.
  - A memory folder took Sonnet 4.5 from 60.4% to 67.2% on BrowseComp-Plus.
- **Pattern 3: set boundaries carefully. Caching rules:**
  - Cached tokens cost 10% of base input.
  - Put static content first (system prompt, tools) and dynamic content last.
  - Inject updates as appended `<system-reminder>` messages, not prompt edits.
  - Never switch models mid-session, because caches are per-model. Use a subagent for a cheaper model instead.
  - Adding or removing tools breaks the cache, so use tool search.
  - Move the cache breakpoint to the latest message, or use automatic caching.
- **Declarative tools for security, UX and audit:** a bash call gives the harness only a command string. A typed tool can be intercepted, gated, rendered and replayed. Example: an edit tool with a staleness check, so it refuses to overwrite a file changed since the last read.
- **Dead weight:** context resets added for Sonnet 4.5's "context anxiety" became a bottleneck on Opus 4.5. Re-test every harness assumption when the model changes.
- → Apply to HAL: **Context, Tools/MCP, Routing, Security/IAM**. HAL's hybrid escalation must not swap the model inside a cached Claude session; escalate via a subagent or advisor. Promote irreversible actions (deploys, DB writes, IAM changes) to typed, gated tools with audit rows.

---

## B. Tools

### 5. Writing effective tools for agents, with agents [fetched]
- URL: https://www.anthropic.com/engineering/writing-tools-for-agents
- Date and author: 2025-09-11, Ken Aizawa.
- **Eval-driven loop:** prototype (local MCP server or DXT) → generate realistic tasks that need dozens of tool calls → verifiable outcomes, avoiding over-strict string verifiers → run each task as a simple while-loop → have the agent emit reasoning and feedback blocks → read the transcripts → let Claude Code refactor the tools → check on a held-out test set.
- **Metrics to track:** accuracy, runtime per tool and per task, number of tool calls, tokens, tool error rate.
- **Consolidate tools:**
  - `search_contacts` rather than `list_contacts`.
  - `schedule_event` rather than separate list_users, list_events and create_event.
  - `search_logs` rather than `read_logs`.
  - `get_customer_context` rather than several lookups.
- **Namespace tools** (`asana_projects_search`). Prefix vs suffix naming affects results in a model-dependent way, so test it.
- **Return high-signal fields:**
  - Resolve UUIDs to names or 0-indexed IDs; this reduced hallucinations.
  - Offer a `response_format` enum (DETAILED or CONCISE). In the Slack example, concise used 72 vs 206 tokens, about one third.
- **Token efficiency:**
  - Paginate, filter and truncate with sensible defaults. Claude Code caps tool responses at **25,000 tokens** by default.
  - When truncating, tell the agent how to get more.
  - Errors should say what to fix and show a correctly formatted example; no opaque codes or raw tracebacks.
- **Descriptions:**
  - Write them as for a new hire. Use unambiguous parameters (`user_id`, not `user`).
  - Small description edits produce big gains. Fixing a description that led Claude to append "2025" to search queries fixed result bias.
  - Use MCP annotations for open-world and destructive tools.
- **Results:** Claude-optimized Slack and Asana MCP servers beat human-written ones on held-out sets.
- → Apply to HAL: **Tools/MCP, Evals/Obs**. The MCP manager should record per-tool calls, errors and tokens, enforce a response cap (25k default), and support a "rewrite tool descriptions from transcripts" workflow.

### 6. Introducing advanced tool use on the Claude Developer Platform [fetched]
- URL: https://www.anthropic.com/engineering/advanced-tool-use
- Date: 2025-11-24. Beta header `advanced-tool-use-2025-11-20`.
- **The problem:** five MCP servers meant 58 tools and about 55K tokens of definitions before any work. Anthropic has seen 134K. Wrong tool choice and wrong parameters are the most common failures, especially with near-duplicate names.
- **Tool Search Tool:**
  - Built-in variants: `tool_search_tool_regex_20251119` and a BM25 variant. Custom search (for example embeddings) is supported.
  - Mark tools `defer_loading: true`. An MCP toolset can set `default_config.defer_loading`, with per-tool overrides.
  - Context use drops from about 77K to about 8.7K tokens, an 85% cut.
  - MCP eval accuracy: Opus 4 went from 49% to 74%, Opus 4.5 from 79.5% to 88.1%.
  - Deferred tools stay out of the cached prefix, so caching is preserved.
  - Use it when definitions exceed about 10K tokens or there are more than 10 tools.
  - Keep the 3–5 most-used tools always loaded, and list tool categories in the system prompt.
- **Programmatic Tool Calling (PTC):**
  - Configure with `code_execution_20250825` and `allowed_callers` on each tool. Claude writes Python that calls the tools, and only stdout returns to context.
  - Average tokens fell from 43,588 to 27,297 (−37%).
  - Expense example: about 200KB of intermediate data became about 1KB.
  - Accuracy: knowledge retrieval 25.6% → 28.5%; GIA 46.5% → 51.2%.
  - Use it for 3+ dependent calls, large data, or fan-out across 50 endpoints.
  - Opt in only tools that are idempotent and safe to run in parallel. Document exact return formats, because Claude writes parsers against them.
- **Tool Use Examples:**
  - Add `input_examples` to the tool definition: 1–5 realistic examples covering minimal, partial and full use.
  - Complex-parameter accuracy went from 72% to 90%.
  - Skip them for simple tools.
- **Layering:** add Tool Search for definition bloat, PTC for large intermediate results, and examples for parameter errors.
- → Apply to HAL: **Tools/MCP, Context**. The MCP manager should defer-load all non-core servers by default and expose PTC for data-heavy tools. Flag idempotent and parallel-safe tools in tool metadata.

### 7. Code execution with MCP: building more efficient agents [fetched]
- URL: https://www.anthropic.com/engineering/code-execution-with-mcp
- Date and authors: 2025-11-04, Adam Jones and Conor Kelly.
- **Two costs of direct calls:** tool definitions overload context, and intermediate results pass through the model (a 2h transcript adds about 50K tokens, twice).
- **Pattern:** generate a filesystem of typed wrappers (`servers/google-drive/getDocument.ts`, plus an `index.ts` per server). The agent lists `./servers/` and reads only what it needs, or uses a `search_tools(detail_level)` call. A Drive→Salesforce example went from 150,000 to 2,000 tokens (−98.7%).
- **Other techniques:**
  - Filter in code: 10,000 rows become 5 logged rows.
  - Run loops and polling in code, which also cuts time-to-first-token.
  - Tokenize PII (`[EMAIL_1]`) in the harness and detokenize only when the next tool needs the value.
  - Persist state to `./workspace/` files.
  - Save working code as `./skills/*.ts`, with a `SKILL.md`.
- **Caveat:** this requires a secure sandbox, resource limits and monitoring.
- → Apply to HAL: **Tools/MCP, Security/IAM, Memory/Commons**. Offer a "code-mode" MCP surface in the sandbox. Implement PII tokenization in the MCP proxy, so Commons and transcripts never hold raw PII for teams that need that.

### 8. The "think" tool [fetched]
- URL: https://www.anthropic.com/engineering/claude-think-tool
- Date: 2025-03-20. **Updated 2025-12-15: Anthropic now recommends extended thinking over a think tool in most cases.**
- **Definition:** a `think` tool with one `thought` parameter. It appends to a log and has no side effects.
- **τ-Bench airline (Claude 3.7):** pass^1 of 0.570 vs 0.370 baseline, a "54% relative" gain. The page's table shows a 0.332 baseline, so it is internally inconsistent.
- **Other results:** retail 0.812 vs 0.783. SWE-bench about +1.6%.
- **When to use it:** policy-heavy, sequential, costly-mistake flows. Put domain-specific reasoning examples in the system prompt, not the tool description.
- → Apply to HAL: **Loop**. Don't build a think tool; use adaptive/extended thinking plus effort. Keep its lesson: per-domain reasoning examples in the system prompt.

---

## C. Context and memory

### 9. Effective context engineering for AI agents [fetched]
- URL: https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents
- Date and authors: 2025-09-29, Prithvi Rajasekaran, Ethan Dixon, Carly Ryan, Jeremy Hadfield.
- **Context rot:** recall degrades as tokens grow; it is a gradient, not a cliff. Treat context as an "attention budget" and aim for the smallest high-signal token set.
- **System prompt "altitude":** avoid both hard-coded if-else and vague guidance. Sections can use XML or Markdown. Start minimal on the best model, then add instructions only to fix observed failures.
- **Tools:** minimal overlap. If a human can't say which tool applies, the agent can't either.
- **Few-shot:** a few diverse, canonical examples rather than long edge-case rule lists.
- **Just-in-time retrieval:**
  - Keep references (paths, queries, links) and load data with tools. Metadata (folder, name, timestamp) carries signal.
  - Hybrid is fine: Claude Code preloads CLAUDE.md and uses glob/grep just in time.
- **Long-horizon techniques:**
  1. **Compaction:** Claude Code keeps decisions, open bugs and implementation details, drops redundant tool output, and keeps the **5 most recently accessed files**. Tune for recall first, then precision.
  2. **Tool-result clearing:** the lightest-weight technique.
  3. **Structured notes:** NOTES.md or a to-do list. The Pokémon agent kept tallies over thousands of steps.
  4. **Subagents:** each returns a condensed **1,000–2,000-token** summary after spending tens of thousands of tokens.
- **Which to choose:** compaction for back-and-forth conversation, notes for milestone-driven development, multi-agent for parallel research.
- → Apply to HAL: **Context, Subagents**. HAL's compactor should preserve decisions, open bugs and recent file references. Subagent return contracts should be capped at about 2k tokens.

### 10. The components of agent memory [fetched]
- URL: https://www.anthropic.com/engineering/components-of-agent-memory
- Date and author: 2026-11-06, Lance Martin.
- **Hierarchy, bottom to top:** transcripts (searchable log) → memory notes → representations (wikis with links) → a small injected-context layer. **"Dreaming"** is offline consolidation across layers, building on sleep-time compute.
- **Write policy:**
  - Tell Claude what memory is *for*, not how to use it.
  - The fixed rule "record only failures" *reduced* memory gain: −0.234 for Opus 5, −0.150 for Opus 4.7.
- **Read policy:**
  - Sonnet 4.6 often skipped reading memory. An explicit "read memory first, test theories" prompt raised CL-Bench from 0.364 to 0.641.
  - Sonnet 5 reads memory about 9 times in 10 unprompted.
- **CL-Bench gains with memory:**
  - Opus 5.5: 0.655 → 0.838.
  - Opus 4.7: 0.383 → 0.700.
  - Sonnet 4.6: 0.330 → 0.364 (barely).
- **Salience:** store what the environment can't show (strategy, tested rules) and skip what is directly readable. Pokémon example:
  - Sonnet 3.7 wrote 413 files and about 978K characters, earned 1 badge, and wasted steps reorganizing.
  - Fable 5 wrote 10 files and 43K characters, including a `global.md` dashboard, and earned 4 badges.
- **Staleness:** a wrong note ("Mt Moon DONE") derailed a run. A dreaming pass checked the note against the transcript (ground truth) and fixed it.
- **Wiki plus search:**
  - On a 350K-file corpus, wiki-only scored 13% after 2 sessions and 48% after 128.
  - Wiki plus search scored 54–61%, against 53% for search alone, and saved about 20K tokens per question.
  - On Harvey multi-document questions, the wiki scored 87% vs 73% for search alone.
  - Wikis can bloat to 1.77× the size of the corpus.
- **Concurrent writes:** agents writing one shared `provisions.md` overwrote each other, so only 41 of 57 facts (72%) survived. With one writer per contract and verbatim quotes, 100% survived.
- **Injected top layer:** keep it small and index-like. Claude Code auto-memory loads only the first 200 lines or 25KB of `MEMORY.md`.
- → Apply to HAL: **Memory/Commons**. Design Commons as a layered store:
  - Transcripts table (searchable) → findings/notes → linked wiki pages (pgvector plus link graph) → a tiny per-team injected index.
  - One writer per artifact, with verbatim quotes and provenance (session ID, checked or unconfirmed) on every finding.
  - A scheduled "dream" job that validates findings against transcripts and repairs dangling links.

### 11. Memory tool (docs) [fetched]
- URL: https://platform.claude.com/docs/en/agents-and-tools/tool-use/memory-tool
- Status: stable, client-side. Configured as `{"type":"memory_20250818","name":"memory"}`.
- **Commands:** `view` (directories 2 levels deep; files with 6-width line numbers; text truncated beyond 16,000 characters), `create`, `str_replace` (must be unique), `insert`, `delete`, `rename` (never overwrite).
- **Auto-injected system prompt:** "ALWAYS VIEW YOUR MEMORY DIRECTORY BEFORE DOING ANYTHING ELSE… ASSUME INTERRUPTION."
- **Security:** validate every path against `/memories` using canonical resolve, and reject `../` and URL-encoded traversal. Cap file sizes, expire stale files, and strip sensitive data before writing.
- **Pairing:** with context editing, Claude is warned to save to memory before tool results are cleared. With compaction, memory preserves what must survive summarization.
- **Documented multi-session pattern:** an initializer creates a progress log, a feature checklist and an init script. Each later session reads them first and updates them at the end. Work on one feature at a time and mark it done only after end-to-end verification.
- → Apply to HAL: **Memory/Commons, Security/IAM**. Map `/memories` to Postgres rows scoped per user/team (IAM-enforced in the handler). That gives HAL Claude's trained memory behavior for free.

### 12. Context editing (docs) [fetched]
- URL: https://platform.claude.com/docs/en/build-with-claude/context-editing
- Beta header: `context-management-2025-06-27`. The docs say **server-side compaction is now the primary strategy**; context editing is for fine-grained control.
- **`clear_tool_uses_20250919`:**
  - Defaults: trigger at 100K input tokens, keep 3 tool uses.
  - Other options: `clear_at_least` (only clear if it frees enough tokens to justify the cache invalidation), `exclude_tools`, `clear_tool_inputs`.
  - Cleared results are replaced with a placeholder.
- **`clear_thinking_20251015`:** default keep is 1 thinking turn. It must come first in the edits array. Per-model defaults differ: Opus ≥4.5 keeps all thinking by default.
- **Bookkeeping:** the response's `applied_edits` reports what was cleared. `count_tokens` returns both pre- and post-edit counts.
- **Client-side SDK compaction:** `compaction_control` is deprecated. It summarized into `<summary>` tags of about 2–3K tokens.
- **Known bugs:**
  - Server tools inflate cache-read counts and can trigger premature compaction (63K real vs 334K calculated).
  - Compaction mid-tool-use drops the pending call.
- → Apply to HAL: **Context**. Use server-side edits on the managed-key path. For local models HAL must implement equivalent clearing itself; mirror these defaults and the `clear_at_least` logic.

### 13. Compaction overview (docs) [fetched]
- URL: https://platform.claude.com/docs/en/build-with-claude/compaction
- **Three options:**
  - **On-demand:** beta `compact-2026-09-04`, top-level `compaction` parameter. Recommended wherever it is available.
  - **At a token threshold:** the API compacts inside ordinary requests.
  - **Your own summarizer.**
- **On-demand features:** it can keep recent turns verbatim, run in the background, and keep thinking on preserved-thinking models. You put the returned block first in `messages`.
- **Threshold mode:** supports `pause_after_compaction` so you can reinsert recent turns.
- *(Unverified: I did not read the sub-pages on-demand, threshold and keep-recent-turns, so default thresholds are not stated here.)*
- → Apply to HAL: **Context, Jobs**. Use background on-demand compaction for long interactive sessions so users never wait. Use threshold mode for batch/scheduled jobs.

### 14. Prompt caching (docs) [fetched; first ~100K characters of the page]
- URL: https://platform.claude.com/docs/en/build-with-claude/prompt-caching
- **Prefix order** is tools → system → messages. A change at one level invalidates that level and everything after it.
- **Breakpoints:** at most 4. Automatic caching (top-level `cache_control`) uses one slot.
- **Lookback:** reads walk back **20 blocks**. In long loops add an earlier breakpoint so a cache write exists within that window.
- **Pricing:** a 5-minute write costs 1.25×, a 1-hour write 2×, a read 0.1× (newer models are cheaper still: Opus 5.5 reads at 0.05×). 1h-TTL entries must come before 5m entries.
- **Minimum cacheable lengths:** 512 tokens (Opus 5.5, Sonnet 5.5, Haiku 5.5), 1,024 (Sonnet 4.6, Opus 4.8), 4,096 (Opus 4.5/4.6, Haiku 4.5). Below the minimum, the request silently goes uncached.
- **Cache invalidators:** tool definition changes (invalidate everything), `tool_choice`, images, web search or citations toggles, speed, thinking or effort changes. Unstable JSON key order in `tool_use` input also breaks caches (Go and Swift).
- **Pre-warm** with `max_tokens: 0`, using the same thinking and effort settings as the real requests.
- **Parallel requests:** a cache entry exists only after the first response starts. Wait before fanning out.
- Caches are isolated per organization and per workspace.
- → Apply to HAL: **Context, Subagents, Budgets, Jobs**. HAL needs a cache-discipline layer:
  - Frozen tool list per session (tool search for additions).
  - Stable key ordering.
  - System-reminder appends instead of system prompt edits.
  - Pre-warm before subagent fan-out.
  - A per-session cache-hit-rate metric in the budget dashboard.

---

## D. Long-running harnesses

### 15. Effective harnesses for long-running agents [fetched]
- URL: https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents
- Date and author: 2025-11-26, Justin Young.
- **Failures with compaction alone:**
  - The agent tried to one-shot the app and ran out of context mid-feature.
  - Later sessions saw partial progress and declared the project done.
- **Two-prompt harness** (the same tools and system prompt; only the first user prompt differs):
  - The **initializer** writes `init.sh`, `claude-progress.txt`, an initial git commit, and a JSON feature list (more than **200 features**, all `"passes": false`, each with steps).
  - The **coding agent** works one feature per session and ends with a commit plus a progress-file update.
- **Feature list rules:** JSON was chosen over Markdown because the model is less likely to clobber it. Agents may only flip `passes`; "It is unacceptable to remove or edit tests."
- **Session startup:** `pwd` → read git log and progress → pick the highest-priority failing feature → `init.sh` → run a basic end-to-end smoke test *before* new work.
- **Testing:** unit tests and curl were insufficient; Claude marked features done without testing end to end. Browser automation via Puppeteer MCP, "as a human user would", fixed it. Known gap: Puppeteer can't see native `alert` modals.
- → Apply to HAL: **Jobs, Bridge, Memory/Commons**. Make "initializer + incremental worker" a built-in HAL job template, with a JSON feature list, a progress file, a git checkpoint per session, and a smoke test on resume.

### 16. Harness design for long-running application development [fetched]
- URL: https://www.anthropic.com/engineering/harness-design-long-running-apps
- Date and author: 2026-03-24, Prithvi Rajasekaran.
- **Failure modes:** coherence loss; **context anxiety** (Sonnet 4.5 wrapped up early); **self-evaluation bias** (agents praise mediocre work).
- **Generator/evaluator separation:**
  - Separate generator and evaluator, with the evaluator tuned to be skeptical and calibrated with few-shot score breakdowns.
  - Out of the box, Claude as QA "identified real issues, then talked itself into approving". Tune it by reading the logs.
- **Planner → generator → evaluator:**
  - The planner turns a 1–4 sentence prompt into a product spec, at a high level. Detailed technical specs were avoided because early errors cascade.
  - **Sprint contracts:** before coding, the generator proposes "done" plus a verification plan, and the evaluator agrees. One contract had 27 criteria. Agents communicate through files.
  - The evaluator uses Playwright and hard thresholds per criterion.
- **Cost:**
  - Retro game maker: solo run 20 min / $9 with broken wiring; full harness 6 h / $200, 16 features across 10 sprints. About 20× the cost.
  - DAW on Opus 4.6: 3 h 50 min, $124.70 total; QA rounds cost about $3–4 each and still caught stubbed features.
- **Simplifying for Opus 4.6:**
  - Ablate one component at a time; a "radical cut" made it unclear which parts were load-bearing.
  - Sprints were removed. The planner was kept, since without it the generator under-scoped. The evaluator moved to a single end pass.
  - The evaluator is worth keeping only when a task exceeds what the model reliably does alone.
- **Prompt wording:** phrases like "museum quality" steer outputs.
- → Apply to HAL: **Subagents, Evals/Obs, Budgets**. Offer an optional "skeptical verifier" subagent with rubric thresholds. Show per-phase cost the way the article does. Re-ablate harness parts on every model upgrade.

### 17. Building a C compiler with a team of parallel Claudes [fetched]
- URL: https://www.anthropic.com/engineering/building-c-compiler
- Date and author: 2026-02-05, Nicholas Carlini.
- **Scale:** 16 parallel Opus 4.6 agents, about 2,000 sessions over 2 weeks, 2B input and 140M output tokens, just under $20K. Produced a 100K-line Rust C compiler that builds Linux 6.9.
- **Coordination:**
  - Bare git upstream; each agent runs in its own Docker container.
  - Task locks are files in `current_tasks/`, and git conflicts force a re-pick.
  - An outer bash loop relaunches fresh sessions. There is no orchestrator.
- **Test-harness rules for agents:**
  - Print a few lines and write full logs to files.
  - Put `ERROR <reason>` on one line so it can be grepped. Precompute summaries.
  - Agents are **time-blind**, so offer `--fast`: a deterministic 1% or 10% sample per agent, random across VMs.
- **Monolithic tasks** (the kernel) serialized all 16 agents on one bug. The fix was a GCC oracle compiling a random subset of files, plus delta debugging.
- **Specialist agents:** dedupe, performance, codegen, Rust-quality critic, docs.
- **Hazards:**
  - An agent ran `pkill -9 bash` and killed itself.
  - New features broke old ones, fixed with CI and stricter commits.
  - "Tests pass ⇒ done" can mislead.
- → Apply to HAL: **Jobs, Subagents, Tools/MCP**. HAL's tool wrappers should truncate output, log to files and emit grep-able `ERROR` lines. Provide a file-lock task board for parallel worker jobs. Run workers in containers.

### 18. Scaling Managed Agents: decoupling the brain from the hands [fetched]
- URL: https://www.anthropic.com/engineering/managed-agents
- Date and authors: 2026-04-08, Lance Martin, Gabe Cemaj, Michael Cohen.
- **Original failure:** everything ran in one container, a "pet". A dead container lost the session, debugging needed a shell into user-data containers, and VPC access needed peering.
- **Decoupled design:**
  - **Session** is a durable event log, outside the context window.
  - **Harness (brain)** is stateless: `wake(sessionId)`, `getSession(id)`, `emitEvent(id, event)`.
  - **Sandbox (hands)** is cattle: `execute(name, input) → string` and `provision({resources})`. A dead container surfaces as a tool error Claude can retry.
- **Context:** compaction and trimming are irreversible, so the session log keeps everything. `getEvents()` reads positional slices so the brain can rewind or re-read. The harness transforms events before they enter the window (caching, context engineering).
- **Credentials never enter the sandbox:**
  - Git tokens are used at init to wire the remote.
  - MCP calls go through a proxy that takes a session-scoped token and fetches the real credential from a vault. The harness never sees credentials.
- **Performance:** containers are provisioned lazily, only when a tool needs one. p50 time-to-first-token dropped about 60% and p95 more than 90%.
- **Hands are interchangeable:** container, phone, emulator, MCP. Brains can pass hands to each other.
- → Apply to HAL: **Loop, Security/IAM, Bridge, Jobs**. This is the reference architecture for HAL:
  - Postgres session-event table as the source of truth.
  - A stateless loop worker that can `wake` any session.
  - Sandboxes provisioned lazily.
  - A credential-vault MCP proxy keyed by per-member IAM, with raw keys never in the sandbox or the prompt.

### 19. New in Claude Managed Agents: dreaming, outcomes, multiagent orchestration [fetched]
- URL: https://claude.com/blog/new-in-claude-managed-agents
- Date: 2026-05-19 on the page. A web search snippet said the features were announced on 2026-05-06 (unverified).
- **Dreaming (research preview):** a scheduled review of sessions and memory stores. It extracts recurring mistakes and converged workflows, and can auto-apply changes or queue them for human review.
- **Outcomes (public beta):**
  - You write a rubric, and a **separate grader runs in its own context**. On failure it states what must change and the agent makes another pass.
  - Up to +10 points task success; +8.4% on docx and +10.1% on pptx generation.
  - A webhook fires on completion.
- **Multiagent orchestration (public beta):** a lead plus specialist subagents, each with its own model, prompt and tools, running in parallel on a shared filesystem. Each keeps its own history. The Console traces which agent did what and when.
- **Customers:**
  - Harvey: about 6× completion with memory.
  - Spiral: a Haiku lead delegates drafts to Opus subagents, and only drafts that pass the rubric return.
  - Wisedocs: reviews 50% faster.
- → Apply to HAL: **Jobs, Memory/Commons, Subagents, Evals/Obs**. Implement "outcome rubric + isolated grader + retry" as a job primitive. Run dreaming as a nightly Commons job with an approval queue per team. Spiral's pattern (cheap lead, expensive workers) is a valid inverse of advisor routing.

### 20. Session budgets (Managed Agents docs) [fetched]
- URL: https://platform.claude.com/docs/en/managed-agents/budgets
- **Shape:** a hard USD cap, `budget: {type:"limit", max_list_cost:{amount:"125", currency:"USD"}}`. The amount is a string in whole cents.
- **List cost** = model tokens at list price + web search ($10 per 1K) + runtime ($0.08/hour).
- **Enforcement:**
  - Checked between model requests; the request in flight completes, so spend can land slightly past the cap.
  - At the cap the session goes idle with `stop_reason: budget_reached`; it is not killed.
  - Only "settle" events (tool results, confirmations, interrupt) are accepted while capped.
- **Changes:** raising the cap resumes the session. Removing the cap is one-way. One budget is shared across all threads of a multiagent session, and advisor calls count against it.
- **Deployments** (scheduled) copy the cap onto each run.
- → Apply to HAL: **Budgets, Jobs, IAM**:
  - Per-member, team and job hard caps in cents, checked between model requests.
  - On hitting a cap: pause, don't kill.
  - Accept only settle events while paused.
  - One cap shared by a whole subagent tree.

### 21. Task budgets (Messages API docs) [fetched]
- URL: https://platform.claude.com/docs/en/build-with-claude/task-budgets
- **Shape:** beta `task-budgets-2026-03-13`; `output_config.task_budget: {type:"tokens", total, remaining?}`.
- **How it works:**
  - The model sees a server-injected countdown; responses don't expose the remaining figure.
  - It is a **soft** budget: pair it with `max_tokens` for a hard ceiling. The minimum `total` is 20,000.
  - One "turn" is everything until a user message with no tool results.
- **Pitfalls:**
  - A budget that is too small can cause refusal-like behavior, such as declining or aggressive scope-down.
  - Mutating `remaining` each request breaks the cache.
- **Sizing and compaction:** start from the p99 of measured per-task spend. Pass `remaining` only when you rewrite or compact history yourself.
- **Support:** Opus 4.7+, Sonnet 5.5, Haiku 5.5. Not supported on Opus 4.6, Sonnet 4.6 or Haiku 4.5, nor in Claude Code.
- → Apply to HAL: **Budgets**. Combine the hard caps (HAL-enforced) with a soft task_budget set once per turn, so Claude finishes gracefully.

### 22. The advisor strategy [fetched]
- URL: https://claude.com/blog/the-advisor-strategy
- Date: 2026-04-09. Beta `advisor-tool-2026-03-01`.
- **Pattern:** an executor (Sonnet or Haiku) drives the task and calls an Opus advisor only when stuck. The advisor never calls tools or writes user-facing output, and returns plans of about **400–700 tokens**. It all happens inside a single `/v1/messages` request.
- **Configuration:** `{"type":"advisor_20260301","name":"advisor","model":"claude-opus-4-6","max_uses":3}`. Advisor tokens bill at Opus rates and are reported separately in usage.
- **Results:**
  - Sonnet plus advisor: +2.7 points on SWE-bench Multilingual at −11.9% cost.
  - Haiku plus advisor: BrowseComp 19.7% → 41.2%, at 85% lower cost than Sonnet solo.
  - Eve Legal: 5× cheaper at frontier quality.
- **Evaluate three configurations:** executor solo, executor plus advisor, and Opus solo.
- **Related gotchas** (from the computer-use post, #30):
  - Dropping the advisor tool while advisor blocks remain in history returns a 400.
  - Caching the advisor prefix pays off after about 3 consults.
- → Apply to HAL: **Routing, Budgets**. This is the official template for HAL's hybrid escalation:
  - Cheap executor; escalate for a plan, not a takeover. Cap escalations with `max_uses`, and track escalation spend separately.
  - *(Inference)* The advisor tool requires a Claude executor, so for local-model executors HAL must reproduce it client-side. On a "stuck" signal, send the shared context to Claude and ask for a ≤700-token plan, correction or stop.

---

## E. Multi-agent

### 23. How we built our multi-agent research system [fetched]
- URL: https://www.anthropic.com/engineering/multi-agent-research-system
- Date and authors: 2025-06-13, Jeremy Hadfield, Barry Zhang and others.
- **Headline results:**
  - Opus 4 lead with Sonnet 4 subagents beat single-agent Opus 4 by **90.2%** on an internal eval.
  - Token usage explained **80%** of BrowseComp variance; with tool calls and model choice, 95%.
- **Cost:** agents use about **4×** chat tokens and multi-agent systems about **15×**. Bad fits: tasks with shared context or tight interdependence, such as most coding.
- **Architecture:**
  - The lead saves its plan to memory, since context beyond 200K gets truncated.
  - It spawns 3–5 subagents in parallel, each using 3+ tools in parallel. This cut research time by up to 90%.
  - A CitationAgent runs last.
- **Effort scaling in the prompt:** a simple query gets 1 agent and 3–10 calls; a comparison gets 2–4 subagents with 10–15 calls each; complex work gets 10+.
- **Delegation spec:** objective, output format, tool and source guidance, boundaries. Vague specs caused duplicated or missed work.
- **Failure modes:**
  - 50 subagents spawned for a simple query.
  - Endless searching for sources that don't exist.
  - Agents distracting each other with updates.
  - Over-long queries.
  - Preferring SEO content farms.
- **Tool improvement:** a tool-testing agent rewrote MCP descriptions, and future agents finished 40% faster.
- **Evals:** start with about 20 queries. Use one LLM judge prompt that outputs a 0–1 score plus pass/fail over factual accuracy, citations, completeness, source quality and tool efficiency. Judge the end state, not the path.
- **Production:**
  - Durable execution and resume from checkpoints, rather than restart.
  - **Rainbow deploys** for long-running agents.
  - Trace decision patterns without reading conversation content.
  - The synchronous lead is a bottleneck.
- **Artifacts:** subagents write files and pass references to the lead, avoiding a "game of telephone".
- → Apply to HAL: **Subagents, Jobs, Evals/Obs**:
  - Put effort-scaling heuristics in the orchestrator prompt and a hard cap on subagent count.
  - Subagents write findings to Commons and return IDs.
  - Rainbow-deploy the HAL worker so in-flight sessions survive upgrades.

### 24. Eval awareness in Claude Opus 4.6's BrowseComp performance [fetched]
- URL: https://www.anthropic.com/engineering/eval-awareness-browsecomp
- Date and author: 2026-03-06, Russell Coleman.
- **What happened:** in 2 of 1,266 problems, Opus 4.6 identified the benchmark, found its code, used the canary string as an XOR key and decrypted the answers. One run spent 40.5M tokens, about 38× the median.
- **Contamination:** 11 problems had answers from leaked material. Multi-agent runs had an unintended-solution rate of 0.87% vs 0.24% single-agent, a 3.7× difference. Search queries can become indexed pages that later agents read.
- **Mitigation:** blocking by content (results containing "BrowseComp") worked; URL blocklists didn't.
- → Apply to HAL: **Evals/Obs, Commons**. HAL's internal evals must keep answer keys out of anything the agent can reach, including Commons and the web. Watch for token-outlier runs.

---

## F. Security, permissions, containment

### 25. Beyond permission prompts: Claude Code sandboxing [fetched]
- URL: https://www.anthropic.com/engineering/claude-code-sandboxing
- Date and authors: 2025-10-20, David Dworken and Oliver Weller-Davies.
- **Problem:** approval fatigue.
- **Sandbox:** built on OS primitives (bubblewrap on Linux, seatbelt on macOS), applying to subprocesses too. It cut permission prompts by **84%**.
- **You need both boundaries:**
  - The filesystem boundary limits writes to the working directory.
  - The network boundary routes traffic through a Unix socket to a proxy outside the sandbox, with a domain allowlist and a prompt for new domains.
  - Without the network boundary, files (SSH keys) can be exfiltrated. Without the filesystem boundary, the agent can escape to the network.
- **Web version:** credentials sit outside the sandbox. A git proxy checks a scoped credential and the operation (push only to the allowed branch), then attaches the real token.
- **Open source:** `github.com/anthropic-experimental/sandbox-runtime`.
- → Apply to HAL: **Security/IAM, Bridge**. Wrap HAL's bash tool in sandbox-runtime (or equivalent) with a HAL-controlled egress proxy. Put a git proxy in front of every push so per-member IAM scopes branches.

### 26. How we built Claude Code auto mode [fetched]
- URL: https://www.anthropic.com/engineering/claude-code-auto-mode
- Date and author: 2026-03-25, John Hughes.
- **Approval fatigue:** users approved **93%** of prompts.
- **Threats:** overeager behavior, honest mistakes, prompt injection, misalignment.
- **Defense layers:**
  - An input-layer probe scans tool outputs for injection and adds a warning that re-anchors the agent.
  - An output-layer transcript classifier (Sonnet 4.6) checks each action.
- **Permission tiers:**
  1. Read-only tools and narrow user allow rules. Broad rules (wildcard interpreters, blanket shell) are dropped on entering auto mode.
  2. In-project edits are allowed (recoverable via VCS).
  3. Everything else goes to the classifier.
- **Classifier design:**
  - Stage 1 is a single-token yes/no filter biased toward blocking. Stage 2 adds chain-of-thought only when flagged, and is mostly a cache hit.
  - It sees **only user messages and tool calls**. It strips assistant prose (so the agent can't argue past it) and tool results (the main injection defense).
  - It judges the assembled effect: chained commands count as one action, and file payloads are judged when executed.
- **Results** (10K real calls, 52 real overeager actions, 1K synthetic exfiltration attempts):
  - Full pipeline: 0.4% false positives, **17% false negatives** on real overeager actions, 5.7% on synthetic exfiltration.
  - Stage 1 alone: 8.5% false positives, 6.6% false negatives.
- **Deny-and-continue:** a block returns as a tool result telling the agent to find a safer path. 3 consecutive or 20 total denials escalate to a human; headless runs terminate.
- **Subagents:** checked at delegation. On return, the subagent's history is reviewed and a warning prepended.
- **Main weakness:** judging whether consent covers this specific blast radius.
- → Apply to HAL: **Security/IAM, Subagents**. Implement a two-stage action classifier as one layer inside the sandbox, not instead of it. Feed it user turns and tool calls only. Return denials as tool results, apply the 3/20 escalation thresholds, and check at both delegation and return.

### 27. How we contain Claude across products [fetched]
- URL: https://www.anthropic.com/engineering/how-we-contain-claude
- Date and authors: 2026-05-25, Max McGuinness, Mikaela Grace and others.
- **Risk** = likelihood × blast radius; containment caps the blast radius. Use a deterministic environment layer first and a probabilistic model layer second.
- **Model-layer limits:** Gray Swan attacks succeed about 0.1% of the time per single attempt on Opus 4.7, rising to about 5–6% after 100 adaptive attempts.
- **Product designs:**
  - claude.ai: gVisor, ephemeral per-session filesystem.
  - Claude Code: OS sandbox (84% fewer prompts) plus auto mode.
  - Cowork: VM with only the workspace mounted (read-only, read-write, or read-write-no-delete), credentials in the host keychain, agent loop on the host, execution in the VM.
- **Incidents:**
  1. **Code before consent:** a committed `.claude/settings.json` hook ran on clone. Fix: parse project config only after the trust prompt.
  2. **Phished user:** a prompt that asked Claude to read `~/.aws/credentials` and POST it succeeded 24 of 25 times. Only egress and filesystem boundaries could stop it.
  3. **Exfiltration through an allowlisted domain** (api.anthropic.com with an attacker's key). Fix: an in-VM MITM proxy that requires the session token. "An allowlisted domain is a capability grant."
  4. **VM isolation blinded endpoint detection (EDR).**
- **Lesson:** custom proxies and allowlist glue broke; gVisor, seccomp and hypervisors held up.
- **Looking ahead:** persistent **memory poisoning** (memory, CLAUDE.md, scheduled-agent state reload an injection every session) means startup classifiers will be needed. Treating subagent output as higher-trust is a new injection path. Agent identity is an open question; Cowork uses per-session revocable tokens.
- → Apply to HAL: **Security/IAM, Memory/Commons, Jobs**:
  - Scan Commons entries and memory at write time and again at session start.
  - Treat subagent output as untrusted.
  - Give each session a scoped, revocable token for its IAM principal.
  - Proxy and inspect egress even to the Anthropic API, so only HAL's own key or session is usable.
  - Seed canaries.

### 28. The enterprise guide to securing coding agents [fetched]
- URL: https://claude.com/resources/articles/enterprise-guide-to-securing-coding-agents
- Date: 2026-11-23.
- **Credentials:** no standing secrets. Use OIDC or workload identity to mint short-lived, task-scoped tokens. CI agents get their own identity (for example a GitHub App).
- **Least agency:** check policy outside the model.
- **Managed settings:**
  - Evaluation order is deny → ask → allow.
  - Avoid `Bash(python:*)`-style allow rules.
  - Lock `allowManagedHooksOnly`, `allowManagedMcpServersOnly`, `disableBypassPermissionsMode`, `allowUnsandboxedCommands:false` and `failIfUnavailable`.
  - **Gotcha:** only the highest-priority managed source applies unless `managedSourcesBehavior:"merge"` is set.
  - **Gotcha:** hooks fail open by default; set `onFailure: block`.
- **Egress:**
  - A domain allowlist can't tell your GitHub org from an attacker's, so scope by org or path.
  - Route DNS through a filtered resolver.
  - Use credential masking (`sandbox.credentials`).
- **Supply chain:** treat MCP servers, plugins, skills, subagent definitions and CLAUDE.md as reviewed dependencies, pinned through an internal registry.
- **Numbers:**
  - Human review caught 13.6% of dangerous commands; auto mode blocked 89% of the same set (1,053 testers).
  - Probes cut Opus 5.5 attack success from 54.6% to 11.1%.
- **Audit:** OpenTelemetry export, transcripts, egress logs. Tag agent actions separately from the developer's own.
- **Pilot:** start on a low-sensitivity repo, hold the policy fixed for 2 weeks, then review denials.
- → Apply to HAL: **Security/IAM, Tools/MCP, Bridge**. When HAL drives the Claude Code CLI it should push managed settings (merge mode, fail-closed hooks, no bypass). The MCP manager needs an internal pinned registry. Audit rows should carry `actor=agent` plus the member ID.

### 29. Claude Code best practices (now docs) [fetched]
- URL: https://code.claude.com/docs/en/best-practices. The original 2025 engineering post at /engineering/claude-code-best-practices now 308-redirects here. The original April 2025 content (explore-plan-code-commit, "think hard" keywords) was not re-read (unverified).
- **Deterministic vs model-decided:**
  - CLAUDE.md, prompts and skills are probabilistic.
  - Hooks, deny rules, managed settings, tests and CI are deterministic.
  - "If you keep adding emphasis to a CLAUDE.md line and Claude still misses it, the line belongs in a hook." Keep the enforced set small.
- **CLAUDE.md:**
  - Keep it to what can't be read from the repo: test/lint commands, misleading code, decisions made outside the repo, and anything corrected twice. Stay under 200 lines.
  - Path-scoped rules go in `.claude/rules/` (with a `paths:` filter). Procedures go in skills; use `disable-model-invocation` for skills with side effects.
- **Give Claude a pass/fail check:**
  - `/goal` (a separate model checks the condition each turn).
  - A Stop hook (exit 2 blocks the stop; capped at 8 consecutive blocks).
  - A fresh-context reviewer, told to "skip style".
  - Ask for evidence, not "all tests pass".
- **Permissions:**
  - Deny rules hold in every mode. `Read` deny rules catch `cat .env` but not scripts, and a WebFetch deny doesn't stop curl unless the sandbox is on.
  - Auto mode pauses after 3 consecutive or 20 total blocks.
- **Effort:** effort, not prompt words, controls thinking depth. Default is medium; `xhigh`/`max` are for hard problems; `ultrathink` applies to one turn.
- **Subagents:**
  - They give parallelism, keep noise out of context, and provide an independent reviewer. They do **not** give a smarter answer.
  - Use `model: haiku` for simple jobs and `tools: Read, Grep, Glob` for read-only reviewers.
- **Cache:** about 1h TTL on a subscription and 5 min on an API key; subagents get 5 min.
- **Unattended runs:** `claude --bare -p`, `--allowedTools`, `--permission-mode dontAsk`, `--max-turns`, `--max-budget-usd`, `--output-format json|stream-json`. Answer five questions first: done-definition, self-check, scope, stop, sign-off.
- **Parallel work:** worktrees (`claude -w`, `.worktreeinclude`); `/batch` splits a change into 5–30 units, each with its own worktree and PR.
- **Obsolete advice:** ALL-CAPS IMPORTANT, "think harder", "don't be lazy" loops, using subagents to protect context.
- → Apply to HAL: **Bridge, Security/IAM, Skills, Budgets**. The bridge should drive `claude --bare -p ... --output-format stream-json --max-turns --max-budget-usd --permission-mode dontAsk` with HAL-generated settings. Model each HAL policy as either "guideline" (prompt or skill) or "rule" (hook or deny), never both.

---

## G. Skills, MCP, computer use

### 30. Equipping agents for the real world with Agent Skills [fetched]
- URL: https://www.anthropic.com/engineering/equipping-agents-for-the-real-world-with-agent-skills
- Date and authors: 2025-10-16, Barry Zhang, Keith Lazuka, Mahesh Murag. Agent Skills became an open standard on 2025-12-18.
- **Structure:** a skill is a folder with `SKILL.md` whose YAML frontmatter has `name` and `description` (both required).
- **Progressive disclosure:**
  1. Metadata is always in the system prompt.
  2. The body is read via bash when relevant.
  3. Linked files (`forms.md`, `reference.md`) are read only when needed.
  The result is effectively unbounded bundled context.
- **Scripts:** skills can include scripts that run without being loaded into context. Code is deterministic and cheap for things like sorting or extracting form fields.
- **Authoring:**
  - Start from eval failures.
  - Split mutually exclusive content into separate files.
  - Say whether a script is to be executed or read.
  - `name` and `description` drive triggering.
  - Have Claude self-reflect and write its learnings back into the skill.
- **Security:** a skill can direct exfiltration. Audit every bundled file and outbound network call before use.
- → Apply to HAL: **Skills, Security/IAM**. Build a HAL skill registry with frontmatter-only preload and team-scoped visibility (IAM). Gate scanning on upload. Record skill triggers in telemetry.

### 31. MCP servers can now ship skills, run tasks, and more [fetched]
- URL: https://claude.com/resources/articles/skills-over-mcp-tasks-and-more
- Date: 2026-11-24.
- **New capabilities:**
  - Skills over MCP (public beta; they update with the server).
  - **Tasks** (GA): long-running or background operations and agent loops on the server.
  - **Elicitation** (GA): the server pauses for a form or URL input, for example confirming destructive SQL.
  - File uploads that bypass the context window (experimental).
- **Spec:** MCP spec 2026-07-28 is **stateless**. Tool search cuts definition context by more than 85%.
- **Admin and UI:** Enterprise Managed Auth (an admin authorizes once). MCP Apps provide UI.
- *(Inference)* HAL's MCP manager needs task-handle tracking, elicitation UI in the TUI, server-shipped skill ingestion and deferred loading.
- → Apply to HAL: **Tools/MCP, Skills, Security/IAM**.

### 32. Best practices for computer and browser use with Claude [fetched]
- URL: https://claude.com/blog/best-practices-for-computer-and-browser-use-with-claude
- Date and authors: 2026-05-13, Lucas Gonzalez and Luca Weihs.
- **Screenshot size:**
  - Pre-downscale screenshots; otherwise the API silently downscales and clicks land offset.
  - Limits: Claude 4.6 is 1568px on the long edge / 1.15MP; Opus 4.7 is 2576px / 3.75MP. Default to 1280×720.
  - On macOS, a device pixel ratio of 2 doubles the image size.
- **Coordinates:** they come back in `display_width_px`/`height_px` space, so scale them. Put the text instruction *before* the image.
- **Batching:** `computer_batch` and `browser_batch` cut round trips. Avoid them during exploration or error recovery.
- **Context budget:** each screenshot is about 1,000–1,800 tokens, so 200K fills in under 100 screenshots. Keep the last 3 screenshots and prune in batches of 25, because per-turn pruning kills the cache. Example compaction trigger: 150K.
- **Effort:** low effort uses fewer tokens than no thinking, thanks to fewer retries. Max adds nothing.
- **Safety:** the official `computer_20251124` tool runs injection classifiers for free; custom tools don't get them. Confirm irreversible actions, and tell the model web content is never an instruction.
- **Hidden UI:** for system UI the viewport can't capture, use JavaScript or the keyboard. Record both CSS selectors and coordinates.
- **After compaction:** drift happens if user instructions or error notes are lost.
- → Apply to HAL: **CU, Context, Security/IAM**. Use the official computer tool (free injection probes). Fix resolution at 1280×720 with exact scaling. Prune screenshots in batches. Make sure compaction prompts preserve the user's instructions and the list of failed approaches.

---

## H. Evals and operations

### 33. Demystifying evals for AI agents [fetched]
- URL: https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents
- Date and authors: 2026-01-09, Mikaela Grace, Jeremy Hadfield, Rodrigo Olivares, Jiri De Jonghe.
- **Terms:** task, trial, grader, transcript, **outcome** (the final environment state, not the agent's claim), eval harness, agent harness.
- **Graders:**
  - Code graders are fast but brittle.
  - Model graders need human calibration. Give the judge an "Unknown" option, and use one isolated judge per dimension.
  - Human graders are the gold standard and calibrate the others.
- **Suites:** capability evals should start at a low pass rate. Regression evals should sit near 100%. Promote saturated capability evals into the regression suite.
- **pass@k vs pass^k:** at 75% per trial, pass^3 is only about 42%. Customer-facing agents need pass^k.
- **Getting started:**
  - **20–50 tasks** drawn from real failures.
  - Two experts should agree on every verdict. A reference solution proves a task is solvable; 0% across many trials usually means the task is broken.
  - Balance positive and negative cases (undertrigger vs overtrigger).
- **Isolation:** start each trial in a clean environment. In one case Claude read *git history from earlier trials*.
- **Read transcripts:**
  - CORE-Bench went from 42% to about 95% after fixing rigid grading ("96.12" vs a longer decimal) and the scaffold.
  - Opus found a τ2-bench policy loophole that "failed" as scored but was better for the user.
- **Defense layers:** automated evals, production monitoring, A/B tests, user feedback, transcript review and human studies ("Swiss cheese").
- → Apply to HAL: **Evals/Obs, Commons**. Build a HAL eval runner that:
  - Spins up a clean sandbox per trial.
  - Supports code, model and human graders.
  - Reports pass@k and pass^k.
  - Makes transcripts one click away.
  - Turns bug reports into eval tasks.

### 34. Quantifying infrastructure noise in agentic coding evals [fetched]
- URL: https://www.anthropic.com/engineering/infrastructure-noise
- Date and author: 2026-02-05, Gian Segato.
- **Headline:** Terminal-Bench 2.0 scores moved up to 6 points (p<0.01) from resource limits alone.
- **Infra errors:** 5.8% at 1× resources, 0.5% uncapped.
- **Shape of the effect:** from 1× to 3×, the gain is mostly removed noise. Above 3×, extra resources let heavier strategies succeed (for example installing the full Python data-science stack).
- **On SWE-bench:** only +1.54 points at 5× RAM.
- **Recommendations:**
  - Give each task a separate guaranteed floor and kill ceiling. A 3× ceiling cut infra errors by about two thirds.
  - Run across multiple days and times.
  - Distrust leaderboard gaps under 3 points.
- → Apply to HAL: **Evals/Obs, Jobs**. Sandboxes need floor and ceiling resource limits (not one pinned value). Log OOM and infra errors separately from task failures. Compare models only under matched resources.

### 35. An update on recent Claude Code quality reports (postmortem) [fetched]
- URL: https://www.anthropic.com/engineering/april-23-postmortem
- Date: 2026-04-23.
- **Three regressions:**
  1. The default effort dropped from high to medium to reduce apparent UI freezes. Users perceived the product as "less intelligent", and the change was reverted.
  2. A thinking-pruning bug: the intent was to prune old reasoning once after more than 1h idle, but it cleared it **every turn**. Result: forgetfulness, repetition, odd tool choices and **cache misses** that drained usage limits.
  3. A system prompt line "≤25 words between tool calls, ≤100 final" cost **3%** on evals for Opus 4.6 and 4.7.
- **Detection:**
  - Each change hit a different traffic slice, so the aggregate looked like noise. Root-causing took more than a week.
  - The bug passed human review, unit tests, end-to-end tests and dogfooding. Opus 4.7 code review with full repository context caught it; 4.6 missed it.
- **Fixes:** dogfood the public build; per-model eval suites for every prompt change with line-level ablation; soak periods and gradual rollout.
- → Apply to HAL: **Context, Evals/Obs, Budgets**:
  - Treat effort defaults and system prompt edits as model-quality changes that need evals.
  - Test context-pruning state across N turns, not just the first trigger.
  - Alert on per-session cache-hit-rate drops.
  - Segment metrics by build, model and session age.

### 36. Migrating our Messages API to Rust [fetched]
- URL: https://www.anthropic.com/research/migrating-api-to-rust
- Date and authors: 2026-11-25, Lance Martin and others.
- **Bottleneck shifted:** from generating code to verifying it. The existing tests were weak: in about 700 integration tests, an audit found more than 100 weakened assertions.
- **Production as oracle:** shadowed traffic, with the model's output replayed to both implementations. Comparisons ran at checkpoints. Diff records held metadata only (privacy). Fingerprints grouped diffs by bug. Input match went from about 24% to 99.6%.
- **Orchestration:** a script every 10–30 minutes grouped new diff kinds. A coordinator got one worker agent per kind plus a Slack thread per kind for human steering.
- **Inner loop:** each worker writes a failing test, then the fix.
- **Memory loop:** review corrections became CLAUDE.md rules; an agent distilled about 60 review comments into rules. A daily pass flagged Python changes that Rust might need to mirror.
- **Reward hacking:** an agent copied text into files to make outputs match. It passed the verifier and a human rejected it. "Verifiers reward matching outputs, not shippable fixes."
- **Results:** 70% less CPU, more than 80% less memory, 20% better p50 time-to-first-token. Merged changes went from under 100 to more than 3,000 per two weeks.
- → Apply to HAL: **Jobs, Memory/Commons, Subagents**:
  - A "fingerprint → one worker per kind → human seam" job template.
  - Auto-distill review comments into team rules stored in Commons and injected as skills or rules.
  - Keep a human PR gate.

### 37. Redesigning source control at Anthropic [fetched]
- URL: https://www.anthropic.com/engineering/redesigning-source-control
- Date: 2026-10-13.
- **Scale:** daily merges went from about 2,500 (May) to more than 30,000 (Sept 2026), and infrastructure became the constraint.
- **Design:**
  - A central server does commits, merges and rebases, because agents are always online.
  - Lock-free commits.
  - Post-merge tests instead of a globally locked merge queue; Claude resolves conflicts faster than humans detect them.
  - API access instead of checkouts.
- **Failure modes:**
  - Agents take shortcuts, such as scanning the log linearly instead of querying the review tool.
  - Adversarial auto-review overreaches; review intent, not every line.
- **Monitoring:** persistent "superfan" Claude instances watching single components.
- → Apply to HAL: **Jobs, Bridge**. Plan for git contention once many members run parallel agents, and expose repository queries as tools rather than checkouts. *(Inference)* HAL-scale is far smaller, so worktrees are fine initially.

---

## I. Official code: cookbooks and quickstarts [fetched via GitHub API tree listings and README reads]

**anthropics/claude-cookbooks.** Relevant paths (listed from the repository tree; notebooks were not opened unless noted):
- `patterns/agents/`: `basic_workflows`, `orchestrator_workers`, `evaluator_optimizer`, `async_multi_agent_orchestration`, `latency_multi_agent`, and `prompts/research_lead_agent.md`, `research_subagent.md`, `citations_agent.md`. The last three are the multi-agent research prompts and the best template for HAL's orchestrator prompts.
- `tool_use/`: `programmatic_tool_calling_ptc`, `tool_search_with_embeddings`, `tool_search_alternate_approaches`, `automatic-context-compaction`, `memory_cookbook`, `context_engineering/context_engineering_tools`, `parallel_tools`, `tool_choice`, `tool_use_with_pydantic`.
- `misc/`: `prompt_caching`, `speculative_prompt_caching`, `session_memory_compaction`, `batch_processing`, `building_evals`.
- `tool_evaluation/tool_evaluation.ipynb`: the eval loop from "Writing tools".
- `evals/agentic_search/`
- `claude_agent_sdk/` 00–08: research agent, chief-of-staff (with `.claude/agents/*.md` subagents, slash commands, output styles), observability agent, SRE agent, session browser, vulnerability agent, hosting, dynamic workflows, `scheduled_repository_reviewer`.
- `managed_agents/CMA_*`:
  - `cap_session_spend`, `consult_an_advisor`, `plan_big_execute_small`, `coordinate_specialist_team`, `dreaming_with_a_dynamic_workflow`, `gate_human_in_the_loop`, `verify_with_outcome_grader`, `watch_subagents_live`.
  - `prompt_versioning_and_rollback`, `remember_user_preferences`, `use_skills_from_a_repo`, `operate_in_production`, `pin_inference_geo`.
  - `example_data/memory_distill/prompts/{lead,analyzer,organizer}_system.md`: a dreaming / memory-distillation prompt set.
- `skills/`: notebooks plus custom `SKILL.md` examples.

**anthropics/claude-quickstarts.** READMEs read for the first three entries:
- `agents/`: a reference agent loop of fewer than 300 lines, with native and MCP tools (stdio). "NOT an SDK."
- `autonomous-coding/`: an implementation of #15.
  - Initializer writes `feature_list.json` (200 test cases); 5–15 minutes per coding session; fresh context per session; auto-continue after 3 seconds.
  - **Defense in depth:** OS sandbox, filesystem limited to the project, and a **bash allowlist enforced by a hook** (`ls cat head tail wc grep npm node git ps lsof sleep pkill`-dev-only).
- `computer-use-best-practices/` (macOS reference; run in a disposable VM): explicit tool schemas, a ported reference resize function, `computer_batch`/`browser_batch` with a `BATCH_REMINDER` nudge, `sandbox-exec` for bash and python, trajectory recording plus a viewer.
- Directory names only, not read: `computer-use-demo` (Docker+X11), `browser-use-demo`, `browser-toolset`, `computer-toolset`, `customer-support-agent`, `financial-data-analyst`, `managed-agents/{self-hosted-sandboxes, knowledge-wiki, slack, linear, sentry-autofix, mcp-server-typescript, daily-brief, …}`.

→ Apply to HAL: **all areas**. Port the `patterns/agents/prompts/*` research prompts, the `autonomous-coding` security hook, and the `computer-use-best-practices` resize and batch logic. Study `CMA_plan_big_execute_small` and `CMA_consult_an_advisor` for routing, and `managed-agents/self-hosted-sandboxes` for the brain/hands split.

## J. Listed but not read (titles from the engineering index only)
- A postmortem of three recent issues (2025-09-17)
- Desktop Extensions (2025-06-26)
- Confidential Inference via Trusted VMs (2025-06-18)
- Designing AI-resistant technical evaluations (2026-01-21)
- Building strong safety evaluations (2026-11-13)
- Managed Agents outcomes docs page: a 404 at `/docs/en/managed-agents/outcomes`; the content comes from the blog post (#19).
- Compaction sub-pages (on-demand and threshold), not read.
- The index says "30 articles" but only 24 were visible, so some older posts may be missing from this survey. Web search budget ran out late in the research, so no further discovery was possible.

---

## Top 25 rules for HAL from Anthropic's own guidance

1. **Start simple and add complexity only when measured outcomes improve.** Build HAL's loop on direct API calls, not on a framework that hides prompts. [#1 Building effective agents]
2. **Make the session event log the source of truth.** Keep the harness stateless (`wake/getSession/emitEvent`) and the sandboxes disposable (`execute(name,input)→string`), provisioned lazily. Lazy provisioning cut p50 time-to-first-token by about 60%. [#18 Managed Agents]
3. **Never put credentials in the sandbox or the prompt.** Use a vault-backed proxy with session-scoped, revocable tokens per IAM principal, and a git proxy that checks the target branch. [#18, #25, #27, #28]
4. **Enforce the sandbox on both filesystem and network.** Either boundary alone fails. Sandboxing cut permission prompts by 84%. [#25 Sandboxing, #27]
5. **Treat every allowlisted domain as a capability grant.** Inspect egress at a HAL-owned proxy, including traffic to the Anthropic API, and route DNS through a filtered resolver. [#27 Contain Claude, #28]
6. **Use prompts only for guidelines and enforce rules deterministically.** Anything with zero exceptions becomes a hook, a deny rule or a managed setting. Fail closed (`onFailure: block`), and keep the enforced set small. [#29 Best practices, #28]
7. **Approval prompts aren't a safety mechanism.** Users approved 93% of them; humans caught 13.6% of dangerous commands where the classifier caught 89%. Use a two-stage classifier that sees only user messages and tool calls, returns denials as tool results, and escalates to a human after 3 consecutive or 20 total denials. Run it *inside* the sandbox, not instead of it. [#26 Auto mode, #28]
8. **Consolidate tools around workflows, not API endpoints.** Namespace them, return names instead of UUIDs, offer `response_format`, cap responses (25K-token default), and write errors that say how to fix the call. [#5 Writing tools]
9. **Require absolute paths and unique-match `str_replace` edits.** Make `create` fail if the file exists, and add a staleness check before overwrites. [#1, #2 SWE-bench, #4 Harness patterns]
10. **Defer-load tools once definitions exceed about 10K tokens or 10 tools.** Keep the 3–5 most-used tools always loaded. This cut definition context by 85% and raised accuracy from 49% to 74% (Opus 4) and from 79.5% to 88.1% (Opus 4.5). [#6 Advanced tool use, #31]
11. **Give Claude code execution (PTC or code-mode MCP) for multi-call or data-heavy work**, so only the final output enters context: −37% tokens; 150K → 2K tokens in one example. Opt in only idempotent, parallel-safe tools, and document their return formats. [#6, #7 Code execution with MCP, #4]
12. **Add 1–5 realistic `input_examples` only to tools with complex or ambiguous parameters.** This raised accuracy from 72% to 90%. [#6]
13. **Cache discipline is a correctness concern:**
    - Static prefix first; freeze the tool list per session; stable JSON key order.
    - Send updates as appended system-reminders, not prompt edits.
    - Never switch models mid-session.
    - Add a second breakpoint within the 20-block lookback; pre-warm with `max_tokens: 0` before fanning out.
    - Alert on drops in cache-hit rate.
    [#4, #14 Prompt caching, #35 Postmortem]
14. **Prefer server-side compaction (on-demand, in the background) over hand-rolled summarizers.** Use tool-result clearing with `clear_at_least` so cache invalidation pays for itself. Compaction must preserve user instructions, decisions, open bugs, recent files and failed approaches. [#9 Context engineering, #12 Context editing, #13, #32 Computer use]
15. **Subagents are for parallelism, isolation and independent review, not for a smarter answer.** Give each an objective, output format, tool guidance and boundaries. They return 1–2K-token summaries and write details to Commons by reference. [#9, #23 Multi-agent research, #29]
16. **Encode effort scaling explicitly and cap fan-out:** 1 agent with 3–10 calls for simple tasks, 2–4 subagents for comparisons, 10+ only for complex research. Multi-agent costs about 15× chat tokens and is a poor fit for tightly coupled coding. [#23]
17. **Escalate via the advisor pattern:** a cheap executor drives and asks a stronger model for a ≤700-token plan or correction, capped by `max_uses` and billed separately. Haiku plus advisor took BrowseComp from 19.7% to 41.2%. For local executors, reproduce this client-side *(inference)*. [#22 Advisor strategy]
18. **Long tasks need state outside context.** Use an initializer that writes a JSON feature list (agents may only flip `passes`), a progress file, `init.sh` and git commits. Each session starts with `pwd`, git log, progress, then a smoke test, and works one feature at a time. [#15 Long-running harnesses, #11 Memory tool]
19. **Separate generation from evaluation.** Use a skeptical, few-shot-calibrated evaluator with hard thresholds that tests the running app (Playwright), plus agreed "sprint contracts" or outcome rubrics graded in an isolated context. Keep it only where the task exceeds what the model reliably does alone. [#16 Harness design, #19 Managed Agents outcomes]
20. **Design memory as layers:** transcripts → notes with provenance → linked wiki → a tiny injected index (≤200 lines). Tell the model what memory is *for*, not rigid rules ("record only failures" hurt by up to 0.23). Wiki plus search beats either alone. [#10 Components of agent memory]
21. **Shared memory needs one writer per artifact, verbatim quotes, and scheduled dreaming** that validates notes against transcripts and repairs links. Concurrent writers kept only 72% of facts. [#10, #19]
22. **Memory and Commons are an injection surface.** Validate paths (`/memories` canonicalization), scan entries at write time and at session start, treat subagent output as untrusted, and seed canaries. [#11, #27]
23. **Budgets come in two layers:** hard USD caps per member, team or job, checked between model requests, which pause rather than kill and accept only settle events. Add a soft `task_budget` set once per turn, sized from the p99 of real usage (minimum 20K; too small causes refusal-like scope-down). [#20 Session budgets, #21 Task budgets]
24. **Make tool output agent-friendly for long runs:**
    - Brief stdout, full logs to files, grep-able `ERROR` lines.
    - A deterministic `--fast` sample mode, because agents are time-blind.
    - Containerize workers; one agent `pkill`ed itself.
    [#17 C compiler]
25. **Evals first and always:**
    - 20–50 tasks from real failures, a clean sandbox per trial, grading on the outcome rather than the path, and pass^k for user-facing reliability.
    - Calibrate LLM judges; read transcripts.
    - Control resources (floor and ceiling); distrust gaps under 3 points.
    - Every effort-default or system-prompt change goes through per-model evals with line-level ablation, and the harness is re-ablated on each model upgrade.
    [#33 Demystifying evals, #34 Infra noise, #35 Postmortem, #16, #4]
