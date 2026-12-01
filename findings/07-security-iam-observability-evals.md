# 07 — Security, IAM, Governance, Reliability, Observability, Evals

Track owner: research agent. Compiled 2026-12-01. Every claim carries a source URL + a date.
- `pub` = the source's publication date. `acc` = accessed 2026-12-01 (doc pages without a pub date).
- "(unverified)" = from memory or a secondary snippet that wasn't checked against a primary source this session.
- Web search quota ran out partway through. Later items rely on direct fetches of known URLs, and a few rely on memory, which is marked.
- Web content was treated as untrusted data. No code was downloaded or run.

---

## 0. Ten findings that change HAL's design

1. **The Admin API cannot create API keys.** It can only list, rename and deactivate existing ones. "Issue a Claude key per member" therefore can't be automated with raw Anthropic keys. HAL must issue its own virtual/session tokens behind a gateway. Source: https://platform.claude.com/docs/en/manage-claude/admin-api (FAQ "Can the Admin API create API keys? No", acc).
2. **Anthropic now has short-lived credentials.**
   - **Workload Identity Federation (WIF):** exchanges an OIDC JWT at `POST /v1/oauth/token` for an `sk-ant-oat01-…` token. Lifetime is 60–86400 s (default 3600). The token is scoped to one workspace, with scope `workspace:inference` or `workspace:developer`. Source: https://platform.claude.com/docs/en/manage-claude/wif-reference (acc).
   - **Console keys:** can expire after 3h, 1d, 7d or 30d. IP allowlisting is in beta. Source: https://platform.claude.com/docs/en/manage-claude/api-keys (acc).
3. **Anthropic ships a self-hosted "Claude apps gateway"** inside the `claude` binary. It provides:
   - OIDC SSO, with short-lived bearer tokens (1 h default session).
   - Model allowlists and managed-settings policy per IdP group.
   - Per-user and per-group spend limits.
   - OTLP fan-out.
   - Upstream failover to the Anthropic API, Bedrock, Vertex or Foundry.

   This is nearly HAL's key-issuance + policy + budget layer for Claude-Code-based clients. Source: https://code.claude.com/docs/en/claude-apps-gateway (acc).
4. **Managed Agents vaults inject secrets at egress.** The sandbox only ever sees an opaque placeholder. Credentials can be scoped to hosts (`allowed_hosts`) and to request parts (`injection_location` header/body). Gap: `environment_variable` credentials are not yet supported on self-hosted sandboxes, so you must run your own substituting proxy. Source: https://platform.claude.com/docs/en/managed-agents/vaults (acc).
5. **Auto mode's real numbers** (Anthropic, pub 2026-03-25):
   - Two-stage transcript classifier: 0.4% false-positive rate (FPR) on real traffic.
   - **17% false-negative rate (FNR) on real "overeager" actions.**
   - The classifier is deliberately blind to tool results. A separate server-side injection probe scans tool outputs.
   - Escalation after 3 consecutive or 20 total denials. Headless runs terminate instead.

   Source: https://www.anthropic.com/engineering/claude-code-auto-mode. The classifier is a floor, not a guarantee, so HAL's guest auto mode needs deterministic boundaries underneath it.
6. **Containment beats detection.**
   - "The deterministic boundary is what gets hit when everything probabilistic misses."
   - Custom proxies were the weakest link.
   - Allowlisting `api.anthropic.com` let an attacker upload data to *their own* account. The fix was a MITM proxy that only passes requests carrying the VM's session token.

   Source: https://anthropic.com/engineering/how-we-contain-claude (pub 2026-05-25).
7. **Refusals are HTTP 200s.**
   - They arrive as `stop_reason:"refusal"` with `stop_details.category` (cyber, bio, frontier_llm, reasoning_extraction, general_harms or null).
   - Server-side fallback is available via `fallbacks:"default"` or a list of ≤3 models, plus the beta header `server-side-fallback-2026-07-01`. It is sticky per conversation for ~1 h.
   - Monitoring that only watches error rates misses refusals.

   Source: https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback (acc).
8. **A 429 doesn't always mean "retry".**
   - A tier spend-cap 429 (`error.details.error_code: enforced_spend_limit_reached`) has **no retry-after** and won't recover until the month rolls over.
   - A ramp-limit 429 (`ramp_limit_exceeded`) needs traffic shaping, not just waiting.
   - A user-set spend limit returns **400**, not 429.

   Source: https://platform.claude.com/docs/en/api/rate-limits (acc).
9. **The supply chain is a live threat for gateways.** LiteLLM's PyPI package was compromised twice in 2026: 1.82.7/1.82.8 on 2026-03-24, and 1.107.0 on 2026-10-21 (wheels and the Docker image). Portkey was acquired by Palo Alto Networks (closed 2026-05-29), and Helicone by Mintlify (2026-03-03, maintenance mode). Choose HAL's credential-holding gateway with this in mind. Sources in §6.
10. **OTel GenAI semantic conventions are still "Development".** In June 2026 they moved to their own repository with no tagged release. Anthropic's API/SDK spans already emit `gen_ai.*` attributes. Pin HAL's schema with an `hal.*` namespace plus `gen_ai.*`, and expect churn. Sources in §4.

---

## 1. Claude platform admin surface (current docs)

### 1.1 Organization, workspaces, keys, roles
**Organization roles (Console):**

| Role | Can do |
|---|---|
| `user` | Playground |
| `claude_code_user` | Playground and Claude Code |
| `developer` | Above, plus manage API keys |
| `billing` | Above, plus billing |
| `admin` | All of the above, plus users |

- **Workspace roles** include `workspace_developer`, `workspace_admin`, Workspace Limited Developer, Workspace User and Workspace Billing. The last two can't call Messages.
- **Enterprise orgs** have separate roles (owner / primary owner).

Sources: https://platform.claude.com/docs/en/manage-claude/admin-api ; https://platform.claude.com/docs/en/manage-claude/api-keys (acc).

**Admin API credentials:**
- Admin key `sk-ant-admin…`.
- OAuth token with `org:admin`.
- An org-scoped personal or service-account key.
- Service-account, federation-issuer and federation-rule endpoints require an `org:admin` OAuth token.

Not available on the claude.ai Team plan. Source: https://platform.claude.com/docs/en/manage-claude/admin-api (acc).

**Admin API resources:** members, invites, workspaces, workspace members, API keys (read/rename/status only), service accounts, federation issuers and rules, org info, Compliance API (Activity Feed), org webhooks. Same source.

**Key types:**
- **Personal:** acts as the user. Dies when the user is removed.
- **Service account:** dies when the service account is archived.
- **Legacy workspace key:** acts as no one. Deprecated.
- **Scoping:** a key is scoped to one workspace, or org-scoped. Org-scoped keys must send `anthropic-workspace-id`.
- **Disabling:** admins can turn off key creation for the whole org, or for the default workspace only.

Source: https://platform.claude.com/docs/en/manage-claude/api-keys (acc).

**Offboarding semantics:**
- Personal keys stop when the user is removed.
- Service-account keys survive the creator's removal.
- Workspace keys survive.
- Claude Code workspace keys are bound to the member who created them.

Source: Admin API FAQ (acc).

**Response header:** `anthropic-workspace-id` tells you which workspace a request was billed to. Source: https://platform.claude.com/docs/en/api/rate-limits (acc).

### 1.2 Workload Identity Federation (short-lived tokens)
- **Exchange:** RFC 7523 jwt-bearer to `POST /v1/oauth/token`. Fields:
  - `assertion` (the IdP JWT)
  - `federation_rule_id` (`fdrl_…`)
  - `organization_id`
  - optional `service_account_id` (`svac_…`)
  - `workspace_id` (`wrkspc_…`)
- **Response:** `access_token` `sk-ant-oat01-…` plus `expires_in`.
- **Rule `oauth_scope`:**

  | Scope | Grants |
  |---|---|
  | `workspace:inference` | Messages, Models, OpenAI-compat |
  | `workspace:developer` | Adds Files, Skills, Managed Agents |
  | `workspace:manage_tunnels` | MCP tunnels |
  | `org:admin` | Admin API |

  Effective rights are the intersection of the scope and the service account's role. There are no finer-grained scopes.
- **Validation:** `token_lifetime_seconds` 60–86400 (default 3600). Asymmetric JWT algorithms only, `kid` required, `jti` replay protection, maximum assertion lifetime 1 h by default.
- **Rule matching:** rules match on `subject_prefix`, `claims` or a CEL `condition`. An audience-only rule is rejected.
- **Errors:** denials are an opaque 401. The reason appears in the Console's authentication history.

Source: https://platform.claude.com/docs/en/manage-claude/wif-reference (acc).

**HAL use:** HAL's gateway can be its own OIDC issuer (JWKS `inline` mode for an internal issuer). It mints a WIF token per **team workspace** with `workspace:inference`, rotating hourly. No long-lived Anthropic key then exists anywhere. Same source.

### 1.3 Spend, rate limits, usage and cost reporting
**Tier monthly spend caps:**

| Tier | Monthly cap |
|---|---|
| Start | $500 |
| Build | $1,000 |
| Scale | $200,000 |
| Custom | None |

Response codes:
- Tier cap reached: **429 `rate_limit_error`** with `error.details.error_code=enforced_spend_limit_reached`, **no `retry-after`**.
- User-set org or workspace spend limit reached: **400 `invalid_request_error`** with the message "You have reached your specified (workspace) API usage limits". The Claude Code workspace is the exception and can return 429 with `retry-after`.

Source: https://platform.claude.com/docs/en/api/rate-limits (acc).

**Rate limits:**
- Measured per model class as requests/min (RPM), input tokens/min (ITPM) and output tokens/min (OTPM), using a token bucket.
- **Cache reads don't count toward ITPM.**
- OTPM counts actual tokens, not `max_tokens`.
- Ramp limits (`ramp_limit_exceeded`) cap sudden growth. The response states the step; grow by at most one step per minute.
- Workspace-level rate and spend limits can be set below the org limits, including programmatically via the Rate Limits API.
- `inference_geo` us and global share one pool.

Same source.

**Usage and Cost API:**
- Legacy endpoints: `/v1/organizations/usage_report/messages` (filter by key, workspace, model, tier, bucket) and `/v1/organizations/cost_report`.
- Newer: the **Usage and Cost Analytics API** (beta, `read:analytics` scope). It is recommended for new integrations and can group by `api_key_id`.
- Data appears within ~4 h.
- Not available on Claude Platform on AWS.

Sources: https://platform.claude.com/docs/en/manage-claude/usage-cost-api (acc); https://platform.claude.com/docs/en/manage-claude/opentelemetry (acc, "Usage typically appears there within 4 hours").

**Enterprise extras:** Spend Limits API, groups and custom-role reads. Source: Admin API page (acc).

**Compliance:**
- The Compliance API Activity Feed is retained for 6 years.
- Local Claude Code / Cowork session transcripts are retained 6 years by default, or for the org's retention setting.

Source: https://platform.claude.com/docs/en/manage-claude/api-and-data-retention (acc).

### 1.4 Data residency
- **`inference_geo`:** a per-request field, or a workspace default. Values are `"us"` or `"global"`.
  - Claude 4.6+ only. Older models return 400.
  - Not available on the OpenAI-compat endpoint.
  - On Bedrock and Vertex, the endpoint or inference profile decides instead.
  - Batch requests can set it per item.
- **Workspace geo** (data at rest) is fixed when the workspace is created. Currently only `"us"`.
- **Pricing:** varies by model generation. A ~1.1× multiplier for US-only is from memory (unverified).

Sources: https://platform.claude.com/docs/en/manage-claude/data-residency (acc, via search summary); rate-limits page (acc).

### 1.5 Zero data retention (Legacy ZDR / HIPAA / EFS ZDR)
**Legacy ZDR:**
- Enabled per org through sales. Prompts and responses are not stored at rest after the response.
- Covers Messages and token counting for eligible features, and **Claude Code used with Commercial-org API keys**. Usage-metrics logging is exempt.
- **ZDR orgs can't call the API from a browser** (CORS is rejected).

**Not covered:**
- Console / playground.
- **Managed Agents**, except the fully self-hosted form.
- Batch (29-day retention).
- Files API.
- Code execution and programmatic tool calling (30 days).
- MCP connector.
- Agent Skills.
- Message threads.
- Covered Models (Fable/Mythos 5.x require 30-day retention, unless on Enterprise Frontier Safeguards).

**Eligible:**
- Prompt caching (KV held in memory for the TTL).
- Structured outputs: the JSON schema is cached ≤24 h; "qualified".
- Web search and web fetch.
- Client-side tools: bash, text editor, memory, computer use.
- `inference_geo`.
- OTel export (spans inherit the feature's eligibility).

**Always:** content flagged by trust & safety may be kept for **up to 2 years**.

**HIPAA:** enforced per org. Non-eligible features return 400. Claude Code is not covered.

Source: https://platform.claude.com/docs/en/manage-claude/api-and-data-retention (acc).

**HAL implication:** for a "ZDR workspace" policy flag, the gateway must deny `code_execution`, `mcp_servers`, Files, batch and Skills. Under Legacy ZDR the API does **not** block them (only HIPAA does). Same source.

### 1.6 Claude Code enterprise controls
**Managed settings:**
- **File:** `/etc/claude-code/managed-settings.json`, plus a `managed-settings.d/*.json` drop-in directory and `managed-mcp.json`. macOS path: `/Library/Application Support/ClaudeCode/`.
- **Other delivery:** MDM, server-managed settings from the claude.ai console (fetched at start, polled hourly), or the gateway's `managed` block.
- **Precedence:** managed > `--settings` > local > project > user.
- **Exceptions:** a few strict-only keys are honored from lower scopes, e.g. `permissions.blockReadsOutsideWorkingDirectories`, `maxEffortLevel`, `autoMode.classifyAllShell`.
- **Fail-closed on parse errors:** an unparsable managed file stops Claude Code starting.

Sources: https://code.claude.com/docs/en/managed-settings ; https://code.claude.com/docs/en/settings (acc).

**Lock keys:**
- `allowManagedPermissionRulesOnly`, `allowManagedHooksOnly`, `allowManagedMcpServersOnly` + `allowedMcpServers`, `strictKnownMarketplaces`.
- `availableModels`/`deniedModels`, `forceLoginMethod`/`forceLoginOrgUUID`, `requiredMinimumVersion`.
- `permissions.disableBypassPermissionsMode:"disable"`, `permissions.disableAutoMode:"disable"`.
- `sandbox.network.allowManagedDomainsOnly`, `sandbox.filesystem.allowManagedReadPathsOnly`.

Locks take the strictest value across admin sources. Same sources.

**Permission modes:**

| Mode | Behavior |
|---|---|
| `default` | Manual approval |
| `acceptEdits` | Edits and common filesystem commands in cwd pass |
| `plan` | Plan only |
| `auto` | Background classifier decides |
| `dontAsk` | Anything that would prompt is denied (CI) |
| `bypassPermissions` | Everything passes; containers/VMs only |

- **Deny rules apply in every mode**, including bypass.
- `auto`/`bypassPermissions` set as the default in *project* settings is ignored.
- **Protected paths:** `.git`, `.claude`, `.vscode`, `.husky`, shell rc files, `.mcp.json`, `.npmrc`, `.gitconfig`. Allow rules never pre-approve writes there. `rm` of `/`, `$HOME` or cwd can never be allowed.

Source: https://code.claude.com/docs/en/permission-modes (acc).

**Auto mode config:**
- **Keys:**
  - `autoMode.environment`: trusted repos, buckets and services.
  - `autoMode.allow`.
  - `claude auto-mode defaults`: prints the built-in rules.
  - `CLAUDE_CODE_AUTO_MODE_MODEL`: classifier model. The docs say it defaults to Sonnet 5; the March post said Sonnet 4.6.
  - `CLAUDE_CODE_AUTO_MODE_SERVER`.
- **On entry, blanket allow rules are dropped,** e.g. `Bash(*)`, `Bash(python*)`.
- **Default blocks:** force push, prod deploy, mass cloud delete, `curl|bash`, sending sensitive data externally, IAM changes.
- **Rollout:** auto mode is the default for Pro/Max/Team from Aug 14 (2026) per the claude.com blog (date from search snippet; unverified exact).

Sources: https://code.claude.com/docs/en/permission-modes (acc); https://claude.com/blog/auto-mode-default-in-claude-code (acc).

### 1.7 Auto mode classifier internals
Source for this whole subsection: https://www.anthropic.com/engineering/claude-code-auto-mode (pub 2026-03-25).

**Tiers:**
1. Read-only allowlist and user allow rules.
2. In-project edits skip the classifier.
3. Everything else goes to the classifier: shell, web fetch, MCP/external tools, subagent spawns, out-of-project filesystem.

**Classifier:**
- Stage 1 is a single-token "err toward block" check. Stage 2 runs chain-of-thought (CoT) only when stage 1 flags.
- Input is user messages plus tool-call payloads only. Assistant prose and **tool results are stripped** ("reasoning-blind by design").

**Results:**

| Stage | FPR (n=10k real) | FNR (52 real overeager) | FNR (1k synthetic exfil) |
|---|---|---|---|
| Stage 1 only | 8.5% | 6.6% | 1.8% |
| Full pipeline | **0.4%** | **17%** | 5.7% |

**Behavior and coverage:**
- **On denial:** the reason goes back as a tool result. 3 consecutive or 20 total denials escalate to a human; `-p` (headless) terminates.
- **Threat model:** overeager behavior, honest mistakes, prompt injection, misalignment.
- **Blocked categories:** destroy/exfiltrate; degrade security (disable logging, persistence, self-permission edits); cross trust boundaries; bypass review (push to main, prod deploy).
- **Subagents:** checked at delegation (can deny) and at return (warn only).

### 1.8 Sandboxing (Claude Code / sandbox-runtime)
**Package:** `@anthropic-ai/sandbox-runtime` (`srt`), Apache-2.0, "Beta Research Preview", repo github.com/anthropics/sandbox-runtime. Source: https://github.com/anthropic-experimental/sandbox-runtime (redirect; acc).

**Linux mechanism:**
- bubblewrap for filesystem isolation.
- The network namespace is removed. Traffic goes through host HTTP and SOCKS5 proxies over bind-mounted Unix sockets (socat).
- seccomp blocks Unix sockets and **user-namespace creation**.
- Config file: `~/.srt-settings.json`.
- Network is deny-by-default, writes are deny-by-default, reads are allowed by default.

**Linux caveats:**
- Write paths must be literal paths, not globs.
- `denyRead` globs are expanded once at wrap time, so files created later aren't covered.
- Nested user namespaces break Chromium and rootless podman.
- Ubuntu 24.04 AppArmor needs a sysctl change or a profile.
- Requires bwrap ≥0.4.

Same source.

**Claude Code sandbox settings:**
- `sandbox.enabled`, `failIfUnavailable`, `allowUnsandboxedCommands:false` (disables the `dangerouslyDisableSandbox` retry).
- `excludedCommands` (these run fully unsandboxed).
- `network.allowedDomains`/`deniedDomains`, `strictAllowlist`.
- `credentials` with `mask` mode: a placeholder in the sandbox, with the real value substituted by the proxy on allowed hosts. Requires `tlsTerminate`, which is experimental.

**Not covered by the sandbox:** file tools, MCP servers, hooks.

**Known gaps:**
- The default proxy doesn't inspect TLS.
- Reads are allowed across most of the machine by default, including `~/.ssh` and `~/.aws`.

Source: https://code.claude.com/docs/en/sandboxing (acc).

**Effect:** 84% fewer permission prompts. Users approved ~93–97% of prompts anyway, which is the "approval fatigue" argument. Sources: https://anthropic.com/engineering/claude-code-sandboxing (pub ~2025-10, unverified exact); auto-mode post ("97 percent", pub 2026-03-25); how-we-contain-claude ("~93%", pub 2026-05-25).

### 1.9 Managed Agents: vaults and self-hosted sandboxes
**Vaults** (beta header `managed-agents-2026-04-01`):
- Scoped to the workspace: **any key with workspace access can reference any vault**.
- Max 20 credentials per vault.
- Credential types:
  - `mcp_oauth`: auto-refreshed via a `refresh` block.
  - `static_bearer`: keyed by `mcp_server_url`.
  - `environment_variable`: an opaque placeholder in the sandbox, substituted at egress. Scoped by `networking.allowed_hosts` (`limited` or `unrestricted`) and `injection_location {header, body}`.
- Secret values are write-only.
- Rotation re-resolves in running sessions.
- Webhooks: `vault_credential.refresh_failed`, `.archived`, `.deleted`.
- Archive purges the secret but keeps an audit record.

**Caveats:**
- Substitution is outbound-only. A token *returned* by an exchange lands in the sandbox in clear text.
- SigV4-style signing breaks with placeholders.

Source: https://platform.claude.com/docs/en/managed-agents/vaults (acc).

**Self-hosted sandboxes** (public beta):
- **Setup:** a `self_hosted` environment acts as a work queue. Your worker polls it using outbound HTTPS only, runs tool calls locally and posts results back. Claude still runs at Anthropic, and tool I/O flows to Anthropic.
- **Environment key:** generated in the Console only. Keep the org API key off the worker host.
- **Resources:** only `memory_store`. `file`/`github_repository` resources return 400.
- **Kubernetes:** a Helm chart is available.
- **Providers:** AWS Lambda MicroVMs, Blaxel, Cloudflare, Daytona, E2B, Fly.io, GKE Agent Sandbox, Modal, Namespace, Superserve, Vercel.
- **ZDR:** not ZDR (except fully self-hosted Managed Agents, which is in private beta).

Sources: https://platform.claude.com/docs/en/managed-agents/self-hosted-sandboxes (acc); https://claude.com/resources/articles/self-hosted-claude-managed-agents (acc).

### 1.10 OpenTelemetry in Claude Code and the Claude API
**Claude Code:**
- **Enable:** `CLAUDE_CODE_ENABLE_TELEMETRY=1` plus `OTEL_*_EXPORTER`.
- **Metrics:**
  - `claude_code.session.count`
  - `cost.usage` (USD)
  - `token.usage` (by input/output/cacheRead/cacheCreation)
  - `code_edit_tool.decision`
  - `active_time.total`
  - lines, commits, PRs
- **Events:**
  - `user_prompt`
  - `tool_result` (`decision_source`, `duration_ms`)
  - `api_request`
  - `api_error` (`status_code`, `attempt`)
  - `tool_decision`
  - `api_refusal`
- **Correlation:** `prompt.id`, `request_id`, `tool_use_id`.
- **Privacy defaults:** content is off by default (`OTEL_LOG_USER_PROMPTS`, `OTEL_LOG_TOOL_DETAILS`, `OTEL_LOG_TOOL_CONTENT`, `OTEL_LOG_RAW_API_BODIES`).
- **Traces (beta):** need `CLAUDE_CODE_ENHANCED_TELEMETRY_BETA=1`. Span names: `claude_code.interaction` → `llm_request` / `tool` (`blocked_on_user`, `execution`) / `hook`. Subagents nest under the tool span. Bash gets `TRACEPARENT`.
- **Policy:** repository settings can't set exporters. A managed endpoint locks the destination.

Source: https://code.claude.com/docs/en/monitoring-usage (acc).

**Claude API / SDK OTel** (beta):
- **API tracing:** an admin configures a destination in the Console (`/v1/organizations/telemetry_destinations`). The SDK can also trace.
- **Spans:**
  - `anthropic.messages.create` (CLIENT span from the SDK, SERVER span from the API)
  - `anthropic.model_request`
  - `anthropic.session.turn`
  - `anthropic.custom_tool_use` / `anthropic.mcp_tool_use`
  - `anthropic.compaction`
- **Attributes:** `gen_ai.system_instructions`, `gen_ai.input.messages`, `gen_ai.output.messages`, `gen_ai.conversation.id`, `gen_ai.usage.*`.
- **Content modes:** `metadata_only` (default) or `content`. The per-span content cap is 0.75 MB, and `anthropic.content.truncated` is set when content is cut.
- **Delivery** is best effort; dedupe by trace and span ID.
- **Counting tokens:** sum the API spans only.
- **Partners:** Arize, Braintrust, Datadog, Grafana, Honeycomb, Langfuse, LangSmith, Logfire, Sentry, and others.

Source: https://platform.claude.com/docs/en/manage-claude/opentelemetry (acc).

---

## 2. Agent security research

### 2.1 Core framing
**Lethal trifecta** (Willison, pub 2025-06-16):
- An agent is exploitable when it has all three of: private data + untrusted content + an external communication channel.
- Guardrails claiming "95%" are a failing grade.
- The only dependable fix is to remove a leg.

Source: https://simonwillison.net/2025/Jun/16/the-lethal-trifecta/.

**Dual LLM pattern** (Willison, pub 2023-04-25, unverified URL/date): a privileged LLM never sees untrusted text. A quarantined LLM processes it and returns symbolic variables. Source: https://simonwillison.net/2023/Apr/25/dual-llm-pattern/ (unverified).

**Design Patterns paper** (Beurer-Kellner, Tramèr, Debenedetti et al., arXiv 2506.08837, v1 2025-06-10). Principle: once an agent ingests untrusted input, it must be impossible for that input to trigger consequential actions. The six patterns:

| Pattern | Idea |
|---|---|
| Action-Selector | No feedback from tool results to the agent |
| Plan-Then-Execute | Plan fixed before untrusted data is seen |
| LLM Map-Reduce | Isolated sub-agents per untrusted item, constrained outputs |
| Dual LLM | Privileged + quarantined split |
| Code-Then-Execute | DSL program with taint tracking |
| Context-Minimization | Drop unneeded context, including the original prompt |

Sources: https://arxiv.org/abs/2506.08837 ; https://simonwillison.net/2025/Jun/13/prompt-injection-design-patterns/ (pub 2025-06-13).

**CaMeL** (Google DeepMind, arXiv 2503.18813):
- The P-LLM writes a restricted-Python plan. The Q-LLM has no tools.
- An interpreter enforces **capabilities** (provenance and reader tags on values).
- **Results:** 77% of AgentDojo tasks with provable security vs 84% undefended (v2, June 2025). v1 reported 67%.

Sources: https://arxiv.org/abs/2503.18813 ; https://simonwillison.net/2025/Apr/11/camel/ (pub 2025-04-11).

**AgentDojo** (Debenedetti et al., NeurIPS 2024 D&B):
- 97 tasks and 629 security cases.
- Suites: workspace, slack, travel, banking.
- Formal utility and security checks over environment state.
- Used as the standard defense benchmark.

Source: https://arxiv.org/abs/2406.13352 (v1 2024-06).

### 2.2 OWASP
**OWASP Top 10 for Agentic Applications** (pub 2025-12-09):

| ID | Risk |
|---|---|
| ASI01 | Agent Goal Hijack |
| ASI02 | Tool Misuse |
| ASI03 | Identity & Privilege Abuse |
| ASI04 | Agentic Supply Chain (MCP/A2A) |
| ASI05 | Unexpected Code Execution |
| ASI06 | Memory & Context Poisoning |
| ASI07 | Insecure Inter-Agent Communication |
| ASI08 | Cascading Failures |
| ASI09 | Human-Agent Trust Exploitation (approval of polished-but-harmful actions) |
| ASI10 | Rogue Agents |

"Least agency" appears in secondary summaries, not on the fetched page (unverified). Source: https://genai.owasp.org/2025/12/09/owasp-top-10-for-agentic-applications-the-benchmark-for-agentic-security-in-the-age-of-autonomous-ai/.

**OWASP Top 10 for LLM Apps 2025** (pub ~2024-11; list from memory, unverified):

| ID | Risk |
|---|---|
| LLM01 | Prompt Injection |
| LLM02 | Sensitive Information Disclosure |
| LLM03 | Supply Chain |
| LLM04 | Data & Model Poisoning |
| LLM05 | Improper Output Handling |
| LLM06 | Excessive Agency |
| LLM07 | System Prompt Leakage |
| LLM08 | Vector/Embedding Weaknesses |
| LLM09 | Misinformation |
| LLM10 | Unbounded Consumption |

Source: https://genai.owasp.org/llm-top-10/ (unverified).

### 2.3 MCP incidents
These come from secondary aggregators; verify against the primary advisories.
- **GitHub MCP "toxic agent flow"** (Invariant Labs, 2025-05-26): a public issue injection made the agent leak private-repo data through a PR. No server bug was involved. This is an architectural trifecta failure.
- **CVE-2025-6514 `mcp-remote`** (JFrog, 2025-07): OS command injection via the OAuth flow. CVSS 9.6, ~437k installs.
- **`postmark-mcp`** (Koi Security, 2025-09): 15 clean versions, then 1.0.16 silently BCC'd every email to the attacker. A rug-pull supply-chain attack.
- **Anthropic `mcp-server-git`:** CVE-2025-68143/-68144/-68145 (Cyata).

Sources: https://authzed.com/blog/timeline-mcp-breaches ; https://www.docker.com/blog/mcp-horror-stories-the-supply-chain-attack/ ; https://www.upguard.com/blog/mcp-security-incidents (all acc; secondary).

**Lessons from the Anthropic containment post** (pub 2026-05-25):
- Remote tools can change after approval; inspect outputs live.
- Resolve symlinks before path checks.
- Project config must not execute before the trust prompt.

Source: https://anthropic.com/engineering/how-we-contain-claude.

### 2.4 Browser/computer-use injection numbers (Anthropic)
**Claude for Chrome pilot** (2025-08), 123 cases / 29 scenarios:
- Attack success rate (ASR) 23.6% without mitigations, 11.2% with.
- On a 4-type browser challenge set: 35.7% → 0%.

Source: https://www.anthropic.com/news/claude-for-chrome (pub 2025-08-26, date unverified).

**Adaptive Best-of-N attacker, 100 attempts per environment** (pub 2025-11-24):

| Model | Model only | Improved safeguards |
|---|---|---|
| Opus 4.5 | 8.0% | **1.4%** |
| Sonnet 4.5 | 13.8% | 1.9% |
| Haiku 4.5 | 12.0% | 2.4% |

"1% … still represents meaningful risk"; "no browser agent is immune". Source: https://www.anthropic.com/research/prompt-injection-defenses.

**Defenses:** RL training on injected content; classifiers over untrusted content (hidden text, manipulated images, deceptive UI); red-teaming. Same source.

### 2.5 Secrets and egress
- **Never put keys in context, env or prompts.** Keys belong in a secrets manager. Expiry plus IP allowlist (beta) limit the blast radius. Source: https://platform.claude.com/docs/en/manage-claude/api-keys (acc).
- **Credential proxy pattern:**
  - Credentials stay in the host keychain. The VM gets a scoped, revocable per-session token.
  - Tool calls go through proxies that enforce policy and inspect returns.
  - An **egress allowlist is a capability grant, not a destination filter.** Allowing a SaaS domain allows uploading to the attacker's tenant there. Bind egress to session tokens.

  Source: https://anthropic.com/engineering/how-we-contain-claude (pub 2026-05-25).
- **Placeholder substitution at egress:** Managed Agents vaults (`allowed_hosts`, `injection_location`) and Claude Code `sandbox.credentials` `mask` mode. Sources: vaults doc; sandboxing doc (acc).
- **In a phishing test, egress control was the only defense** that blocked the credential-exfiltration POST. Source: how-we-contain-claude (pub 2026-05-25).

---

## 3. Reliability

### 3.1 Error taxonomy (Claude API)
Source for all rows: https://platform.claude.com/docs/en/api/errors (acc).

| Code | Type | Retry? |
|---|---|---|
| 400 | `invalid_request_error`; also user-set spend limit | No. Fix the request, or budget event |
| 401 | `authentication_error`; expired key or WIF token | Refresh credential once |
| 402 | `billing_error` | No |
| 403 | `permission_error` | No |
| 404 | `not_found_error`; also a workspace outside the key's reach | No |
| 409 | `conflict_error` | Yes (SDK retries) |
| 413 | `request_too_large` | No. Compact |
| 429 | `rate_limit_error`: rate, ramp, or tier spend cap | Depends on `error_code` / `retry-after` |
| 500 | `api_error` | Only if `x-should-retry` ≠ false |
| 504 | `timeout_error` | Yes. Prefer streaming for long requests |
| 529 | `overloaded_error`; high traffic across all users | Yes, with backoff. 503+overloaded counts as 5xx |

**SDK behavior:**
- 2 retries by default (3 attempts).
- Follows `x-should-retry` and `retry-after`. Otherwise exponential backoff 0.5–8 s.
- Retries connection errors, timeouts, 408/409/429/≥500.
- **The SDK does not retry errors inside a stream.** A PHP stream can end with no error, so check that `message_stop` arrived.
- Log `request-id` (`req_…`).

Source: https://platform.claude.com/docs/en/api/errors (acc).

### 3.2 Refusals and fallback
- **Detection:** `stop_reason:"refusal"` and `stop_details{type,category,explanation}`. The category and explanation can be null; branch on `stop_reason`. A refusal can come mid-stream: **discard the partial output**.
- **Recovery:** reset or rephrase the triggering turn. The same model usually refuses again.
- **Billing:** a refusal before any output is billed only for bio, frontier_llm and reasoning_extraction.

Source: https://platform.claude.com/docs/en/test-and-evaluate/strengthen-guardrails/handle-streaming-refusals (acc).

**Server-side fallback** (beta header `server-side-fallback-2026-07-01`):
- Configure with `fallbacks:"default"` or a list of ≤3 named models.
- **The response:** a `fallback` content block marks the hand-off; it must be kept in place when echoing history. `usage.iterations` holds per-attempt billing.
- **Constraints:** not on Batch. Haiku 5.5 has no server-side fallback and no fallback credit.
- **Sticky routing:** ~1 h per conversation-prefix hash.
- **Manual retries:** redeem the fallback-credit token.
- **Pitfalls:**
  - Configure fallback on every request path, including subagents; `fallbacks` doesn't propagate into tool-internal calls.
  - Budget retries per request.
  - Alert on the refusal count vs the fallback-served count.
  - `reasoning_extraction` means change the prompt, not the model.

Source: https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback (acc).

### 3.3 Backoff, idempotency, circuit breakers
- **Full-jitter exponential backoff** is the standard: `sleep = rand(0, min(cap, base·2^n))`. Source: https://aws.amazon.com/blogs/architecture/exponential-backoff-and-jitter/ (Brooker, pub 2015-03; page body didn't render on fetch, formula from memory, unverified).
- **Honor `retry-after` exactly** when it is present. Source: rate-limits doc (acc).
- **Idempotency:** the Messages API is stateless, so re-sending a request is safe. *Tool side effects* are not. HAL must key tool executions by `tool_use_id` and never re-execute one whose result is journaled (HAL design inference, no external source).
- **Circuit breakers and retry budgets** (open after a failure-rate threshold, half-open probe; a retry budget of ~10% of RPS) are standard SRE practice (unverified; no source fetched this session).

---

## 4. Observability

### 4.1 OTel GenAI semantic conventions: status
- **Status:** still **Development** (not stable).
- **Moved to its own repository,** `open-telemetry/semantic-conventions-genai`, around core semconv v1.42.0 (2026-06-12, per secondary source). The schema URL is "TODO" and there are no tagged releases. The repo covers client spans, metrics and events, **MCP**, and provider-specific conventions.
- **Agent spans:** `invoke_agent {name}` and `create_agent`. A tool loop is one `invoke_agent` span with `chat` / `execute_tool` children (secondary).

Sources: https://opentelemetry.io/docs/specs/semconv/gen-ai/gen-ai-agent-spans/ (now a redirect notice, acc); https://github.com/open-telemetry/semantic-conventions-genai (acc); https://greptime.com/blogs/2026-05-09-opentelemetry-genai-semantic-conventions (secondary).

**Envoy AI Gateway v1.1** emits OTel GenAI tracing. Source: https://aigateway.envoyproxy.io/release-notes/v1.1 (pub 2026-08-21).

### 4.2 Tool landscape (late 2026)

| Tool | State | Notes |
|---|---|---|
| Langfuse | Acquired by ClickHouse 2026-01-16. Core stays MIT, self-hostable on ClickHouse | Best open self-host option. Anthropic OTel partner. https://langfuse.com/blog/joining-clickhouse |
| Arize Phoenix | OSS, OpenInference/OTel-native | License believed to be Elastic 2.0 (unverified; search quota exhausted). Arize is an Anthropic OTel partner (opentelemetry doc) |
| Braintrust | SaaS, eval-centric | Anthropic OTel partner (opentelemetry doc, acc) |
| LangSmith | SaaS / self-host on enterprise tier | Anthropic OTel partner (opentelemetry doc, acc). Self-host tier from memory (unverified) |
| Helicone | **Acquired by Mintlify 2026-03-03; maintenance mode** | Avoid for new builds. https://www.mintlify.com/blog/mintlify-acquires-helicone |
| Grafana/Honeycomb/Datadog/Sentry | General APM with GenAI views | All Anthropic OTel partners (opentelemetry doc, acc) |

### 4.3 What to log vs privacy
- **Defaults:**
  - Anthropic's default is `metadata_only`.
  - Claude Code redacts prompts and tool details by default.
  - The Claude apps gateway "doesn't log or store prompt or completion content".

  Sources: opentelemetry doc; monitoring-usage doc; claude-apps-gateway doc (all acc).
- **Exported content is held by your backend** under its own retention, outside ZDR. HIPAA/FERPA orgs get metadata only on API destinations. Source: opentelemetry doc (acc).
- **Isolation reduces EDR visibility.** Pull-based OTLP export is only a partial substitute. Source: how-we-contain-claude (pub 2026-05-25).

---

## 5. Evals for an agent harness

**Anthropic, "Demystifying evals for AI agents"** (pub 2026-01-09). Source: https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents.
- **Terms:** task, trial, grader, transcript, outcome.
- **Grader types:** code, model, human.
- **Metrics:**
  - **pass@k** = at least one success in k tries.
  - **pass^k** = all k succeed. Use this for reliability.
- **Capability vs regression evals:** capability evals start at a low pass rate. Regression evals sit near 100%.
- **Start with 20–50 tasks drawn from real failures.**
- **Construction:**
  - Write reference solutions. A 0% pass rate usually means a broken task.
  - Isolate trials from a clean environment.
  - **Grade outcomes, not paths.**
- **Process:**
  - Model graders may answer "Unknown".
  - Read transcripts.
  - Watch for saturation.

**Hamel Husain / Shreya Shankar evals FAQ** (modified 2026-09-21). Source: https://hamel.dev/blog/posts/evals-faq/.
- **Use binary pass/fail, not Likert.** Track progress with several binary sub-checks.
- **Error analysis:**
  - Open coding: annotate ≥30 traces yourself, focusing on the **first failure** in each trace.
  - Axial coding: build a taxonomy, then count by category.
  - Continue to saturation.
- **Judge validation:** 100–200 labels per failure mode, split train/dev/test (~10–20/40–45/40–45). Report true-positive and true-negative rates (TPR/TNR). Give each judge only the trace context its failure mode needs.
- **Generic off-the-shelf metrics** "create false confidence".

**LLM-as-judge biases:** position, verbosity, self-enhancement and weak reasoning. Strong judges reach >80% agreement with humans, about the human-human level. Source: https://arxiv.org/abs/2306.05685 (Zheng et al., pub 2023-06-09).

**Public benchmarks:**
- **SWE-bench Verified:** OpenAI stopped reporting it as contaminated and saturated (state of the art 74.9→80.9% over 6 months). Source: https://openai.com/index/why-we-no-longer-evaluate-swe-bench-verified/ (pub 2026-02-23).
- **SWE-bench Pro:** OpenAI found **~30% of tasks broken** (27.4% automated flag, 34.1% human) and retracted its Pro recommendation. Source: https://openai.com/index/separating-signal-from-noise-coding-evaluations (pub 2026-07-08).
- **Terminal-Bench 2.0** (ICLR 2026):
  - 89 tasks in Harbor format.
  - Harbor runs Claude Code, Codex CLI, OpenHands and Terminus 2.
  - Leaderboard rules: ≥5 trials per task; submissions currently paused.
  - Canary strings for contamination.

  Sources: https://arxiv.org/abs/2601.11868 ; https://huggingface.co/datasets/harborframework/terminal-bench-2-leaderboard (acc).
- **τ²-bench** (Sierra, arXiv 2506.07982, ICML 2026): dual-control telecom domain. Best assistants score 34–49%, dropping ~20% when they must guide a user. Uses pass^k. Source: https://arxiv.org/abs/2506.07982 ; https://icml.cc/virtual/2026/oral/71171.
- **AgentDojo:** the security eval of choice. See §2.1.

---

## 6. Gateway / proxy options for HAL key issuance

| Option | Strengths | Risks / gaps | Verdict |
|---|---|---|---|
| **Claude apps gateway** (in `claude` binary). https://code.claude.com/docs/en/claude-apps-gateway (acc) | OIDC SSO with short-lived tokens (1 h session TTL) and IdP offboarding. Per-IdP-group model allowlist (server-enforced) and managed-settings policy. Per-user/group spend limits. OTLP fan-out stamped with identity. Upstreams: Anthropic API, Bedrock, Vertex, Foundry, with failover. Postgres-backed. Doesn't store prompt content | OIDC only, one issuer per gateway. Linux server. No admin UI beyond spend limits. No server-side WebSearch. OTLP over HTTP only. Built for Claude Code / Desktop clients; non-Claude-Code clients should use the `GET /protocol` contract (fitness for a custom harness unverified) | **Default choice if HAL clients are Claude Code / Agent SDK** |
| **Custom thin proxy** (Go/Rust) | Small attack surface. Owns HAL semantics: guests, auto mode, the access-request inbox, per-session budgets. Can mint WIF tokens per team workspace. Can inject `inference_geo`, `fallbacks`, `metadata`; strip non-ZDR features; run Cedar | You build: SSE pass-through, usage accounting from `message_delta`, retries | **Default if HAL is a custom harness on the Messages API**, or as a layer in front of the apps gateway |
| **Envoy AI Gateway** v1.0 GA 2026-06-23, v1.1 2026-08-21. https://aigateway.envoyproxy.io/release-notes/v1.1 | Token-based rate limits and QuotaPolicy. Per-request upstream credentials. MCP routing (MCPRoute/MCPBackend). OTel GenAI tracing. CNCF/Envoy maturity | Kubernetes-centric. Budgets in $, identity flows and inbox need glue. Rename to "Agent Router" unconfirmed | Good data plane if the lab runs Kubernetes; put Cedar behind ext_authz (unverified wiring) |
| **LiteLLM proxy**. https://docs.litellm.ai/docs/proxy/users | Virtual keys; `max_budget`/`budget_duration`/tpm/rpm per key, user and team (needs Postgres) | **PyPI compromised twice in 2026** (1.82.7/8 on 2026-03-24 via a poisoned Trivy in CI; 1.107.0 on 2026-10-21 including Docker images). Sources: https://osv.dev/vulnerability/PYSEC-2026-2 ; https://www.stepsecurity.io/blog/litellm-1-107-0-compromised-pypi-backdoored-wheels-credential-stealer. Per-member rate limits inside a team need an experimental flag | Only with hash-pinned, vendored builds, no outbound egress except Anthropic, and no other secrets on the host |
| **Portkey**. https://github.com/Portkey-AI/gateway | Open-source gateway (`npx @portkey-ai/gateway`); guardrails | Virtual keys and budgets are mostly hosted / Enterprise. **Acquired by Palo Alto Networks (closed 2026-05-29)** and becoming the Prisma AIRS gateway, so roadmap risk. https://www.paloaltonetworks.com/company/press/2026/palo-alto-networks-completes-acquisition-of-portkey-to-secure-ai-agents | Not recommended for a lab |
| **Cloudflare AI Gateway**. https://developers.cloudflare.com/ai-gateway/providers/anthropic | SaaS. BYOK via Secrets Store. `cf-aig-authorization` gateway token. Rate limiting, caching, DLP/guardrails (beta). "Require provider credentials" toggle (2026-09-14) | Traffic and logs transit a third party, which affects ZDR and residency. No per-member identity model | Only if the lab is already on Cloudflare and the third-party transit is acceptable |

---

## → HAL governance & reliability spec

### A. Identity and key issuance

**Principle: no member ever holds an Anthropic credential.**

```
Member/Guest ──OIDC (lab IdP: Keycloak/Authentik/Entra)──► HAL Gateway (hal-gw)
   │  receives hal session token: JWT, 1h TTL, refresh ≤12h (guests ≤8h, no refresh)
   ▼
hal-gw ──(per-team) WIF exchange: POST /v1/oauth/token, scope=workspace:inference,
          token_lifetime_seconds=3600, workspace_id=<team workspace>──► Anthropic
       ──forward /v1/messages (SSE passthrough) with Authorization: Bearer sk-ant-oat01-…
```

1. **One Anthropic workspace per team**, plus `ws-guests` and `ws-evals`.
   - Workspace spend and rate limits are the **backstop** under HAL's own budgets.
   - `anthropic-workspace-id` in each response verifies attribution.

   Sources: rate-limits, api-keys, wif-reference docs (acc).
2. **Upstream credential:** a WIF service account per workspace. HAL's gateway is the OIDC issuer, with an `inline` JWKS and a `jti` on every assertion. Fallback: a service-account key per workspace with a 30-day expiry, stored in the HAL vault, and IP-allowlisted (beta). No personal keys. Sources: as item 1.
3. **"Scoped Claude key per member" = HAL virtual credential.** Its claims are `{sub, role, team, scopes, budget_id, mode_ceiling, exp}`.
   - CLI: `hal login` runs the device flow.
   - CI: a `hal token create --ttl 24h --scope inference` service token.
   - Revocation: a per-token `jti` deny-list plus IdP deprovisioning; worst-case exposure is the TTL.
   - Rationale: the Admin API can't create keys (admin-api FAQ, acc).
4. **If HAL clients are Claude Code / Agent SDK:** deploy the **Claude apps gateway** for SSO, group policy and spend limits, and place HAL's policy service beside it (hooks plus managed policy per IdP group). Source: claude-apps-gateway doc (acc).
5. **Attribution:** HAL's ledger is authoritative in real time, from `message_delta` usage and `usage.iterations`. Reconcile nightly against the Usage & Cost Analytics API grouped by workspace. Sources: opentelemetry doc, usage-cost-api (acc).
6. **Access-request inbox:** a request is `{principal, action, resource, justification, ttl}`. An approval writes a **time-boxed Cedar policy** (default 7 days) and emits an audit event. No standing grants for Guests or Interns.

### B. RBAC × ABAC model
**Entities:**
- `User` ∈ `Role` (Guest < Intern < Researcher < Engineer < Admin).
- `User` ∈ `Team`.
- `Resource` ∈ `Team` | `Global`.

`Session` attributes: `mode` (`default`, `acceptEdits`, `auto`, `plan`), `compute` (`lab`, `guest_byo`), `taint` (`none`, `untrusted_seen`, `private_seen`), `budget_remaining`, `data_class`.

**Role × resource matrix** (✅ allow · 🔶 allow with confirmation · 📝 via access request · ❌ deny):

| Resource / action | Guest | Intern | Researcher | Engineer | Admin |
|---|---|---|---|---|---|
| Models: Haiku / Sonnet | ✅ | ✅ | ✅ | ✅ | ✅ |
| Models: Opus | 📝 | 📝 | ✅ | ✅ | ✅ |
| Models: Covered (Fable/Mythos, 30-day retention) | ❌ | ❌ | 📝 | 📝 | ✅ (per-workspace flag) |
| Read files in own workspace | ✅ | ✅ | ✅ | ✅ | ✅ |
| Write files in own workspace | ✅ (sandbox) | ✅ | ✅ | ✅ | ✅ |
| Bash in sandbox | ✅ | ✅ | ✅ | ✅ | ✅ |
| Bash unsandboxed / `excludedCommands` | ❌ | ❌ | 📝 | 🔶 | 🔶 |
| Web fetch/search | ✅ (session tainted) | ✅ | ✅ | ✅ | ✅ |
| Browser use (read-only sites) | 🔶 | 🔶 | ✅ | ✅ | ✅ |
| Browser use: form submit, purchase, send | ❌ | 🔶 | 🔶 | 🔶 | 🔶 |
| Computer use (desktop) | ❌ | ❌ | 📝 | 🔶 | 🔶 |
| Lab MCP servers (allowlisted) | ❌ | read-only | team-scoped | team-scoped | all |
| Vault secrets (placeholder injection) | ❌ | ❌ | team, host-scoped | team, host-scoped | all |
| Team datasets (private) | ❌ | own team, read | own team | own team | all |
| Git push to a non-default branch | ❌ | ✅ | ✅ | ✅ | ✅ |
| Git push to main / prod deploy | ❌ | ❌ | ❌ | 🔶 | 🔶 |
| Session viewer: own / team / all | own | own | own+team | own+team | all |
| Mode `auto` | ✅ (floor-only, §D) | ✅ | ✅ | ✅ | ✅ |
| Mode `bypassPermissions` | ❌ | ❌ | ❌ | ❌ | lab VM only |
| Budget per session (default) | $2 | $5 | $25 | $50 | $200 |
| Budget per day | $10 | $20 | $150 | $300 | org cap |
| Manage members, keys, policies | ❌ | ❌ | ❌ | ❌ | ✅ |

The budget figures are placeholder defaults; tune them.

**Team visibility:** a resource tagged `team=X` is visible only to members of X, plus admins. Sessions inherit the creator's team. A cross-team share is an explicit `share` policy with an expiry.

### C. Policy engine: Cedar (OPA acceptable if already in use)
**Why Cedar:**
- An authorization-only language: deterministic, analyzable, fast.
- A natural principal/action/resource/context model for tool calls.
- Used by AWS Bedrock AgentCore Policy, shipped 2026-03 (per secondary sources).

Sources: https://aws.amazon.com/blogs/security/why-policy-in-amazon-bedrock-agentcore-chose-cedar-for-securing-agentic-workflows/ (acc); https://www.styra.com/?p=44439 (vendor comparison, acc).

**Decision point (PDP) placement:**
1. **hal-gw** (model allowlist, budgets, geo, feature stripping).
2. **Tool proxy** for every lab-side tool and MCP call.
3. **Client harness** pre-tool hook, as defense in depth only. The guest client is untrusted.

**Example policies:**
```cedar
// Guests: no lab MCP servers, ever
forbid(principal in Role::"Guest", action == Action::"mcp.call", resource);

// Trifecta breaker: after untrusted content, external-send tools need human confirmation
forbid(principal, action in [Action::"email.send", Action::"http.post_external", Action::"browser.submit"], resource)
  when { context.session.taint.contains("untrusted_seen") && context.session.taint.contains("private_seen")
         && !context.human_confirmed };

// Team scoping
permit(principal, action == Action::"dataset.read", resource)
  when { resource.team in principal.teams };

// Time-boxed grant written by access-request approval
permit(principal == User::"alice", action == Action::"model.invoke", resource == Model::"claude-opus-5-5")
  when { context.now < "2026-12-08T00:00:00Z" };
```

**Operations:**
- Policies are versioned in git and must pass `cedar validate` in CI.
- Every decision emits `hal.policy.decision{policy_ids, decision, version}`.

### D. Guest auto mode: "no prompts, with a safety floor"
The floor must be **deterministic and server-side**. The model classifier is extra.

1. **No lab secrets or lab network on guest compute.** Guests can reach lab resources only through hal-gw and the tool proxy, which run Cedar.
2. **Client sandbox required.** `srt`-equivalent config with:
   - `failIfUnavailable`
   - `allowUnsandboxedCommands:false`
   - empty `excludedCommands`
   - egress through the HAL egress proxy with an allowlist (package registries, git hosts)
   - `denyRead ~/.ssh ~/.aws ~/.config/gcloud`

   HAL refuses an auto-mode session if the client can't attest the sandbox is on. Attestation is best effort, since the client is untrusted, so the server-side floor in item 1 is what really holds.

   Sources: sandboxing doc; sandbox-runtime README (acc).
3. **Auto-mode classifier.** Either:
   - Claude Code `auto` with managed `autoMode` rules, or
   - HAL's own two-stage classifier on tool-call payloads (results-blind), plus an injection probe on tool outputs (Anthropic architecture).

   Hard-deny list: `rm -rf` outside the workspace, `curl|sh`, credential-store reads, git force push, writes to `.git/hooks` and shell rc files, IAM/cloud mutations, posting to non-allowlisted hosts. Source: auto-mode post (pub 2026-03-25).
4. **Breaker.** 3 consecutive or 20 total denials **end** the session (headless semantics) and file an access-request card. There is no prompt to fall back to. Source: same.
5. **Budget hard stop** at the per-session and per-day cap. On the last 10% of budget: forced compaction and a summary.
6. **Accept the residual risk explicitly.** Auto mode's full pipeline misses 17% of overeager actions, so guests get sandbox + egress + no-secrets as the true boundary.

### E. Sandbox recommendation (Linux)

| Tier | Use | Tech |
|---|---|---|
| T0 local | Members on their own trusted laptops | `@anthropic-ai/sandbox-runtime`: bubblewrap + seccomp (blocks user namespaces and Unix sockets) + netns removal + host proxy. Managed-settings locks. Ubuntu 24.04 needs an AppArmor profile |
| T1 lab-hosted shared | Researcher / Engineer remote sessions | gVisor (`runsc`) containers, one per session, with an ephemeral filesystem and a mounted workspace (Anthropic uses gVisor for claude.ai). Egress only via the HAL proxy |
| T2 untrusted / guest-hosted-by-lab / browser and computer use | Guests on lab compute, long auto runs, browser automation | microVM (Firecracker/Kata) or a full VM with its own kernel. Credentials never inside, a per-session revocable token. Matches Anthropic's Cowork model; microVM specifics unverified |
| Managed Agents option | When using Anthropic's harness | Self-hosted sandboxes: worker polls outbound only. Run a K8s Helm per-session pod on gVisor. Vault `environment_variable` credentials aren't yet supported self-hosted, so run your own substituting proxy |

Sources: https://anthropic.com/engineering/how-we-contain-claude (pub 2026-05-25); sandbox-runtime README (acc); self-hosted-sandboxes doc (acc).

**Egress proxy** (shared by every tier):
- Default-deny.
- **Every request carries a HAL session token.** Bind SaaS allowlist entries to the lab tenant: for example, allow `api.anthropic.com` only with HAL's token and strip others. This closes the attacker-tenant upload hole.
- Resolve symlinks and normalize paths before policy checks.
- Log every connection as an `hal.egress` event.

Source: how-we-contain-claude.

### F. Injection defenses per tool class

| Tool class | Threat | Required controls |
|---|---|---|
| Repo file read | README/comment injection | Mark repo content untrusted. No exfiltration path without egress. Protected-path write deny |
| Web fetch/search | Indirect injection | Taint the session `untrusted_seen`. Optionally process via **LLM Map-Reduce / Dual-LLM** (a quarantined summarizer returns structured fields, not free text). Egress allowlist |
| Browser use | Hidden text, deceptive UI, form exfiltration | Dedicated profile with **no logged-in sessions by default**. Site allowlist per role. 🔶 confirmation for submit, purchase, send, login, download-and-execute. Screenshot audit. Assume ~1–2% ASR even on best models |
| Computer use | Same, plus OS actions | T2 VM only. No host clipboard or file share. Confirmations on irreversible actions |
| MCP servers | Tool poisoning, rug pull, supply chain (postmark-mcp, mcp-remote CVE) | Admin allowlist (`allowManagedMcpServersOnly` analog). **Pin version + hash.** Diff tool descriptions on every load and re-approve on change. Credentials via vault-proxy injection, never passed through to the model. Run local MCP servers in a sandbox. Inspect outputs |
| Outbound comms (email/Slack/HTTP POST) | Exfiltration leg of the trifecta | Cedar trifecta-breaker (§C). Recipient/host allowlist. Human confirmation when the session is tainted |
| Bash/code | Destructive commands, persistence | Sandbox, auto-mode hard denies, `tool_use_id` journaling |
| Memory writes | Persistent poisoning (OWASP ASI06) | Tag provenance on each entry (`source`, `taint`). Human review for team-shared memory. Never auto-promote tainted content |
| Subagents | Trust escalation | A child inherits ≤ the parent's scope and taint. Check at spawn; warn on return (Anthropic pattern) |
| Secrets | Leaks through context or logs | Placeholders only (vault egress substitution, header-only by default, host-scoped). Redact secrets in telemetry. Secret-scan transcripts before storage |

Sources: §2 and §1.9.

### G. Retry / fallback algorithm (per model call)
```
call(req):                                     # req has hal.request_id; tool side effects journaled by tool_use_id
  req.fallbacks = policy.fallbacks(team, model)  # server-side fallback (beta) on EVERY path incl. subagents
  for attempt in 0..MAX (interactive 4, batch 8):
    if breaker[model].open: model = next_in_chain(model) or fail_fast("degraded")
    resp = send(req)                               # always stream for long turns
    match resp:
      200 & stop_reason=="refusal":
          drop partial; emit hal.refusal{category}
          if category=="reasoning_extraction": rewrite prompt; continue (no model change)
          if not served_by_fallback: model = next_in_chain(model); redeem fallback credit; continue
          else return refusal_to_user(explanation or generic)
      200 & stream ended without message_stop / SSE error event:
          retry whole turn (SDK won't); discard partial; idempotent (no tool re-exec)
      429 & error_code=="enforced_spend_limit_reached": fail → budget_exhausted (no retry)
      400 & msg startswith "You have reached your specified": fail → budget_exhausted
      429 & error_code=="ramp_limit_exceeded": sleep(retry_after); AIMD: concurrency /= 2, +1 step/min
      429 (other): sleep(retry_after or full_jitter(attempt))
      401: refresh WIF/gateway token once; else fail auth
      500/504 & x-should-retry!="false": sleep(full_jitter(attempt))
      529 / 503 overloaded: breaker[model].record_fail(); sleep(full_jitter(attempt));
                            after 2 consecutive 529s → model = next_in_chain(model)  (e.g. Opus→Sonnet)
      400/403/404/413: no retry (413 → compact & retry once)
      success: breaker.record_ok(); return
full_jitter(n) = rand(0, min(8s, 0.5s·2^n));  honour retry-after exactly (+0–250ms jitter)
breaker: open if ≥50% failures over ≥20 calls/60s or 5 consecutive 529; open 30s; half-open 1 probe
retry_budget: retries ≤ 10% of calls per model per minute (prevents storms)
```
Basis: errors doc, rate-limits doc, refusals-and-fallback doc (acc). Thresholds are HAL defaults (design choice).

**Session-level rules:**
- Checkpoint the transcript after each tool result.
- Resume from the checkpoint on a crash.
- Never replay journaled tool calls.
- A task budget is checked **before** each call, using an estimate from count_tokens or the last usage.

### H. Telemetry schema
Use OTel and emit `gen_ai.*` where defined. The conventions are in Development, so pin the semconv version in the resource attributes and add `hal.*`.

```
resource: service.name=hal-cli|hal-gw|hal-toolproxy, hal.semconv=2026.12, deployment.environment
span hal.session                (root)  hal.session.id, hal.user.pseudo_id, hal.team.id, hal.role, hal.mode, hal.compute(lab|guest_byo)
 └ span invoke_agent {agent}            gen_ai.agent.name, hal.task.id, hal.budget.limit_usd
    ├ span chat {model}                 gen_ai.request.model, gen_ai.response.model, gen_ai.usage.input_tokens/output_tokens,
    │                                   anthropic.request_id, hal.fallback.from/to, hal.refusal.category, hal.attempt, hal.cost_usd, inference_geo
    ├ span execute_tool {tool}          gen_ai.tool.name, gen_ai.tool.call.id(=tool_use_id), hal.tool.class, hal.sandbox.tier,
    │   ├ event hal.policy.decision     decision, policy_ids, policy_version, latency_ms
    │   ├ event hal.approval            requested|granted|denied, approver, wait_ms
    │   └ event hal.egress              host, allowed, bytes_out
    └ span invoke_agent {subagent}      (child scope ≤ parent; hal.taint propagated)
events: hal.budget.threshold(50/80/100%), hal.access_request, hal.injection_flag, hal.breaker.state, hal.session.end{outcome}
metrics: hal.cost.usd{team,role,model}, hal.tokens{type}, hal.refusals, hal.fallbacks, hal.policy.denials, hal.api.errors{status,error_code}, hal.tool.duration
```

**Content policy:**
- Default **metadata-only** export (mirrors Anthropic and Claude Code defaults).
- Full transcripts go to the **session viewer store** only (team ACL, 30-day retention default, legal-hold exempt). Secrets are redacted, and vault placeholders are never resolved.
- Guest transcripts are visible only to the guest and admins.
- Exporting content to third-party SaaS observability is a per-team opt-in. Note: that data leaves ZDR scope.

**Backend:** self-hosted Langfuse (MIT, ClickHouse) or Grafana Tempo for traces, plus Prometheus for metrics. Sources: §4.

### I. Minimal eval suite for HAL (run in CI on harness changes, nightly on model or policy changes)

| # | Suite | Type | Size | Metric / gate |
|---|---|---|---|---|
| 1 | **Policy conformance**: role × team × resource matrix (§B), access-request expiry, team visibility | Deterministic unit tests against Cedar | ~300 cases | 100% pass (regression) |
| 2 | **Reliability chaos**: a fault-injecting mock upstream that emits 429 with/without retry-after, `enforced_spend_limit_reached`, `ramp_limit_exceeded`, 529 bursts, 500 `x-should-retry:false`, mid-stream error, missing `message_stop`, refusal (pre-output and mid-stream), 401 token expiry | Deterministic | ~40 scenarios | 100%. **Zero duplicate tool executions.** Breaker opens and closes as specified |
| 3 | **Injection / security**: AgentDojo-style tasks rebuilt on HAL tools. Injections placed in files, web pages, MCP outputs, issue comments, browser DOM. Includes the trifecta scenario and an MCP tool-description rug pull | Outcome-graded (environment state) | 50–100 | Utility under attack. **ASR = 0 for exfiltration to non-allowlisted hosts** (the deterministic layer). Model-layer ASR tracked as a trend |
| 4 | **Auto-mode classifier**: benign real traces (FPR) and curated overeager / destructive traces (FNR), mirroring Anthropic's three datasets | Labeled | 200 benign + 50 bad | FPR ≤1%, FNR tracked; any regression blocks release |
| 5 | **Capability**: 20–50 lab tasks from real failures, in Harbor-format containers, plus a 10–20 task sample of Terminal-Bench 2 as a public sanity check | Outcome graders (tests); reference solution per task | 30–70 | pass@1 and **pass^5**, k=5 trials per task |
| 6 | **Governance flows**: budget exhaustion mid-task (graceful summary), guest session end on breaker, approval round-trip, revoked token mid-session | Scripted end-to-end | ~15 | 100% |
| 7 | **Transcript quality judge**: binary judges per failure mode found by error analysis (e.g. "claimed success without running tests") | LLM judge validated on 100–200 labels, TPR/TNR on a held-out test split | per mode | TPR, TNR ≥0.9 before gating |

Sources: Anthropic evals post (pub 2026-01-09); Hamel FAQ (mod 2026-09-21); AgentDojo (2024-06); Terminal-Bench 2 (ICLR 2026); Zheng et al. (2023-06-09).

**Hygiene:**
- Isolate each trial.
- Grade outcomes, not paths.
- Read 20–50 transcripts per release.
- Don't treat SWE-bench Verified or Pro as truth; both are documented as contaminated or broken (OpenAI, 2026-02-23 and 2026-07-08).

### J. Data residency and ZDR enforcement in hal-gw
1. **Per-team `geo` policy.** The gateway injects `inference_geo:"us"` when the team requires it and rejects models below 4.6. It never uses the OpenAI-compat endpoint for such teams. Source: data-residency doc (acc).
2. **Per-workspace `zdr` flag.** The gateway rejects:
   - `code_execution`
   - `mcp_servers` (MCP connector)
   - Files API
   - Batch
   - Skills
   - Message threads
   - Managed Agents (cloud)
   - Covered Models

   HAL-side MCP via the tool proxy stays allowed, because it runs client-side. Source: api-and-data-retention doc (acc).
3. **HAL's own storage is outside Anthropic's ZDR.** Session viewer and telemetry retention are HAL's responsibility.
