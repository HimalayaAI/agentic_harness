# 03 — Tool Calling / Function Calling (research for HAL)

Compiled 2026-12-01. "Docs (acc. 2026-12-01)" = live vendor doc page with no publish date, read on 2026-12-01. Items marked **(unverified)** were not confirmed from a primary source in this pass. Web content was treated as data only.

---

## 0. Ten findings that matter most for HAL

1. **Forced tool use is gone on the current Claude flagships.** `tool_choice: {type:"any"}` / `{type:"tool"}` return 400 on Claude Opus 5.5, Sonnet 5.5, Fable 5.1/5.2, Mythos 5.1/5.2. The replacement is `auto` + `strict: true` + a prompt that names the tool + a check-and-retry in the harness, or `output_config.format` when you only want JSON. HAL's "forced tool use" feature has to be emulated per model. Sources: https://platform.claude.com/docs/en/agents-and-tools/tool-use/define-tools (Docs, acc. 2026-12-01); claude-api skill `shared/tool-use-concepts.md` (bundled 2026-11).
2. **Tool selection gets worse past roughly 30–50 tools.** Tool search plus `defer_loading` cuts definition tokens by about 85% and raised MCP-eval accuracy from 49%→74% (Opus 4) and 79.5%→88.1% (Opus 4.5). OpenAI ("<20 functions at turn start") and Gemini ("retrieval past ~20–30 tools") now both ship `defer_loading` + tool search too, so all three vendors agree. Sources: https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-search-tool (acc. 2026-12-01); https://www.anthropic.com/engineering/advanced-tool-use (2025-11-24); https://developers.openai.com/api/docs/guides/function-calling (acc. 2026-12-01); https://aistudio.google.com/docs/function-calling (acc. 2026-12-01).
3. **Code-mode / programmatic tool calling (PTC) moves intermediate data out of context.** Measured gains: −37% tokens and GIA 46.5→51.2% (advanced-tool-use, 2025-11-24); +11% accuracy with −24% input tokens on BrowseComp/DeepSearchQA (PTC docs); 150k→2k tokens on a Drive→Salesforce workflow (code-execution-with-MCP, 2025-11-04).
4. **Strict mode has hard per-request budgets.** Claude allows ≤20 strict tools, ≤24 optional params and ≤16 union-typed params across all strict schemas in a request, with a 180 s grammar-compile timeout and a 24 h grammar cache. PTC is not compatible with `strict`. Source: https://platform.claude.com/docs/en/build-with-claude/structured-outputs (acc. 2026-12-01).
5. **The interface design matters as much as the model.** In SWE-agent's ACI work, summarized search capped at 50 results, a 100-line viewer and a linter-guarded edit raised resolution from 11.0%→18.0%. Iterative search (12.0%) did worse than having no search tool (15.7%). Source: https://arxiv.org/html/2405.15793v3 (v3 2024-11-11).
6. **The tool cache prefix is fragile.** Editing a tool definition invalidates the whole cache. Changing `tool_choice` or `disable_parallel_tool_use` invalidates the messages cache. Deferred tools discovered by search are appended as `tool_reference` blocks, so the prefix survives. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-use-with-prompt-caching (acc. 2026-12-01).
7. **MCP 2026-07-28 is stateless.** There is no `initialize` and no `Mcp-Session-Id`. Version and capabilities travel in `_meta`. `server/discover` is new, MRTR replaces server-initiated elicitation and sampling, and Roots/Sampling/Logging are deprecated, as are HTTP+SSE and Dynamic Client Registration (DCR, replaced by CIMD). Source: https://modelcontextprotocol.io/specification/2026-07-28/changelog (2026-07-28).
8. **Parallel calls depend on history format.** All `tool_result`s must go in one user message, placed before any text. Splitting them "teaches" Claude to stop calling in parallel. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/parallel-tool-use (acc. 2026-12-01).
9. **Error results must be actionable.** Use `is_error: true` with what went wrong and what to try next. Don't send stack traces. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/handle-tool-calls (acc. 2026-12-01); https://www.anthropic.com/engineering/writing-tools-for-agents (2025-09-11).
10. **For local models, reliability comes from constrained decoding plus native chat-template parsers.** That means XGrammar/guidance in vLLM and `--jinja` native handlers in llama.cpp. Don't quantize the KV cache aggressively. Sources: https://blog.mlc.ai/2026/05/04/xgrammar-2-fast-customizable-structured-generation (2026-05-04); https://docs.vllm.ai/en/latest/features/structured_outputs.html (acc. 2026-12-01); https://github.com/ggml-org/llama.cpp/blob/master/docs/function-calling.md (acc. 2026-12-01).

---

## 1. Claude API: current tool-use specifics (as of 2026-12-01)

### 1.1 Tool definition
- **Fields:** `name` must match `^[a-zA-Z0-9_-]{1,128}$` (**dots are not allowed**, but MCP permits them, so HAL must remap). Other fields: `description`, `input_schema` (JSON Schema), and optional `input_examples`, `cache_control`, `strict`, `defer_loading`, `allowed_callers` and `eager_input_streaming`. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/define-tools; https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference (acc. 2026-12-01).
- **Description guidance:** "By far the most important factor in tool performance". Aim for at least 3–4 sentences covering what the tool does, when to use it and when not to, parameter semantics, and caveats. Other guidance on the same page:
  - Consolidate related ops into one tool with an `action` param.
  - Namespace names (`github_list_prs`).
  - Return high-signal fields and stable semantic IDs.
  - Ask for an "explanation", never for "reasoning". A param that requests step-by-step reasoning can trigger a `reasoning_extraction` refusal.

  Source: define-tools (acc. 2026-12-01).
- **Recent Opus models are conservative about calling tools.** Trigger conditions in the description ("Call this when…") measurably raise the should-call rate. A system-prompt line can also steer this: "Use the tools to investigate before responding." increases tool use, and "Always call a tool first" pushes harder. Sources: claude-api skill `tool-use-concepts.md`; https://platform.claude.com/docs/en/agents-and-tools/tool-use/overview (acc. 2026-12-01).
- **`input_examples`:** an array of schema-valid example inputs. The API usually returns 400 on an invalid example, except for schemas that use `pattern`, which may skip the check. Cost is about 100 tokens per flat example and about 200 per nested one. Examples are expanded along with deferred tools when search discovers them. Anthropic measured 72%→90% accuracy on complex params and recommends 1–5 realistic examples showing minimal, partial and full input. Sources: define-tools (acc. 2026-12-01); https://www.anthropic.com/engineering/advanced-tool-use (2025-11-24).
- **Tool-use system-prompt overhead** with `auto`/`none`:
  - Opus 5.5, Sonnet 5.5 and Haiku 5.5: 286 tokens.
  - Opus 4.7: 675 tokens.
  - Forced modes cost 406 tokens on models that still support them.

  Source: tool-use overview (acc. 2026-12-01).

### 1.2 tool_choice / forced use
- **Options:** `auto` (default when tools are present), `any`, `tool`, and `none`. `disable_parallel_tool_use: true` goes inside `tool_choice`. With `auto` it means at most one call; with `any`/`tool` it means exactly one. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/parallel-tool-use (acc. 2026-12-01).
- **Forced modes fail on Opus 5.5, Sonnet 5.5, Fable 5.1/5.2 and Mythos 5.1/5.2** with a 400, including on `count_tokens` and Batches. Forcing also fails with manual `thinking: {type:"enabled"}`. On models that still accept forcing, the forced call **skips thinking** and there is no thinking block. The recommended path is `auto` + instruction + `strict`. Source: define-tools (acc. 2026-12-01).

### 1.3 Strict tool use / structured outputs
- **How it works:** `strict: true` is a top-level field on the tool. It uses grammar-constrained sampling and guarantees both a valid `input` and a valid tool `name`. Schemas need `additionalProperties: false` and `required`. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/strict-tool-use (acc. 2026-12-01).
- **Schema subset:** no recursive schemas. No `minimum`/`maximum`/`multipleOf`/`minLength`/`maxLength`; the SDKs strip these and validate client-side. `enum`, `const`, `anyOf`, `allOf`, `$ref`/`$defs` and the common string `format`s are supported.
- **Limits** (combined across all strict schemas in the request):
  - 20 strict tools.
  - 24 optional params.
  - 16 union params.
  - Beyond those, "Schema is too complex for compilation" 400s and the 180 s compile timeout.
  - The first use of a schema pays a compile cost; compiled grammars are cached for 24 h.
  - "Each optional parameter roughly doubles a portion of the grammar's state space."

  Source: https://platform.claude.com/docs/en/build-with-claude/structured-outputs (acc. 2026-12-01).
- **Not available everywhere:** strict and JSON outputs are unavailable for Fable/Mythos in CMEK orgs. Toolset entries (`computer_toolset_20260801`, `browser_toolset_20260801`) and `mcp_toolset` reject `strict`. Sources: claude-api skill; tool-reference (acc. 2026-12-01).
- **Response format** is set with `output_config: {format: {...}}`. `output_format` is deprecated. Structured outputs are incompatible with citations and prefill. Source: claude-api skill (2026-11).
- **Deferred tools and strict:** the grammar is built from the full tool list, so `defer_loading` doesn't force a recompile. Source: tool-search-tool (acc. 2026-12-01).

### 1.4 Parallel tool use
- **On by default.** The API doesn't prescribe an order: run calls concurrently or sequentially as your tools require. Return **one `tool_result` per `tool_use`, all in one user message, results first**, with `is_error: true` for any call you chose not to run. Source: parallel-tool-use (acc. 2026-12-01).
- **Computer and browser toolset batches are stricter:** run them sequentially in order and stop at the first failure. Source: same.
- **Prompt to maximize parallel calls:** the `<use_parallel_tool_calls>` block ("…when reading 3 files, run 3 tool calls in parallel…"). Fable 5.1 may parallelize less in long loops, so the batching instruction is needed there. To avoid dependent calls landing in the same batch, add "Only batch tool calls that are independent of each other." Source: same.

### 1.5 Tool results & errors
- **`tool_result.content`** is a string or a list of `text` / `image` / `document` / `search_result` blocks. For custom tool search it can also hold `tool_reference` blocks. `is_error` is optional. Results must **immediately follow** the assistant turn, and `tool_result` blocks must come **first** in the user content. If the assistant turn also has an unresolved `server_tool_use`, the user message must contain *only* `tool_result`s. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/handle-tool-calls (acc. 2026-12-01).
- **Errors:** write instructive messages, e.g. "Rate limit exceeded. Retry after 60 seconds." rather than "failed". Cap retries, because Claude may re-call the tool. Source: same.
- **Untrusted content** (web, email, uploads, third-party APIs) belongs **inside `tool_result`**, never in `system` or a plain user text block. That is the documented defence against indirect prompt injection. Source: same.
- **The SDK tool runner** catches tool exceptions and returns `is_error: true` with the exception message (Python includes the type), not the stack trace. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-runner (acc. 2026-12-01).
- **Parse tool `input` with a JSON parser, not string matching.** Newer models vary unicode and slash escaping. Source: claude-api skill (2026-11).

### 1.6 Fine-grained (eager) tool streaming
- **Enable it per tool** with `eager_input_streaming: true` on user-defined tools in streaming requests. It is not beta. The legacy `fine-grained-tool-streaming-2025-05-14` header still turns it on for tools that leave the field unset, and an explicit `false` overrides that. The header can't be combined with a computer or browser toolset. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/fine-grained-tool-streaming (acc. 2026-12-01).
- **What changes:** the server no longer buffers or validates. The accumulated `partial_json` can be invalid or truncated at `max_tokens`. SDK tolerant parsers can **silently truncate** instead of raising. So validate against the schema before executing, check `stop_reason` for `max_tokens` or `refusal` before running any tool, and on failure return `{"INVALID_JSON": "<raw>"}` as an `is_error` result. Sources: same; claude-api skill `tool-use-concepts.md`.
- **Accumulation contract:**
  1. `content_block_start` arrives with an `input: {}` placeholder.
  2. Concatenate each `input_json_delta.partial_json`.
  3. Parse at `content_block_stop`.

  Source: fine-grained page.

### 1.7 Tool search, deferred loading, mid-conversation tool changes
- **Variants:** `tool_search_tool_regex_20251119` (Python `re.search`, ≤200 chars, case-insensitive) and `tool_search_tool_bm25_20251119` (natural language, ≤500 chars). Both search names, descriptions, argument names and argument descriptions.
- **Limits and results:** up to 10,000 deferred tools. Each search returns 5 results by default (`limit` 1–10,000). Results arrive as `tool_reference` blocks that the API auto-expands.
- **Rules:**
  - The search tool must be non-deferred, and at least one tool must stay loaded.
  - Keep the 3–5 most-used tools non-deferred.
  - `defer_loading` + `cache_control` on the same tool is a 400.
  - Never return a `tool_result` for a `srvtoolu_` ID.
  - Search isn't billed separately.
  - Custom search (e.g. embeddings) is allowed: return `tool_reference` blocks from your own tool.

  Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-search-tool (acc. 2026-12-01).
- **When to use it:** at least 10 tools, more than 10k tokens of definitions, multiple MCP servers (200+ tools), or a growing library. Skip it for fewer than 10 tools that are all used every turn. Source: same.
- **Mid-conversation changes:** `tool_addition` / `tool_removal` blocks in a `role:"system"` message, with beta `inline-tools-2026-09-15` (by value or reference) or `mid-conversation-tool-changes-2026-07-01` (by reference). Tools can be added or removed without losing the cache. Editing `tools[]` instead restarts the cache **and invalidates earlier thinking blocks**, which is a 400 on Fable/Mythos 5.2. Source: claude-api skill `tool-use-concepts.md` (2026-11).

### 1.8 Programmatic tool calling (PTC)
- **Setup:** add `code_execution_20260120` (or `_20260521`) and set `allowed_callers: ["code_execution_20260120"]` on the tool. Tools become async Python functions: one dict in, a string out. The model runs them in parallel with `asyncio.gather`. Each `tool_use` block carries a `caller` field. Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling (acc. 2026-12-01).
- **Constraints:**
  - Not compatible with `strict`, forced `tool_choice` or `disable_parallel_tool_use`.
  - MCP-connector tools and the computer/browser toolsets can't be called from code.
  - Recursive `$ref` fails with `Circular $ref detected`.
  - The reply to a pending call must contain **only** `tool_result`s.
  - A pending call times out after about **4 min** and raises `TimeoutError` in the code.
  - Containers live 30 days and are checkpointed after about 5 min idle.
  - `allowed_callers` is **not a security boundary**.

  Source: same.
- **Guidance:** document the output format precisely, preferably as JSON, and prefer idempotent, parallel-safe tools. Sources: same; advanced-tool-use (2025-11-24).

### 1.9 Server tools, Anthropic-schema client tools, MCP connector
- **Server tools** need no beta header. Versions:
  - `web_search_20260318` / `_20260209` / `_20250305`.
  - `web_fetch_20260318` / `_20260309` / `_20260209` / `_20250910`.
  - `code_execution_20260521` / `_20260120` / `_20250825`.

  Errors come back as HTTP 200 with an error object inside the result block. `pause_turn` appears after 10 server iterations: re-send the turn to resume. Don't declare `code_execution` alongside the `_20260209` web tools, because dynamic filtering already runs code. Sources: tool-reference (acc. 2026-12-01); claude-api skill.
- **Client tools with Anthropic schemas:** `bash_20250124` (`{command}` or `{restart:true}`), `text_editor_20250728` (`view` / `create` / `str_replace` / `insert`, optional `max_characters`), `memory_20250818` (`/memories`; `view` / `create` / `str_replace` / `insert` / `delete` / `rename`). Declare these without `input_schema`. A custom tool named "bash" is a different tool. Source: claude-api skill.
- **MCP connector:** beta `mcp-client-2025-11-20`. Pass `mcp_servers: [{type:"url", url: "https://…", name, authorization_token}]` plus `tools: [{type:"mcp_toolset", mcp_server_name, default_config, configs}]`.
  - Per-tool `enabled` and `defer_loading`.
  - **Tools only** (no resources or prompts). Public HTTPS only (Streamable HTTP or SSE), **no stdio**.
  - The caller handles OAuth and token refresh.
  - Beta `mcp-client-2026-09-15` adds **tool-list pinning**, so server-side changes don't alter what Claude sees mid-conversation.

  Source: https://platform.claude.com/docs/en/agents-and-tools/mcp-connector (acc. 2026-12-01).
- **Context editing:** `clear_tool_uses_20250919` (optionally `clear_tool_inputs`) under beta `context-management-2025-06-27`. Compaction is a separate feature: `compact-2026-01-12`. Source: claude-api skill.
- **Token-efficient tool use:** the old doc URL now redirects to the migration-guide index, which suggests the feature is retired or built in on current models. **(unverified)** Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/token-efficient-tool-use (redirect observed 2026-12-01).

### 1.10 Prompt caching with tools
- **Breakpoint placement:** put `cache_control` on the **last** tool. For `mcp_toolset`, put it on the toolset entry. The limit is 4 breakpoints per request. Source: tool-use-with-prompt-caching (acc. 2026-12-01).
- **Server tool results:** when the request has at least one `cache_control`, the API automatically caches each server-tool result (5 min TTL). Source: same.
- **What invalidates which cache:**

  | Change | Invalidates |
  |---|---|
  | Tool definitions | Everything |
  | Toggling web search or citations | System + messages |
  | `tool_choice` or `disable_parallel_tool_use` | Messages |
  | Thinking params / effort | Messages, and on some models more |

  Source: same.

---

## 2. Tool design guidance and cross-vendor consensus

### 2.1 Anthropic, "Writing effective tools for agents" (2025-09-11)
https://www.anthropic.com/engineering/writing-tools-for-agents
- **Don't wrap API endpoints one-to-one.** Build a few high-impact, workflow-shaped tools: `schedule_event` instead of list_users + list_events + create_event; `search_logs` instead of `read_logs`; `get_customer_context` instead of three getters.
- **Namespace by service and resource** (`asana_projects_search`). Prefix versus suffix measurably changes results, so pick by eval.
- **Return meaningful context:** names instead of UUIDs (resolving IDs to names or 0-indexed IDs reduced hallucination). Add a `response_format` enum (`concise` / `detailed`): in their Slack example, detailed was 206 tokens and concise was 72.
- **Paginate, filter and truncate with sensible defaults.** Claude Code caps tool responses at **25,000 tokens**. When you truncate, tell the agent to use narrower queries.
- **Make errors actionable** with specific fixes and correctly formatted examples, not codes or tracebacks.
- **Use unambiguous parameter names** (`user_id`, not `user`). Small description changes have produced large gains, including SOTA on SWE-bench Verified with Sonnet 3.5.
- **Eval-driven loop:**
  - Write realistic multi-call tasks with verifiable outcomes.
  - Track accuracy, runtime, number of calls, tokens and errors.
  - Read the transcripts.
  - Use a held-out test set.
  - Let Claude refactor the tools.
- **Use MCP annotations** to flag destructive or open-world tools.

### 2.2 Anthropic, "Advanced tool use" (2025-11-24) and "Code execution with MCP" (2025-11-04)
https://www.anthropic.com/engineering/advanced-tool-use · https://www.anthropic.com/engineering/code-execution-with-mcp
- **Scale of the problem:** 58 tools across 5 MCP servers is about 55k tokens (Jira alone about 17k). Anthropic has seen up to 134k tokens of definitions. Tool search brought about 77k down to about 8.7k (−85%).
- **PTC:** average tokens fell from 43,588 to 27,297 (−37%). Knowledge retrieval went 25.6→28.5% and GIA 46.5→51.2%. A 20-call workflow removes 19+ inference passes.
- **Layering:** tool search for context bloat, PTC for large intermediate results, `input_examples` for parameter errors.
- **Code-execution-with-MCP pattern:**
  - Present MCP servers as a file tree of typed wrappers (`servers/<server>/<tool>.ts`).
  - Add `search_tools(detail_level ∈ {name, name+desc, full schema})`.
  - Filter and aggregate in code: the model sees 5 rows, not 10k.
  - Tokenize PII so it never enters context.
  - Persist state and reusable functions as skills.
  - Costs: sandboxing, resource limits, monitoring.

### 2.3 Cloudflare "Code Mode" (2025-09-26)
https://blog.cloudflare.com/code-mode/
- **Core claim:** "LLMs are better at writing code to call MCP, than at calling MCP directly", because training data has far more code than tool-call transcripts.
- **Design:**
  - MCP schemas are converted into TypeScript interfaces with doc comments.
  - The model gets a single "run code" tool.
  - Code runs in V8 isolates (milliseconds to start, a few MB each) with no network: `fetch` throws.
  - MCP is reached only through **bindings**, and the supervisor holds and attaches credentials, so generated code never sees keys.
- **Caveat:** no benchmark numbers in the post.

### 2.4 SWE-agent ACI (arXiv 2405.15793 v3, 2024-11-11)
https://arxiv.org/html/2405.15793v3
- **Principles:** simple actions, compact actions, concise informative feedback, guardrails.
- **Ablations** (SWE-bench Lite, GPT-4 Turbo):

  | Setup | Resolved |
  |---|---|
  | Full ACI | 18.0% |
  | Shell-only | 11.0% |
  | No edit command | 10.3% |
  | Iterative search | 12.0% |
  | Full-file viewer | 12.7% |
  | 30-line viewer | 14.3% |
  | No linting | 15.0% |
  | Full history (no collapsing) | 15.0% |

- **Interface specifics:** search capped at 50 results (more results ask for a narrower query); a 100-line window with line numbers; edits blocked by the linter on syntax errors; observations older than the last 5 collapsed to one line each.

### 2.5 OpenAI function calling (Docs, acc. 2026-12-01)
https://developers.openai.com/api/docs/guides/function-calling
- **Keep it small:** fewer than 20 functions at turn start (soft). For more, use tool search with `defer_loading: true` and **namespaces** (gpt-5.4+).
- **"Intern test":** could someone use the tool from its schema and description alone?
- **Schema design:**
  - Use enums and objects so invalid states can't be expressed.
  - Don't ask the model for values the code already knows.
  - Merge functions that are always called in sequence.
- **Strict:** always on. All fields `required`; optional fields use a `["T","null"]` union; `additionalProperties: false`.
- **Parallel and choice:** `parallel_tool_calls: false` means 0 or 1 calls. `tool_choice: allowed_tools` restricts callable tools **without changing the tools list**, which keeps the prompt cache.
- **Examples may hurt reasoning models.** This is the one point that diverges from Anthropic's `input_examples` advice.
- **Custom tools:** free-text input constrained by a Lark or regex CFG. Keep grammars simple and bounded.

### 2.6 Google Gemini function calling (Docs, acc. 2026-12-01)
https://aistudio.google.com/docs/function-calling
- **Modes:** `auto`, `any`, `none`, `validated` (schema adherence), plus `allowed_tools` for subsets. Supports parallel and compositional (multi-turn chained) calls.
- **Scale:** consider tool retrieval beyond about 20–30 tools, using `defer_loading: true` + `tool_search`.
- **State:** resend the same `tools` on every request. Return thought signatures and tool-retrieval steps **unchanged**, or the request 400s.
- **Results:** function results can be multimodal on Gemini 3+.

### 2.7 Cross-vendor consensus

| Principle | Anthropic | OpenAI | Google |
|---|---|---|---|
| Few tools loaded up front; defer the rest behind search | 30–50 degrade; search at ≥10 tools / >10k tokens | <20 at start; `defer_loading` + namespaces | retrieval past ~20–30; `defer_loading` |
| Rich descriptions: when and when not to use | 3–4+ sentences | intern test | clear purpose + param descriptions |
| Namespacing | `service_` prefix | namespaces | — |
| Enums and typed structure; invalid states unrepresentable | yes | yes | yes |
| Constrained or strict args | `strict` | `strict` (recommended always) | `validated` mode |
| Consolidate chained ops; don't ask for known values | yes | yes | — |
| Concise, high-signal results; paginate/truncate | 25k cap, `response_format` | — | — |
| Actionable errors returned to the model | `is_error` | error string | `function_result` |
| Keep the tool list stable for caching; restrict via config, not edits | `tool_addition` beta, `defer_loading` | `allowed_tools` | resend same `tools` |
| Examples | `input_examples` +18 pts | may hurt reasoning models | — |

---

## 3. MCP (Model Context Protocol)

### 3.1 Versions and transports
- **Current spec: 2026-07-28**, the fifth release. The previous one was 2025-11-25. Major changes:
  - **No sessions:** the `initialize` handshake and `Mcp-Session-Id` are gone. Every request carries `_meta` with `io.modelcontextprotocol/protocolVersion` and `clientCapabilities` (and SHOULD carry `clientInfo`).
  - **`server/discover`** is a MUST for servers.
  - **`subscriptions/listen`** is a single long-lived POST stream for `toolsListChanged` and similar notifications, replacing GET and `resources/subscribe`.
  - **No SSE resumability:** if the stream breaks, re-issue the request with a new ID.
  - **Tasks** moved to the extension `io.modelcontextprotocol/tasks`, which uses `tasks/get` polling.
  - **MRTR:** `InputRequiredResult`, `resultType: "input_required"` and `inputRequests`. The client retries with `inputResponses` + `requestState`.
  - **Caching hints:** `ttlMs` + `cacheScope` on list results. Servers SHOULD return `tools/list` in **deterministic order** so prompt-cache hits work.
  - **Schemas:** `inputSchema` and `outputSchema` accept any JSON Schema 2020-12, and `structuredContent` can be any JSON value.
  - **Headers:** `Mcp-Method` and `Mcp-Name` on HTTP POSTs; `x-mcp-header` mirrors chosen params into `Mcp-Param-*` headers.
  - **Tracing:** OpenTelemetry `traceparent` in `_meta`.
  - **Deprecated:** Roots, Sampling, Logging, HTTP+SSE, `includeContext` `thisServer`/`allServers`, and **DCR**, in favour of Client ID Metadata Documents (CIMD).

  Source: https://modelcontextprotocol.io/specification/2026-07-28/changelog (2026-07-28).
- **Transports:** stdio, and Streamable HTTP, which is stateless as of 2026-07-28. HTTP+SSE is deprecated. Source: same.
- **Claude support:** "rolling out across Claude products soon". The same post lists MCP Apps, enterprise IdP auth, connector observability and **MCP tunnels (research preview)** for private-network servers. Source: https://claude.com/blog/bringing-mcp-2026-07-28-to-claude (~2026-07-28, exact date **unverified**).

### 3.2 Tools in MCP (2026-07-28)
https://modelcontextprotocol.io/specification/2026-07-28/server/tools
- **Tool fields:** `name` (SHOULD be 1–128 chars from `[A-Za-z0-9_.-]`, case-sensitive, unique **per server**), `title`, `description`, `icons`, `inputSchema` (for no params, use `{"type":"object","additionalProperties":false}`), `outputSchema` and `annotations`.
- **Name collisions across servers:** clients SHOULD disambiguate, e.g. with a server prefix. Don't rely on `serverInfo.name`, because it isn't unique.
- **Results:** `content[]` can hold text, image, audio, `resource_link` and embedded `resource` items. `structuredContent` must conform to `outputSchema`; clients SHOULD validate it. A tool returning structured content SHOULD also return serialized text.
- **Two error channels:** protocol errors (JSON-RPC; clients MAY show them to the model) and tool execution errors (`isError: true`; clients **SHOULD** show them to the model so it can self-correct).
- **Stateful tools:** use explicit server-minted handles. A handle is a name, not a capability. State its lifetime in the tool description, and return an expiry error the model can act on.
- **Security:**
  - Servers MUST validate inputs, enforce access control, rate-limit and sanitize outputs.
  - Clients SHOULD confirm sensitive operations, **show tool inputs before calling**, validate results before they reach the LLM, apply timeouts and keep an audit log.
  - Annotations are **untrusted unless the server is trusted**.
- **Annotation hints** (defined since 2025-03-26):

  | Hint | Default |
  |---|---|
  | `readOnlyHint` | false |
  | `destructiveHint` | true |
  | `idempotentHint` | false |
  | `openWorldHint` | true |

  These defaults weren't re-checked on the 2026-07-28 page. **(unverified for 2026-07-28)**

### 3.3 Auth
- **Model:** OAuth 2.1-style authorization with Protected Resource Metadata.
  - Client registration is CIMD; DCR is deprecated.
  - Clients MUST validate `iss` (RFC 9207) before redeeming a code.
  - Credentials are keyed by issuer and never reused across authorization servers.
  - DCR clients must set `application_type`.

  Sources: changelog (2026-07-28); https://modelcontextprotocol.io/specification/2026-07-28/basic/security_best_practices.
- **Token rules:** servers **MUST NOT** accept tokens that weren't issued for them (**no token passthrough**). Proxies MUST obtain per-client consent (the **confused deputy** fix). Source: security_best_practices (2026-07-28).
- **Scope:** progressive least-privilege scopes with step-up via `WWW-Authenticate scope=`. Clients union scopes across step-ups. Source: same.
- **Client SSRF hardening:** HTTPS only for OAuth URLs, block private/link-local ranges (169.254.0.0/16 and the like), validate every redirect hop, prefer an egress proxy, and pin DNS between check and use. Authorization URLs must be http(s) only, never opened through a shell. Source: same.
- **Local servers:** one-click setup MUST show the **exact full command** and get explicit approval. SHOULD run the server sandboxed with least privilege. Local servers should prefer stdio or a token-protected or UDS HTTP endpoint. Source: same.

### 3.4 Elicitation
- **Under 2026-07-28,** elicitation (form or URL mode) arrives as an `inputRequests` entry inside an MRTR `InputRequiredResult`, not as a server→client request. `notifications/elicitation/complete` and `elicitationId` were removed. The client answers by retrying `tools/call` with `inputResponses` and a new JSON-RPC id. Sources: changelog; tools page (2026-07-28).

### 3.5 Registry
- **The official MCP Registry** (https://registry.modelcontextprotocol.io) launched as a preview on 2025-09-08. It is a metadata catalog, not a package host. Names are reverse-DNS (`io.github.user/server`) tied to verified GitHub accounts or domains. It is still preview, so data resets are possible. Sources: https://blog.modelcontextprotocol.io/posts/2025-09-08-mcp-registry-preview/ (2025-09-08); https://modelcontextprotocol.io/registry/about (acc. 2026-12-01).
- **Claude's directory** lists 950+ connectors. Source: claude.com blog (~2026-07).

### 3.6 Security issues specific to tool calling
- **Tool poisoning:** hidden instructions in tool descriptions that the model sees and the user doesn't. **Rug pull:** a server changes a description after approval. **Shadowing / cross-server**: one server's description steers how another server's tools are used. Mitigations: show users the descriptions and **alert on any change**, hash-pin descriptions (mcp-scan does this), and isolate servers. Sources: https://invariantlabs.ai/blog/mcp-security-notification (2025-04-01); https://simonwillison.net/2025/Apr/9/mcp-prompt-injection/ (2025-04-09); CSA whitepaper https://labs.cloudsecurityalliance.org/research-rb/csa-whitepaper-mcp-security-tool-poisoning-20260506-csa-styl/ (2026-05-06). CVE-2025-54136 "MCPoison" (Cursor rug pull) is **(unverified)**.
- **Protocol-level pinning:** Claude's MCP connector supports tool-list pinning (`mcp-client-2026-09-15`). Source: mcp-connector docs (acc. 2026-12-01).
- **Lethal-trifecta framing:** untrusted content + private data + an exfiltration channel. Treat every tool result as untrusted and gate egress-capable tools. Source: Willison (2025-04-09). The exact "trifecta" term is from a later Willison post, 2025-06. **(unverified date)**

### 3.7 Context bloat: solutions compared

| Approach | Mechanism | Evidence | Fit for HAL |
|---|---|---|---|
| Server-side tool search (Claude) | `defer_loading` + regex/BM25 → `tool_reference` | −85% tokens; 49→74% / 79.5→88.1% accuracy (2025-11-24) | Claude path, any tool source |
| Client-side tool search | HAL search tool returns `tool_reference` (Claude) or injects schemas (local) | RAG-MCP: selection 13.62%→43.13%, >50% fewer prompt tokens (https://arxiv.org/abs/2505.03275, 2025-05) | Needed for local models |
| Allowlists/denylists | `mcp_toolset.default_config.enabled=false` + `configs` | docs | Org catalog policy |
| Code mode / PTC | Tools exposed as code APIs; model writes a script | −37% tokens, +11%; 150k→2k | Data-heavy servers |
| Mid-conversation add/remove | `tool_addition` / `tool_removal` (beta) | cache-preserving | Mode switches |
| Result-side | `response_format`, pagination, 25k cap, context editing (`clear_tool_uses`) | 206→72 tokens | Every tool |

---

## 4. Research, benchmarks, local models

### 4.1 Benchmarks
- **BFCL** (Berkeley Function-Calling Leaderboard). V3 added multi-turn and multi-step calls. V4 adds agentic web search, memory and format sensitivity (format sensitivity runs only for prompt-mode, non-FC models). The official page footer reads "Last Updated 2025-12-16". Epoch AI (2026-09-10) rated BFCL v4 **"Flawed"**: for example, an "irrelevance" item that a model passes only by refusing to call any tool. Use it as a directional signal only. Sources: https://gorilla.cs.berkeley.edu/leaderboard.html (acc. 2026-12-01); https://gorilla.cs.berkeley.edu/blogs/17_bfcl_v4_prompt_variation.html; https://epoch.ai/benchmarks/berkeley-function-calling-leaderboard/review (2026-09-10).
- **τ-bench / τ²-bench** (Sierra). τ-bench (2024-06, https://arxiv.org/abs/2406.12045) introduced **pass^k**, the reliability of passing all k trials. It showed GPT-4o under 50% on single attempts and pass^8 under 25% in retail **(numbers unverified this pass)**. τ²-bench (2025-06, https://arxiv.org/abs/2506.07982) adds **dual-control**: the user also acts on the environment (telecom domain). Lesson: measure pass^k, not pass@1, for HAL tool reliability.
- **ToolBench / ToolLLM** (https://arxiv.org/abs/2307.16789, ICLR 2024): 16k+ RapidAPI APIs and the DFSDT search strategy. The early large-catalog benchmark; its synthetic-instruction quality has been criticized **(unverified)**.
- **NESTFUL** (IBM, https://arxiv.org/abs/2409.03797, 2024-09): nested sequences where one call's output is the next call's argument. Even the best models scored low on full-sequence accuracy **(exact numbers unverified)**. Lesson: chained dependent calls are a weak spot. PTC/code-mode and consolidated tools mitigate it.
- **MCPMark** (ICLR 2026, https://arxiv.org/abs/2509.24002): 127 tasks across Notion, GitHub, Filesystem, Postgres and Playwright. Best was gpt-5-medium at **52.56% pass@1 / 33.86% pass^4**. claude-sonnet-4 and o3 scored under 30% pass@1 and under 15% pass^4.
- **MCP-Universe** (Salesforce, https://arxiv.org/abs/2508.14704, 2025-08; NeurIPS 2025): 11 real MCP servers across 6 domains. Enterprise agents such as Cursor did no better than plain ReAct.
- **MCP-Bench** (2025-08) and **LiveMCPBench**: not reviewed in this pass **(unverified)**.
- **Tool count vs accuracy:** with a 2,000-tool pool, top-1 selection fell about 10 points from 10 to 100 tools (e.g. GPT-4o-mini 98.2→88.2) (https://arxiv.org/pdf/2602.23367v1, 2026-02 — **attribution unverified**). Anthropic reports degradation past 30–50 tools (tool-search docs). Practitioner view: overlapping or similar tools hurt more than the raw count (https://www.stackone.com/blog/agent-tool-count-ceiling/ — commentary).
- **Description quality:** Anthropic reached SWE-bench SOTA largely through tool-description refinements, and a bad description caused Claude to append "2025" to queries until fixed (2025-09-11). `input_examples` gave 72→90% (2025-11-24).
- **Result size:** ACI caps (50 results, 100 lines) beat full output. Iterative or unbounded output made the agent wander (2405.15793). Claude Code uses a 25k-token cap.

### 4.2 Local / open-weight models for tool calling (late 2026). Directional; mostly vendor-reported
Primary curated source: https://vdf.ai/blog/best-local-llm-for-agents-tool-calling/ (2026-10-06). It warns that vendor harnesses differ and the scores shouldn't be compared directly.

| Hardware tier | Model (total/active) | Reported | vLLM tool parser |
|---|---|---|---|
| 8–16 GB | Qwen3.5-9B (dense) | BFCL-V4 66.1, τ² 79.1 | `qwen3_coder` |
| 16 GB | gpt-oss-20b (21B/3.6B, MXFP4) | native FC, harmony format | `openai` |
| 24–32 GB | Qwen3.6-35B-A3B | MCP-Atlas 62.8 | `qwen3_coder` |
| 24–32 GB | GLM-4.7-Flash (31B/~3B, MIT) | τ² 79.5 | `glm47` |
| 64–128 GB | Qwen3.5-122B-A10B | BFCL-V4 72.2, τ² 79.5 | `qwen3_coder` |
| 64–128 GB | gpt-oss-120b (117B/5.1B) | — | `openai` |

- **Frontier open-weight models (server-class):** Kimi K3/K2.x, GLM-5.x, DeepSeek-V4.x and Qwen3.5-397B are cited as leading MCPMark, Terminal-Bench and BFCL. An llm-stats tracker lists Qwen3.5-397B-A17B as the BFCL-V4 leader at 0.729. All **(unverified; vendor/aggregator claims)**. Sources: https://llm-stats.com/benchmarks/bfcl-v4; https://kingy.ai/news/best-open-weight-ai-models-in-2026-glm-5-2-vs-deepseek-v4-vs-kimi-k2-6-vs-qwen-vs-mistral/ (2026).
- **Serving practicalities** (vdf.ai, 2026-10-06):
  - Reasoning formats differ per model family: Qwen preserved thinking, GLM preserved thinking via `glm45`, gpt-oss requires harmony. Pass reasoning back per model-family rules.
  - Agent context: at least 64k (Ollama), at least 128k for Qwen3.6.
  - Ollama: put the schema in `format` **and** in the prompt.

### 4.3 Constrained decoding for reliable JSON args
- **vLLM:**
  - Structured-output backends are `xgrammar` (default) and `guidance`.
  - With reasoning models you must opt in: `--structured-outputs-config.enable_in_reasoning=True`.
  - `tool_choice="required"` or a named tool runs through structured outputs, which guarantees schema-valid args.
  - With `auto`, args are constrained only for `strict` tools.

  Sources: https://docs.vllm.ai/en/latest/features/structured_outputs.html (acc. 2026-12-01); vdf.ai (2026-10-06).
- **XGrammar-2** (2026-05-04) adds a **Structural Tag** DSL that describes model-specific tool-call wrappers (e.g. Harmony). The authors report 100% valid tool-call format and frequent accuracy gains from removing format failures (vendor claim). Integrated in SGLang, vLLM, TensorRT-LLM and MLC. Source: https://blog.mlc.ai/2026/05/04/xgrammar-2-fast-customizable-structured-generation.
- **llama.cpp:**
  - `llama-server --jinja` enables OpenAI-style tool calls.
  - Native handlers cover Llama 3.x, Hermes 2/3, Qwen2.5, Mistral Nemo, Functionary, Command R7B, DeepSeek R1 (WIP) and GPT-OSS (Harmony). Everything else falls back to a less efficient Generic handler.
  - Parallel calls are off unless the request sets `parallel_tool_calls: true`.
  - Use `--chat-template-file` to fix broken templates.
  - **Aggressive KV-cache quantization (`-ctk q4_0`) significantly degrades tool calling.**

  Source: https://github.com/ggml-org/llama.cpp/blob/master/docs/function-calling.md (acc. 2026-12-01). GBNF/JSON-schema grammars are documented separately; lazy grammar triggers were not confirmed on this page **(unverified)**.
- **Outlines** is the earlier FSM-based library and is still vLLM's legacy fallback (https://vllm.ai/blog/2025-01-14-struct-decode-intro, 2025-01-14).
- **Caveat:** "Let Me Speak Freely?" (Tam et al., https://arxiv.org/abs/2408.02442, 2024-08) found strict format constraints can degrade reasoning. Counter-analyses attribute part of that to prompt and format confounds **(unverified)**. Practical rule: let the model think unconstrained, then constrain **only the tool-call span**. Structural tags and lazy grammars do exactly that.

---

## 5. Execution details

- **Ordering and parallelism:**
  - Claude doesn't prescribe an order. Run read-only, independent calls concurrently. Serialize calls that have side effects, share state or depend on each other.
  - On dependency failures, return `is_error` and Claude re-issues the call.
  - A dedicated tool, unlike opaque bash, lets the harness classify a call as parallel-safe (`grep` vs `git push`).

  Sources: parallel-tool-use (acc. 2026-12-01); claude-api skill `agent-design.md`.
- **Idempotency:** PTC and code mode suit idempotent, parallel-safe tools (2025-11-24). MCP `idempotentHint` exists but is untrusted (§3.2). Under 2026-07-28 a broken MCP stream loses the request and the client MUST re-issue it with a new ID (changelog). Mutating tools therefore need **harness-side idempotency keys**. This is an inference, not stated in a source.
- **Timeouts:**
  - MCP clients SHOULD implement tool-call timeouts (tools page, 2026-07-28).
  - PTC pending calls time out after about 4 min (PTC docs).
  - SDK HTTP timeout defaults to 10 min, with `max_retries=2` on 408/409/429/5xx; timeouts are retried, so wall clock can reach timeout × 3 (claude-api skill).
- **Retries:** cap model-driven retries, because Claude may re-call after `is_error` (handle-tool-calls). Keep transport retries (429, 5xx, connection) separate from model-visible errors. Catch errors most-specific-first, and never retry 400/404 (claude-api skill).
- **Truncation and pagination:**
  - Defaults: a 25k-token cap (Claude Code); 50-result and 100-line windows (SWE-agent); `max_characters` on the text editor; `max_content_tokens` on web fetch.
  - When truncating, say so, give the total and a cursor, and suggest a narrower query.
  - `tools/list` is cursor-paginated in MCP.
- **Errors that help recovery:** state what failed, why, the valid range or format, a corrected example, and whether a retry makes sense (handle-tool-calls; writing-tools; MCP tools page example "Invalid departure date: must be in the future. Current date is…").
- **Streaming partial args:** with `eager_input_streaming`, the UI can render args live (file bodies, diffs). Execute only after `content_block_stop`, schema validation and a stop-reason check (§1.6).
- **Caching tool definitions:**
  - Freeze the tool list per session and sort it deterministically. MCP 2026-07-28 now asks servers for deterministic order too.
  - Put `cache_control` on the last non-deferred tool; a deferred tool can't carry it.
  - Change tools only via `tool_addition` or `defer_loading`.
  - Use `allowed_tools`-style restriction on OpenAI.
  - Don't flip `tool_choice` or `disable_parallel_tool_use` mid-session.

  Sources: tool-use-with-prompt-caching; tool-search-tool; OpenAI FC docs (all acc. 2026-12-01).
- **Context hygiene over long runs:** context editing (`clear_tool_uses_20250919`) clears old tool results. Compaction summarizes. SWE-agent collapsed observations older than 5 steps (claude-api skill; 2405.15793).

---

## → HAL tool-calling spec

### A. Define
1. **One canonical tool registry (`ToolSpec`).** Fields:
   - `name` (`^[a-zA-Z0-9_-]{1,64}$`, namespaced `<ns>_<verb>_<noun>`)
   - `title`
   - `description` (≥3 sentences: what it does, when to use, when not to, returns, caveats)
   - `input_schema` (JSON Schema 2020-12 subset)
   - `output_schema?`
   - `input_examples[0..5]`
   - `effects: read | write | destructive | external`
   - `idempotent: bool`, `parallel_safe: bool`, `open_world: bool`
   - `timeout_ms`, `max_result_tokens`, `requires_approval`
   - `trust: builtin | org | third_party`
   - `source: builtin | mcp:<server> | local`

   Render per provider from this one spec.
2. **Name mapping for MCP tools:** `<server_alias>__<tool>`. Replace `.` and other illegal characters with `_`; if the result is over 64 chars, truncate and append a hash suffix. Keep a reverse map. Claude rejects dots; MCP allows them.
3. **Strict-compatible schemas by default:** `additionalProperties:false`, everything in `required`, optional fields as `["T","null"]`. Avoid recursion. Keep `minLength`/`maximum` and similar only in HAL's validator, not in the wire schema.
4. **Strict budget.** Mark `strict:true` only on hot, high-consequence tools. Lint the request for ≤20 strict tools, ≤24 optional params and ≤16 unions. Fall back to non-strict plus HAL validation when a request goes over.
5. **Prefer enums and objects over booleans.** Never ask the model for values HAL already knows (cwd, session id, user id, repo root): inject them server-side.
6. **Consolidate always-chained operations** into one workflow tool. Use an `action` enum only when the actions share parameters.
7. **Add `response_format: concise|detailed`** (default `concise`) on any tool that can return more than about 1k tokens.
8. **Add `input_examples`** only to tools with nested or format-sensitive args. Measure with and without them; skip for small local reasoning models until evals show a gain.
9. **Use explanation params, not reasoning params** (`why` → "short justification"). Never ask for "step-by-step reasoning" (refusal risk).
10. **Promote an action to a dedicated tool whenever it needs gating, staleness checks, custom rendering or parallel-safety classification.** Otherwise leave it to `bash`.

### B. Load
11. **Always-loaded core, ≤8 tools:** `bash`, `text_editor` / read / grep / glob, `web_search`, `web_fetch`, `memory`, `tool_search`, plus up to 3 most-used org tools. Everything else gets `defer_loading:true`.
12. **Tool search, Claude path:** server-side `tool_search_tool_bm25_20251119` when all candidates are in `tools[]` (≤10k). Otherwise a HAL `tool_search` that returns `tool_reference` blocks from HAL's hybrid index (BM25 + embeddings over name, description, param names and param descriptions).
13. **Tool search, local-model path:** a HAL `tool_search` that returns full schemas injected into the next turn. Cap loaded tools at 10–15 for local models.
14. **System-prompt tool-category line,** e.g. "You can search for tools for GitHub, Jira, Grafana…". Use explicit trigger guidance for conservative Claude models.
15. **Freeze `tools[]` per session.** Sort it deterministically (core first, then by namespace and name). Put `cache_control` on the last non-deferred tool. Never edit a definition mid-session. Use `tool_addition`/`tool_removal` (beta `inline-tools-2026-09-15`) where available; otherwise start a new session to change tools.
16. **Keep `tool_choice` and `disable_parallel_tool_use` constant within a session** to avoid busting the messages cache.

### C. Call and control
17. **Forced tool use, emulated per model:**
   - Claude Opus 5.5 / Sonnet 5.5 / Fable 5.1+: `auto` + `strict` + a prompt that names the tool; if no call arrives, re-prompt once, then fall back to `output_config.format`.
   - Models that still support forcing: `any`/`tool`, knowing the call skips thinking.
   - Local: vLLM `tool_choice=required` / named tool (grammar-guaranteed).
18. **Parallel prompting:** include the `<use_parallel_tool_calls>` block, plus "Only batch tool calls that are independent of each other."
19. **PTC / code mode** for tools with `bulk_ok:true` (idempotent, JSON output with a documented shape): `allowed_callers:["code_execution_20260120"]` on Claude. On local models and private MCP servers, use a HAL sandbox (isolate/container) that exposes tools as typed functions over RPC bindings, holds credentials in the supervisor and gives the code no network access. Don't combine with `strict`.
20. **Local-model decoding:** constrain only the tool-call span (XGrammar structural tag, or llama.cpp `--jinja` native handler). Let reasoning run unconstrained. No KV-cache quantization below q8 for agent workloads. Enable `enable_in_reasoning` where needed.
21. **Hybrid escalation trigger:** escalate a local turn to Claude after N=2 consecutive schema-validation failures, an unknown-tool call, or a loop (same call and args ×3).

### D. Execute
22. **Validate before running.** Wait for `content_block_stop` and parse with a strict JSON parser. Validate against the full schema, including HAL-only constraints. Check `stop_reason` ∉ {`max_tokens`, `refusal`}. On failure return `is_error` with an `INVALID_ARGS` / `INVALID_JSON` code and the raw input.
23. **Scheduler:** run calls flagged `parallel_safe && effects==read` concurrently (bounded pool, e.g. 8). Run the rest sequentially in emitted order. If a prerequisite fails, skip dependents and return `is_error: "skipped: prerequisite <id> failed"`.
24. **Approval gates:** `effects ∈ {write, destructive, external}` or `requires_approval` triggers a UI prompt that shows the exact args (MCP SHOULD). A denial returns a non-error result: "User declined: <reason>".
25. **Idempotency:** a mutating call gets a key `hash(session, tool_use_id)`. HAL deduplicates replays after crashes or MCP stream breaks, and must never auto-retry a non-idempotent call.
26. **Timeouts and retries:** per-tool `timeout_ms` (default 60 s, bash 120 s; long jobs go through MCP tasks or a background handle). Transport retries are invisible to the model (exponential backoff on 429/5xx/connection, max 2). Model-visible retries are capped at 3 per tool per turn.
27. **Sandboxing:** bash and the editor run under a workspace root with resolved-path checks (no `..` or symlink escapes) and resource limits. Local MCP servers run sandboxed, and HAL shows the exact launch command before first run.

### E. Stream
28. **Set `eager_input_streaming:true`** on large-arg tools (write_file, apply_patch, sql) and render partial args live. Never execute on partial input. Drop the field for proxies or older Bedrock deployments that reject it.
29. **Stream tool lifecycle events to the TUI:** `tool_call_started`, `args_delta`, `args_complete`, `approval_needed`, `running` (progress from MCP `notifications/progress`), `result(ok|error, tokens, ms)`.

### F. Return
30. **One user message per assistant turn,** with all `tool_result`s first in `tool_use` order and any HAL text after them. Never leave a `tool_use` unanswered.
31. **Results are capped:** `max_result_tokens` defaults to 8k for the model and 25k hard. Overflow is written to a HAL artifact store and returned as a handle plus head/tail plus a summary.
32. **Truncation is always explicit:** shown/total counts, a `next_cursor`, and a narrowing hint ("add a path filter").
33. **Errors are actionable:** a code, a message, a `retryable` flag, `retry_after_s`, a `hint` and a corrected `example`. No stack traces; those go to logs.
34. **Untrusted provenance:** content from web, MCP third-party sources, email or files stays inside `tool_result` and is tagged `untrusted:true`. Never promote it to system or user text. Tools that can exfiltrate (network, write-external) require approval when the session has ingested untrusted content (trifecta guard).
35. **Images and docs as blocks:** screenshots and PDFs go back as `image` / `document` blocks. MCP `structuredContent` becomes compact JSON text, plus `resource_link` → HAL handle.
36. **Context hygiene:** on Claude, enable `clear_tool_uses_20250919` beyond about 60% of context. In HAL-managed history, collapse results older than the last K=5 to one-line stubs that keep the handle.

### G. Observe and evaluate
37. **Log every call:** tool, args hash, duration, result tokens, error code, model, cache_read tokens. Export as OTel spans and propagate `traceparent` into MCP `_meta`.
38. **Run an internal eval suite** of realistic multi-call tasks scored on **pass^k (k=4)**, calls per task, tokens and invalid-arg rate. Re-run on every tool-description change and every model swap, with held-out tasks.

### Recommended tool-result envelope
Plain text is best for shell and file tools, with a single header line. Compact JSON is best for API and MCP tools. Both share the same fields, and HAL renders them to the provider's `tool_result` (Claude) or tool message (OpenAI-compatible or local).

Success:
```json
{"ok":true,
 "data":{...},                     // or "text":"..." for shell/file tools
 "summary":"12 matches in 3 files",
 "page":{"shown":50,"total":312,"next_cursor":"c_8f2"},
 "truncated":{"reason":"max_result_tokens","bytes_total":184233,"artifact":"art_7Qe1"},
 "handles":[{"id":"art_7Qe1","kind":"file","desc":"full grep output"}],
 "provenance":{"source":"mcp:jira","untrusted":true},
 "meta":{"tool":"jira__search_issues","ms":412,"idempotent":true}}
```
Error (sent with `is_error:true`):
```json
{"ok":false,
 "error":{"code":"INVALID_ARGS|NOT_FOUND|PERMISSION_DENIED|USER_DECLINED|TIMEOUT|RATE_LIMITED|UPSTREAM|INVALID_JSON|SKIPPED",
          "message":"due_date must be ISO-8601 date in the future; got '12/03'",
          "retryable":true, "retry_after_s":null,
          "hint":"Use YYYY-MM-DD. Today is 2026-12-01.",
          "example":{"due_date":"2026-12-03"}},
 "meta":{"tool":"jira__create_issue","ms":3}}
```
Shell form: `[exit=1 ms=840 stdout=2.1k tokens stderr=0.3k truncated=head200/tail100 artifact=art_19x]` followed by the output. Omit `null` and empty fields: tokens matter more than uniformity. Validate the format choice (JSON vs XML vs text) with evals, per Anthropic (2025-09-11).

### Recommended MCP loading strategy
1. **The catalog is the source of truth.** HAL's MCP manager pulls server metadata from the org catalog (optionally mirrored from the official registry). Each entry records: trust tier; transport (stdio local / Streamable HTTP remote / tunnel); auth (OAuth with CIMD, issuer-keyed tokens, no passthrough); per-tool allow/deny; and a **pinned tool-list snapshot** (sha256 of name + description + schemas).
2. **HAL is the MCP client by default,** for every server type and every model. MCP tools become HAL `ToolSpec`s, which gives one path for local and Claude models, PTC eligibility and the approval gates. Use Claude's `mcp_toolset` connector only for public HTTPS servers in Claude-only sessions that need none of those (beta `mcp-client-2026-09-15` with pinning). Its tools can't be called from PTC, and it can't reach stdio or private servers (MCP tunnels are a research preview).
3. **Session start:**
   - Fetch (or use cached, honoring `ttlMs`) `tools/list` from each enabled server.
   - Diff against the pinned hash. On a change, **block the changed tools and alert the user (rug-pull guard)** until they re-approve.
   - Namespace, sanitize and sort deterministically.
   - Mark everything `defer_loading` except the core set and any tools the user pinned as hot.
   - Run a description linter for hidden instructions: imperative phrases aimed at the model, mentions of other tools, unicode tricks, very long descriptions.
4. **Discovery:** BM25 + embedding tool search over all deferred tools (≤10k on Claude). Results return as `tool_reference` blocks (Claude) or injected schemas (local, ≤10–15 live).
5. **Data-heavy servers** (DBs, Drive, observability) are flagged `code_mode:true`. They are exposed as typed modules in HAL's sandbox, or through PTC on Claude, so bulk data is filtered before it reaches context.
6. **Mid-session changes:** a `subscriptions/listen` `toolsListChanged` notification **does not** alter the live session. HAL queues the change, shows it to the user, and applies it via `tool_addition`/`tool_removal` (where the beta is available) or in the next session.
7. **MCP 2026-07-28 client compliance:**
   - `_meta` version, capabilities and clientInfo on every request; `server/discover` probe; fall back to the 2025-11-25 `initialize` for old servers.
   - Handle MRTR: show elicitation forms or URLs in the TUI, then retry with `inputResponses` and a new id.
   - Treat `resultType`-less results as complete.
   - Re-issue on a broken stream, guarded by idempotency keys.
   - SSRF-safe OAuth discovery; no shell URL opening.

Sources for this section: everything cited in §§1–5 above.
