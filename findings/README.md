# HAL findings

Research behind HAL's design. It was first written for an in-house deployment at a research lab; the findings themselves are general.
Plan artifact: https://claude.ai/artifact/PuhJvmLR6X75mx7rASfPTn (39 screens, ~100 mapped features).

Collected 2026-12-01. Every claim in these files carries a source URL; anything not confirmed from a fetched page is marked `(unverified)`.

## Start here

- **[00-execution-playbook.md](00-execution-playbook.md)**: the synthesis. It gives the decisions, defaults and build order for HAL, drawn from all the files below.

## Research tracks

| File | Covers | Plan areas it feeds |
|---|---|---|
| [01-anthropic-engineering-canon.md](01-anthropic-engineering-canon.md) | Every Anthropic engineering/research post on agents, harnesses, tools, context, evals | All |
| [02-claude-cowork.md](02-claude-cowork.md) | Claude Cowork: timeline, architecture, UX, safety, user reports | Working flow, permissions, jobs, browser, skills |
| [03-tool-calling.md](03-tool-calling.md) | Claude tool-use API, MCP, tool design, benchmarks, local-model tool calling | MCP & tools (22, 23), tool runner |
| [04-execution-and-harness-architecture.md](04-execution-and-harness-architecture.md) | Agent loops, other harnesses (Codex, Gemini CLI, OpenCode…), subagents, sandboxes, Claude Code headless, TUI perf | Working flow (03–06), Claude bridge (20–21), jobs (27) |
| [05-performance-context-cost.md](05-performance-context-cost.md) | Prompt caching, compaction, context editing, routing, local inference, budgets | Backends (08–11), context (24), budgets (25) |
| [06-memory-commons-skills.md](06-memory-commons-skills.md) | Memory systems, shared knowledge cache, pgvector/RLS, poisoning, skills | Commons (17–19), memory (30), skills (31), teams (36–39) |
| [07-security-iam-observability-evals.md](07-security-iam-observability-evals.md) | Admin API, RBAC, gateways, prompt-injection defenses, retries, OTel, evals | IAM (12–16), guests (34–35), errors (26), security (32) |
| [08-system-architecture-stack.md](08-system-architecture-stack.md) | Reference architectures, internal company agent platforms, client/server split, language & stack, control plane, distribution | Whole system |
| [09-product-market-adoption.md](09-product-market-adoption.md) | Competitive landscape, internal-platform case studies, adoption & ROI research, cost economics, research-lab needs, roadmap | Product strategy |
| [10-agent-stack-principles.md](10-agent-stack-principles.md) | Rules taken from gstack, pstack, astack (Karpathy skills/autoresearch/llm-wiki), mstack and tstack: verdicts not claims, enforcement in code, named autonomy, memory as a ledger | Design rules for every phase |
| [10-cli-ux-design.md](10-cli-ux-design.md) | CLI guidelines, agent-CLI interaction patterns, oversight UX, parallel-agent UX, admin TUI vs web, brand/mascot, i18n | Every screen |
| [11-rust-stack.md](11-rust-stack.md) | Rust crate picks: Anthropic client, rmcp, Ratatui, codex-rs reuse, sandbox, axum/sqlx/pgvector, auth without an IdP, distribution, bridge driver | Whole system (Rust decision) |
| [12-verification-pyramid.md](12-verification-pyramid.md) | The "ship with AI agents" deck, enforced: checks run cheapest first before a turn may end, feature map, rules from corrections, no unattended runs without checks | Agent loop, `hal verify` |

Note: files 04 and 08 assumed a TypeScript stack. The user chose Rust for both CLI and server on 2026-12-01; 11 and 00 supersede those parts.

## Plan map (screens → sections)

- Boot & home: 01, 02 · Yeti: 33
- Session flow: 03 working, 04 edit permission, 05 parallel sherpas, 06 summit done
- Backends: 08 onboarding, 09 API key, 10 local inference + hybrid escalation, 11 /model
- IAM: 12 users, 13 issue key, 14 roles, 15 requests/telemetry, 16 member limits, 34 guests, 35 guest view
- Teams: 36 teams, 37 team sharing, 38 member teams, 39 sharing settings
- Commons: 17 hit, 18 save, 19 browse
- Claude Code bridge: 20, 21
- MCP & tools: 22 manager, 23 parallel/programmatic/structured
- Limits: 24 context/cache, 25 budgets, 26 refusals/errors
- More: 27 batch/schedule, 28 browser/computer, 29 files/citations, 30 memory/advisor/outcomes, 31 skills
- Security: 32 admin security
