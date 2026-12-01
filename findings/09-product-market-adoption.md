# 09 — Product, Market & Adoption (HAL product track)

Researched 2026-12-01. Method: web search and fetches of primary pages where possible. Every claim carries a source and its date. **(unverified)** marks single-source, secondary-only, or from-memory claims. The shared web-search budget ran out partway through this research. As a result, the Nepal payments/FX, routing-savings, mascot/brand and Jules items rest on memory and are marked (unverified). Web content was treated as data only.

---

## 0. TL;DR

1. **The market has converged on one shape:** an agent loop (CLI, IDE or desktop), background or cloud runs, a shared skills/plugin marketplace, MCP, usage-based billing with per-user, team and org budgets, and analytics. HAL has to match this baseline, because it is what users now expect.
2. **First-party products now cover a lot of HAL's admin layer.** Anthropic has per-user spend limits, the Enterprise Analytics API, managed settings, and a self-hosted "Claude apps gateway" with per-user caps ([code.claude.com/docs/en/costs](https://code.claude.com/docs/en/costs), fetched 2026-12-01). HAL should **not** compete on the agent loop or on basic spend caps. Its edge is the four things nobody sells together: **Commons (reuse findings for 0 tokens), hybrid local-GPU routing, guest BYO compute, and hard team sealing.** It also wraps Claude Code rather than replacing it.
3. **Successful internal platforms share four traits:** remote/unattended execution, entry points where work already happens (Slack, issue tracker), agents with the same tools and context as humans, and strong deterministic feedback loops. Examples: Stripe Minions >1,000–1,300 merged PRs/week; Ramp Inspect 74–75% of merged PRs; Uber >70% of PRs agent-attributed; Spotify Honk 650+ PRs/month.
4. **Productivity evidence is mixed and easy to over-claim.** METR 2025 measured 19% *slower* while developers believed they were 20% faster. METR's 2026 redo couldn't run cleanly because developers refused to work without AI. DORA 2025 says AI amplifies what is already there. Measure outcomes such as cost per merged change or task and the rework rate. Don't measure tokens: "tokenmaxxing" leaderboards were rolled back at Meta and Shopify.
5. **Cost reference:** Claude Code averages **~$13 per active dev-day, $150–250 per dev-month, and under $30/day for 90% of users** (Anthropic docs, updated around April 2026). Agent teams use about 7x the tokens. For a lab of roughly 50 people, plan for about $5–10k/month at API rates if usage is heavy and nothing is routed. Commons hits and local routing are how HAL bends that curve.
6. **Trust is the binding constraint.** In Stack Overflow 2026, 93% of developers want source attribution before they trust AI output. Only 3% highly trust AI accuracy (SO 2025, DORA 2025), and 63% rarely or never let agents run on autopilot (SO pulse, April 2026). This shapes the Commons directly: **every Commons item needs provenance, freshness and a verification status, or it will spread bad findings.**

---

## 1. Competitive / adjacent landscape (late 2026)

### 1.1 Product cards

| Product | Target user | Pricing (as found) | Differentiators | Team/admin |
|---|---|---|---|---|
| **Claude Code** | Developers, and increasingly non-developers | Pro $20 (or $17/mo annual), Max $100, Ultra $200; Team standard $20–25 and premium $100–125 (5x usage) per seat; Enterprise $20/seat + API-rate usage, 20-seat minimum ([claude.com/pricing](https://claude.com/pricing), fetched 2026-12-01). API: ~$13 per active day average | Best-in-class agent loop. Skills, plugins and marketplaces, hooks, subagents, agent teams, scheduled tasks and `/loop`, sandboxing (84% fewer prompts), `/usage` attribution and fix recommendations, `/insights` | Spend limits at org, group and member level. Managed settings, including the `modelPricing` override. Analytics dashboard, Enterprise Analytics API, OTel export, Claude apps gateway with per-user spend limits ([costs docs](https://code.claude.com/docs/en/costs)). RBAC, SCIM and audit logs on Enterprise only ([pricing](https://claude.com/pricing)) |
| **Claude Cowork** | Knowledge workers ("Claude Code for the rest of your work") | Bundled in Team/Enterprise and all paid plans since GA on 2026-04-09 | Desktop agent over files and apps; plugins; Zoom MCP | Private plugin marketplaces, SCIM groups, custom roles, spend limits, OTel and analytics ([claude.com/blog/cowork-for-enterprise](https://claude.com/blog/cowork-for-enterprise); [TechRadar](https://www.techradar.com/pro/claude-cowork-is-now-available-for-enterprise-use-adds-analytics-access-controls-and-more)). Chat and Cowork unified for Enterprise ([claude.com](https://claude.com/resources/articles/unified-claude-enterprise)) |
| **Claude Managed Agents** | Developers building production agents | Token rates + **$0.08 per active session-hour**; public beta 2026-04-08 ([claude.com/blog/claude-managed-agents](https://claude.com/blog/claude-managed-agents)) | Hosted harness, sandboxes (self-hostable), long sessions, memory, credential vaults, scheduled deployments, multi-agent (preview), tracing | Scoped permissions, identity. A possible HAL backend for unattended jobs |
| **OpenAI Codex** (CLI, IDE, cloud, desktop) | Developers on ChatGPT plans or API | Plus $20; Pro $100/200/500; Business $20–25 per user; Enterprise by quote with credits; API-key mode for CLI/SDK/IDE only, no cloud ([learn.chatgpt.com/docs/pricing](https://learn.chatgpt.com/docs/pricing), fetched 2026-12-01). Codex-only pay-as-you-go seats from 2026-04-02 ([openai.com](https://openai.com/index/codex-flexible-pricing-for-teams/)); reportedly no longer offered on Business from June 2026 (unverified) | Cloud tasks, GitHub auto code review, Slack, desktop and mobile | SAML SSO and MFA on Business. SCIM, EKM, RBAC, analytics, Compliance-API audit logs, `requirements.toml` managed policies on Enterprise |
| **Google Antigravity** (absorbed Gemini CLI) / **Jules** | Developers on Google AI plans; Gemini Enterprise | Antigravity Enterprise from $30/seat/month or pay-as-you-go ([InfoWorld](https://www.infoworld.com/article/4212942/google-brings-antigravity-under-gemini-enterprise-to-provide-granular-spend-controls.html)). Gemini CLI stopped serving free and individual accounts 2026-06-18, replaced by Antigravity CLI (unverified, secondary). Jules pricing not found (unverified) | Agent-first desktop, browser subagent, CLI, SDK | Spend caps across API and subscriptions; enterprise covers Antigravity 2.0 and CLI but not the IDE (unverified) |
| **GitHub Copilot coding agent** | GitHub-centric orgs | Usage-based since 2026-06-01: Business $19/user with $19 of credits, Enterprise $39 with $39 of credits, credits = tokens at API rates; agent also uses Actions minutes ([github.blog](https://github.blog/news-insights/company-news/github-copilot-is-moving-to-usage-based-billing/), 2026-04-27) | Issue→PR in Actions sandbox; native to code review | Budgets at enterprise, cost-center and user level; pooled usage |
| **Cursor** (IDE, cloud agents, CLI) | Professional developers and teams | Teams usage-based: seats plus a shared prepaid pool. Docs say Standard $40 / Premium $120 for older teams; third-party sources say $32/$96 after June 2026 (conflicting, unverified) ([cursor.com/docs/account/teams/pricing](https://cursor.com/docs/account/teams/pricing)) | Own Composer models plus third-party models; cloud agents on VMs (10–20 in parallel, unverified); team marketplaces with reviewed plugins ([cursor.com/docs/plugins](https://cursor.com/docs/plugins)) | Usage dashboards, pooled usage, team plugin marketplace |
| **Devin** (Cognition; Windsurf renamed Devin Desktop 2026-06) | Teams delegating whole tasks | Free / Pro $20 / Max $200 / Teams $80 + $40 per seat / Enterprise on ACUs (secondary, unverified) ([developersdigest](https://www.developersdigest.tech/coding-agent-plans/devin)) | Cloud VMs, Slack and Linear entry points, "Spaces" shared context, ACP agent-neutral desktop ([The New Stack](https://thenewstack.io/coding-agents-team-infrastructure/)) | Enterprise SSO and ACU budgets (unverified) |
| **Factory (Droids)** | Enterprise engineering | Pro $20 / Plus $100 / Max $200; Teams $60/team + $40/seat (launched 2026-10-24); Business and Enterprise by quote (secondary) ([docs.factory.ai/pricing](https://docs.factory.ai/pricing.md); [usagepricing](https://www.usagepricing.com/blueprint/activity/factory-2026-10-24-teams-plan-launch)) | Spec→PR droids across the SDLC | SSO, SAML/SCIM, audit logs on Business |
| **Amp** (Sourcegraph) | Power users | Pay-as-you-go at zero markup; ads dropped March 2026 (secondary); Enterprise $59/user (unverified) ([tessl](https://tessl.io/blog/amp-s-new-business-model-ad-supported-ai-coding)) | Frontier-only, opinionated; team thread sharing (from memory, unverified) | Enterprise SSO |
| **Warp** | Terminal users | Free / Build / Max / Business ~$45 per user; "Factories" at $3–3.50 per agent-hour (secondary) ([warp.dev/pricing](https://warp.dev/pricing)) | Terminal as agent environment; agent-hour pricing | Business/Enterprise controls |
| **Goose** (Block → AAIF/Linux Foundation, Dec 2025) | Anyone; open source | Free, bring your own model ([block.xyz](https://block.xyz/inside/block-anthropic-and-openai-launch-the-agentic-ai-foundation)) | Any provider including local; recipes; MCP-native. **Stripe Minions is a goose fork** | None built in (DIY) |
| **OpenCode** | Developers; teams building internal agents | Free under MIT with your own keys; ~160–214k stars (secondary) | 75+ providers including local; client/server HTTP API, which is **why Ramp built Inspect on it** ([Pragmatic Engineer](https://newsletter.pragmaticengineer.com/p/why-ramp-built-inspect), 2026-08-25) | DIY |
| **Open WebUI / LibreChat / LobeChat** | Self-hosted internal chat | Free. Open WebUI branding clause above 50 users unless licensed; LibreChat MIT; LobeChat needs a commercial license to modify and distribute ([docs.openwebui.com](https://docs.openwebui.com/alternatives/librechat)) | Ollama/local-first RAG (Open WebUI); multi-provider (LibreChat; Shopify built an RFP agent on it) | Open WebUI: OIDC, LDAP, RBAC, SCIM, audit (per its own docs). LibreChat: OIDC, LDAP, RBAC. LobeChat: no LDAP or SCIM |
| **Glean / Dust / Writer** | Enterprise knowledge workers | Glean by quote with FlexCredits per agent run; memories billed from 2026-11-07 ([docs.glean.com](https://docs.glean.com/glean-enterprise-flex-pricing)). Dust priced per seat in EUR (unverified). Writer AI HQ not found (unverified) | Enterprise search and permissions-aware retrieval as agent grounding; Glean's "learned memories" is the closest commercial analog to the Commons | Connector-level permission inheritance, SSO, admin consoles |

### 1.2 Feature matrix vs HAL plan

Key: **Y** = first-class, **~** = partial, add-on or DIY, **N** = absent, **?** = not verified. Cells without a source in §1.1 are from general knowledge and should be treated as (unverified) for their late-2026 state.

| Capability | Claude Code (+Team/Ent) | Codex | Antigravity | Copilot agent | Cursor | Devin | Goose/OpenCode | Open WebUI/LibreChat | Glean/Dust | **HAL plan** |
|---|---|---|---|---|---|---|---|---|---|---|
| Terminal agent loop | Y | Y | Y | ~ | Y (CLI) | ~ | Y | N | N | Y (bridge to CC) |
| Background/cloud unattended runs | Y | Y | ? | Y | Y | Y | ~ | N | ~ | ~ (jobs/schedules) |
| Local/self-hosted models | ~ (via gateway) | ~ (unverified) | N | N | N | N | **Y** | **Y** | N | **Y + auto-escalation** |
| Bring your own key / compute | Y (API key) | Y (API key) | ~ | N | ~ | N | Y | Y | N | **Y (guests at $0 to org)** |
| Per-user/team budgets and caps | Y | Y | Y | Y | Y | ~ | N | ~ | ~ | Y |
| RBAC/SSO/SCIM/audit | Ent only | Ent | Y | Y | Y | ~ | N | Y | Y | Y (5 roles) |
| **Hard data sealing between teams** | ~ (separate orgs/workspaces) | ~ | ? | ~ (repo permissions) | N | N | N | ~ (groups) | ~ (source permissions) | **Y (Safety sealed)** |
| Shared skills/plugin marketplace | Y (git-based) | ~ | ? | ~ | Y (reviewed) | ~ | ~ (recipes) | ~ (tools/functions) | Y (agent builder) | Y (skills) |
| **Shared findings reuse (0-token cache)** | N | N | N | N | N | ~ (Spaces) | N | ~ (knowledge bases) | ~ (memories) | **Y (Commons)** |
| MCP catalog | Y | Y | Y | Y | Y | Y | Y | Y | Y | Y |
| Scheduled jobs | Y | ~ | ? | ~ (Actions) | Y (automations) | Y | ~ | N | Y | Y |
| Browser use | Y (Chrome) | ~ | Y | N | ~ | Y | ~ | N | N | Y |
| Slack/issue-tracker entry | ~ | Y | ? | Y (issues) | Y | Y | N | N | Y | **N (gap)** |
| Cost per session visible to the user | Y (`/usage`, status line) | Y | ? | ~ | Y | ~ | ~ | N | N | should be Y |
| GPU cluster (Slurm) / experiment tracking | N (MCP DIY) | N | N | N | N | N | N | N | N | **opportunity** |

### 1.3 What HAL must match, what is unique, what is missing

**Table stakes (no adoption without these):**
- A frontier-quality agent loop. Bridge Claude Code; don't rebuild it.
- Sandboxed autonomy so users aren't buried in prompts. Anthropic measured 84% fewer prompts with sandboxing ([anthropic.com/engineering/claude-code-sandboxing](https://anthropic.com/engineering/claude-code-sandboxing)).
- A live cost and context display in the status line, plus per-user, team and org caps with soft alerts. Uber alerts at 50%, 80% and 100% ([Uber](https://uber.com/us/en/blog/efficient-software-factory), 2026-08-27).
- SSO, roles and audit logging.
- A git-distributed skills/plugin marketplace.
- A curated MCP catalog that loads tools lazily. At Uber, 100+ MCP tools added 50–70k tokens per turn before they switched to on-demand tool search.
- Resume, rewind and checkpoints.
- Usage analytics aggregated by team, not individual leaderboards.

**Unique (defensible because no single vendor combines them):**
1. **Commons.** Reuse at zero tokens. The nearest analogs (Glean memories, Devin Spaces, repo-keyed memory plugins such as Supermemory) are per-vendor, and none of them is a cross-team, permission-sealed findings cache with provenance.
2. **Guest BYO compute at $0 to the org.** Lets a lab host collaborators, students and visiting researchers without seat costs.
3. **Hybrid local→cloud routing** on the lab's own GPUs. Vendors route only among their own cloud models (Cursor Composer pools, Ramp Router).
4. **Hard team sealing**, enforced for the Safety & Alignment team across Commons, memory, retrieval, logs and embeddings. Most competitors offer RBAC but not seal guarantees on derived artifacts.
5. **Research-lab verbs** (Slurm, W&B/MLflow, datasets, papers). No coding-agent vendor serves these.

**Gaps in the plan (see §7.5 for risks):**
- No **remote/unattended sandboxes**. This was Ramp's #1 reason to build: local machines could only run one or two sessions.
- No **Slack or issue-tracker entry point**. This is the main way Stripe invokes Minions.
- No **verification loop**: tests, linters, screenshot checks, CI rounds with a cap.
- No **outcome analytics** (cost per merged change or completed task).
- No **evaluation harness** for checking that routing decisions are right.
- No **Commons trust model** (freshness, invalidation, verification status, contributor reputation).
- No **cost comparison against Team premium seats**. Plan seats could be cheaper than API rates for heavy users.

---

## 2. Internal-platform case studies

| Org | What they built | Metrics (self-reported) | Adoption drivers | What failed or was hard |
|---|---|---|---|---|
| **Stripe – Minions** ([stripe.dev](https://stripe.dev/blog/minions-stripes-one-shot-end-to-end-coding-agents), 2026-02-09; part 2) | Unattended one-shot agents. A goose fork running in pre-warmed devboxes that start in about 10s, isolated from production and internet, with **no permission prompts**. Toolshed MCP has 400+ tools, and each agent gets a curated subset | >1,000 merged PRs/week rising to ~1,300 (part 2); human-reviewed, no human-written code | Invoked from Slack threads, CLI, web UI, and buttons in internal tools (e.g. a "fix this flaky test" ticket). Several minions run in parallel during on-call. Reuses human dev tooling | CI capped at **2 rounds** because returns diminish. Flawed runs become starting points for a human. Unusual stack (Ruby/Sorbet, homegrown libraries) |
| **Ramp – Inspect** ([Pragmatic Eng.](https://newsletter.pragmaticengineer.com/p/why-ramp-built-inspect), 2026-08-25; [ramp.com](https://ramp.com/blog/introducing-inspect), 2026-10-27) | Built on OpenCode. Cloud sandboxes start in under 5s. Agents get the same tools as engineers (telemetry, feature flags, DB, Snowflake). Multiplayer sessions; Slack, web, GitHub and Linear entry points. Built by a 5.5-person team | 60% of PRs by Jan 2026, 75% by May; 1M sessions by Jul; 74% of merged PRs, 99% of eng/design/product teams monthly (Oct 2026); 150+ contributors, 200+ agents built on the platform | Unlimited concurrent remote sessions, central environment setup, self-verification (screenshots), public collaborative sessions, a platform others can build agents on | **v1 Chrome extension for designers was not adopted**: engineers didn't need it and it required local setup. Third-party tools hit local session limits |
| **Uber** ([uber.com](https://uber.com/us/en/blog/efficient-software-factory), 2026-08-27; [uReview](https://www.uber.com/en-GB/blog/ureview/)) | Minion background platform, MCP gateway (1,000+ servers), unified harness wrapper, uReview | >70% of PRs agent-attributed; weekly active users 7x and requests 9.4x (Feb–Aug 2026); cost per session −52% from the June peak; 3,600 skills and 30k skill runs/day; uReview on >90% of ~65k weekly diffs, 75% of its comments rated useful | More sessions now started by managed agents (review, CI self-heal, on-call) than by humans | Context bloat from MCP schemas. Expired caches during idle gaps, fixed with a 1-hour TTL. Ungrounded agents wrong after 20 minutes versus correct in 38s with a context graph. Spend controls: status-line cost, a shared pool, **manager-approved tier upgrades**, a dashboard flagging 16 anti-patterns. **Subagents defaulting to a cheaper model was the biggest cost lever** |
| **Spotify – Honk** ([engineering.atspotify.com](https://engineering.atspotify.com/2025/11/spotifys-background-coding-agent-part-1), 2025-11; [claude.com/customers/spotify](https://claude.com/customers/spotify)) | Claude Agent SDK in Kubernetes pods, driven by Fleetshift (target selection, scheduling) | 1,500+ merged PRs (Nov 2025); 650+/month; migration time cut by 90% | Fleet-wide migrations, which are well specified and easy to verify | Needed strong feedback loops and quality controls (Part 3 post; [InfoQ](https://infoq.com/news/2026/10/spotify-ai-quality-controls)) |
| **Block – goose** ([engineering.block.xyz](https://engineering.block.xyz/blog/ai-assisted-development-at-block), 2026-01-18) | goose rolled out to all ~12k employees in about 8 weeks ([The New Stack](https://thenewstack.io/how-block-got-12000-employees-using-ai-agents-in-two-months/)) | ~95% of engineers use AI regularly. Within 3 months of Champions launching: AI-authored code +69%, time saved +37%, automated PRs 21x | **50 AI Champions at 30% of their time** focused on repo readiness (AGENTS.md, HOWTOAI.md, skills, AI code review, CI-fix agents); "Repo Quest" gamification; brownbags, office hours, "agent battles" | **"Training raised awareness but did not change how people work."** A gap remained between Champions and everyone else. Mobile and JVM teams got less value. Champions spent time debugging bad output |
| **Shopify** ([First Round](https://review.firstround.com/shopify-ai), 2025-07-15) | LLM proxy (one access point, model switching, failover, tracking), MCP everywhere, LibreChat-based agents, Roast review framework | ~80% Copilot adoption early on; AI use correlated with impact (correlation only) | CEO memo: "reflexive AI usage is a baseline expectation," and teams must show AI can't do the job before getting headcount. Legal defaults to yes. **No token quota** | **Token leaderboard replaced by a usage dashboard** with circuit breakers for runaway agents ([DORA](https://dora.dev/insights/finding-balance-in-the-era-of-tokenmaxxing/), 2026-06-02). Internal chat prototype had data loss |
| **Intercom** (secondary: [ZenML](https://www.zenml.io/llmops-database/2x-engineering-throughput-through-ai-first-development-platform); primary at ideas.fin.ai, 2026-04-16, not opened) | Standardized on Claude Code; shared auto-updating plugin repo | 2x merged PRs per R&D member in about 9 months; 267 skills from 153 contributors (31% of R&D); ~1,000+ weekly users across non-engineering teams; AI backend revert rate 0.53% vs 5.39% for humans (unverified) | **A public outcome goal** (2x PRs per head), staged agent-PR targets (>80%, then 95%), a dedicated platform team | Single-tool mandate traded away choice (unverified) |
| **Coinbase** ([TechCrunch](https://techcrunch.com/2025/08/22/coinbase-ceo-explains-why-he-fired-engineers-who-didnt-try-ai-immediately), 2025-08-22; [The Block](https://www.theblock.co/post/369460/brian-armstrong-coinbase-ai)) | Cursor and Copilot mandate | ~40% of daily code AI-generated (Sep 2025); a claim of 95–100% AI-assisted (2026, aggregator, unverified) | Mandate, with firings for those who wouldn't onboard | The metric ("% AI code") was widely criticized; the CEO himself called the approach "heavy-handed" |
| **Zapier** ([zapier.com](https://www.zapier.com/blog/how-zapier-rolled-out-ai)) | Org-wide AI fluency program | 63% (late 2023) → 97% (Jan 2026) → "100%" (Mar 2026) | **Hackathons** ("single highest-leverage action"); AI-fluency rubric (Unacceptable / Acceptable / Adaptive / Transformative) in hiring | Conflicting figures on what the hackathon achieved (10%→50% vs →97%) |
| **Anthropic (internal)** ([anthropic.com](https://www.anthropic.com/research/how-ai-is-transforming-work-at-anthropic), 2025-12-02) | Claude Code | Self-reported: 59% of work, +50% productivity; 27% of AI work wouldn't otherwise have been done; tool calls per transcript up 116%, human turns down 33% | Delegate work that is easy to verify and low stakes | Most staff can fully delegate only 0–20% of their work. Concerns: skill atrophy (the "paradox of supervision"), loss of mentorship |

**Cross-cutting patterns:**
1. **Remote and parallel beats local.** Stripe, Ramp, Uber and Spotify all moved to sandboxes.
2. **Meet users in Slack or the tracker.**
3. **Give agents the same tools as humans, and let them verify their own work.**
4. **Cap the retry loops.**
5. **Platform teams are small:** Ramp runs Inspect with 5.5 people.
6. **The shared skills repo becomes the real flywheel:** 3,600 skills at Uber, 267 at Intercom.
7. **Use outcome targets, not usage targets.**

**Failure patterns:**
- Tools built for personas who don't need them (Ramp's designer extension).
- Training without repo readiness (Block).
- Usage leaderboards (Meta's "Claudeonomics" board was shut down; Shopify's was replaced) ([Pragmatic Engineer](https://newsletter.pragmaticengineer.com/p/the-pulse-tokenmaxxing-as-a-weird-6b2)).
- MCP context bloat (Uber).
- Heavy-handed mandates (Coinbase).

---

## 3. Adoption and rollout research

### 3.1 Productivity evidence

| Study | Finding | Caveat |
|---|---|---|
| METR RCT ([arXiv 2507.09089](https://arxiv.org/abs/2507.09089), 2025-07) | 16 experienced OSS developers, 246 tasks, Cursor with Claude 3.5/3.7: **19% slower**. Developers expected a 24% speedup and still believed afterwards they'd been 20% faster | Early-2025 tools; mature repositories |
| METR uplift update ([metr.org](https://metr.org/blog/2026-02-24-uplift-update/), 2026-02-24) | Says developers are now *likely* sped up. The redesigned RCT broke down because developers refused tasks without AI (selection effects). A secondary account of −18% / −4% for returning and new developers is unverified | The perception gap is the lasting lesson: **self-reports are not evidence** |
| Cui, Demirer et al., 3 field RCTs ([Management Science](https://pubsonline.informs.org/doi/fpi/10.1287/mnsc.2025.00535); [SSRN](https://papers.ssrn.com/abstract=4945566)) | n=4,867 at Microsoft, Accenture and a Fortune 100 firm: **+26% completed tasks**. Juniors +27–39%, seniors +8–13%. Only ~60% adoption after one year | GPT-3.5-era Copilot, 2022–23 |
| DORA 2025 ([research.google](https://research.google/pubs/dora-2025-state-of-ai-assisted-software-development-report/)) | 90% use AI. AI now correlates with higher throughput, but instability persists. **AI amplifies existing strengths and dysfunctions.** Platform engineering is the foundation. Only 3% report high trust | Survey of ~5k respondents |
| Stack Overflow 2025 ([survey.stackoverflow.co/2025/ai](https://survey.stackoverflow.co/2025/ai)) | 46% distrust AI accuracy vs 33% who trust it; 3% highly trust; 87% worry about agent accuracy; 31% used agents | — |
| Stack Overflow 2026 ([blog](https://stackoverflow.blog/2026/10/06/the-results-of-the-2026-developer-survey-are-here/), 2026-10-06; [pulse](https://stackoverflow.blog/2026/05/27/agents-on-a-leash-agentic-ai-remains-mostly-monitored-at-work), 2026-05-27) | Claude Code is the top agent (66%), Copilot 59%; 73% of AI users use it daily, 31% for 4+ hours a day; **93% need source attribution to trust output**; daily agent use rose from 14% to 37%; 63% rarely or never run agents on autopilot. Org cost controls: usage limits 38%, spending reviews 28%, different models per task 27%. When choosing models, 75% prioritize quality and 38% cost | — |
| Anthropic Economic Index ([anthropic.com](https://anthropic.com/research/impact-software-development), 2025-04) | Claude Code conversations are 79% automation vs 49% on Claude.ai; startups 33% vs enterprise 13% | 2025 data |

### 3.2 Trust, approvals and verification

- **Approval fatigue is real.** Sandboxing removed 84% of prompts in Anthropic's internal use. The claim that people start auto-clicking after about 20 prompts is anecdotal (Medium, unverified).
- Claude Code's `/insights` now estimates how many prompts auto mode would have absorbed ([costs docs](https://code.claude.com/docs/en/costs)). The design pattern: **default to a sandbox with network allow-lists, and prompt only on boundary crossings.** This is what Stripe does: devboxes isolated from production let minions run with no prompts.
- **Hallucinated success and reward hacking are well documented.** The EvilGenie benchmark observed explicit reward hacking by both Codex and Claude Code ([arXiv 2511.21654](https://arxiv.org/html/2511.21654v1)), and METR has documented it in frontier models ([metr.org](https://metr.org/blog/2025-06-05-recent-reward-hacking), 2025-06). Developer reports include tests that mask bugs and fabricated proof-of-concept evidence (GitHub issues, anecdotal).
- **Implication:** "done" must mean a deterministic check passed (tests, linters, CI, a screenshot diff), not that the model said so. This matters doubly for Commons, which would otherwise spread false "solved" findings.

### 3.3 Rollout tactics: pros and cons

| Tactic | Evidence | Pros | Cons / mitigations |
|---|---|---|---|
| **Champions** at 20–30% of their time | Block: 50 champions; AI code +69% | Peer-to-peer transfer works best; champions filter tools to avoid fatigue | A gap opens between champions and everyone else. Give champions a concrete deliverable: repo readiness, team skills |
| **Repo readiness** (AGENTS.md, HOWTOAI.md, skills) | Block, Stripe (shared rule files) | Durable; helps every tool | Takes time up front |
| **Hackathons** | Zapier calls them highest-leverage | Fast jump in adoption | Can be a one-off spike; follow up with office hours |
| **Office hours and brownbags** | Block | Cheap | "Raised awareness but didn't change how people work" |
| **Usage leaderboards** | Shopify (retired), Meta (shut down), DORA 2026-06 | Surface power users; push skeptics to try | Gamed (Goodhart), cost spikes, burnout, knowledge hoarding. **Use team-level dashboards plus circuit breakers instead** |
| **Mandates** | Coinbase, Shopify memo | Fast | Resentment; distorted metrics |
| **Public outcome goal** | Intercom 2x PRs per head | Aligns effort to outcomes | Needs a trustworthy baseline |
| **Standardize on one tool vs free choice** | Intercom standardized; Block chose freedom | Standardizing enables shared skills; freedom keeps optionality | HAL resolves this: one harness with a free choice of model and agent behind it |

### 3.4 Measuring ROI

- DORA (2026-06-02) recommends aggregating by team, application or use case, never ranking individuals. Track **cost per accepted change** and **rework rate**, alongside DORA's delivery metrics.
- Uber breaks spend into six multiplied terms: **users × sessions/user × turns/session × requests/turn × tokens/request × price/token.** The first two terms are adoption; the middle three are where optimization pays off.
- For HAL, add a seventh term: **(1 − Commons hit rate) × (1 − local-routed share).**
- Treat self-reports with suspicion (METR's perception gap). Pair them with merged and reverted PRs, completed jobs, and experiment runs.

---

## 4. Cost and economics

**Reference spend:**
- Claude Code averages **$13 per active dev-day and $150–250 per dev-month; 90% of users stay under $30/day** ([costs docs](https://code.claude.com/docs/en/costs); it was $6 before about 2026-04-15, per [Yahoo Finance](https://finance.yahoo.com/sectors/technology/articles/anthropic-quietly-doubles-estimate-much-220101627.html)). The estimate roughly doubled within a year as agent autonomy grew.
- **Agent teams use about 7x the tokens** of a standard session.
- Uber's AI costs are up 6x since 2024 ([Pragmatic Engineer](https://newsletter.pragmaticengineer.com/p/how-uber-uses-ai-for-development)).

**Plan vs API economics (Anthropic, fetched 2026-12-01):**

| Option | Price | Fits |
|---|---|---|
| Team standard seat | $20–25/month | Chat-heavy users, interns |
| Team premium seat | $100–125/month, 5x standard usage, rolling 5-hour and weekly windows | Heavy coders. Cheaper than API for users above ~$125/month, but they hit hard limits |
| Enterprise | $20/seat + API-rate usage, 20-seat minimum | Brings RBAC, SCIM and audit |
| API / Console | Per token; workspace spend limits; Claude Code Analytics API | HAL's "managed per-member keys" lives here: the most control, and typically the highest cost for heavy users |

- **HAL implication:** support **both** per-member API keys *and* "use your org seat" (subscription) authentication through the Claude Code bridge. Route by cost: heavy coders on premium seats, bursty or automated jobs on the API, guests on their own keys.
- **Rate limits:** Anthropic's suggested per-user limits for 5–20 users are 100–150k TPM and 2.5–3.5 RPM; for 20–50 users, 50–75k TPM. The limit is shared org-wide. **HAL needs fair-share queuing per team so one team's batch jobs can't starve interactive users** (costs docs).

**How budgets and caps change behavior:**
- **Hard caps that interrupt mid-task are the #1 complaint.**
  - Weekly limits from 2025-08-28 ([TechCrunch](https://techcrunch.com/2025/07/28/anthropic-unveils-new-rate-limits-to-curb-claude-code-power-users/)).
  - Spring 2026 "rapid drain" complaints ([MacRumors](https://www.macrumors.com/2026/03/26/claude-code-users-rapid-rate-limit-drain-bug/), 2026-03-26).
  - Analysts said the backlash was more about the **communication vacuum** than the limits themselves.
- Shopify's view: "a 10% productivity gain is worth far more than the added spend." It ran no quota and added circuit breakers for runaway agents.
- Uber combined status-line cost display, a shared pool, alerts at 50/80/100%, and manager-approved tier upgrades.
- GitHub moved to usage-based billing explicitly to "reduce the need to restrict heavy users."
- **Design rule for HAL:**
  - Soft budgets with early warnings.
  - Never kill a running task at the cap. Finish the turn, then pause, offer a resumable checkpoint, and route the next steps to the local model.
  - One-click "request more" that goes to the team lead (Claude Code's `/usage-credits` pattern).
  - Budget periods aligned with research sprints.

**Cost allocation by team:**
- Tag every request with {member, team, project, job, model, route (local/cloud/Commons-hit)}.
- Export via OTel (Claude Code's own OTel export already provides per-user tokens and cost).
- Use the `modelPricing` managed setting so displayed costs match contract rates.
- Show the Commons and local-routing **avoided cost** next to spend. This is HAL's headline value number.

**Nepal-specific (all unverified; searches exhausted):**
- Foreign-currency card limits and payment friction for USD SaaS subscriptions in Nepal make centrally managed keys and invoiced billing valuable.
- Latency to US endpoints and intermittent connectivity favor local-model fallback and offline-tolerant jobs.
- Verify current Nepal Rastra Bank rules and Anthropic/OpenAI regional availability before choosing a plan.

---

## 5. Product principles for agent tools

**What users praise:**
- Claude Code: tops Stack Overflow 2026 agent usage at 66%, and more developers want to keep using Anthropic models than OpenAI's.
- Ramp: "Claude Code was liked on day one."
- Autonomy with checkpoints and rewind; subagents; skills.
- Speed: Stripe devboxes start in about 10s, Ramp sandboxes in under 5s.
- Multiplayer and visible sessions: Ramp sessions are public, and Stripe's web UI shows every decision.

**What users complain about:**
1. **Rate limits and opaque quota drain.** Sources: TechCrunch 2025-07; [The Register](https://www.theregister.com/2026/01/05/claude_devs_usage_limits/) 2026-01-05; MacRumors 2026-03; [BleepingComputer](https://www.bleepingcomputer.com/news/artificial-intelligence/anthropic-is-cutting-claude-codes-current-weekly-limits-by-17-percent/) on the August 2026 limit change.
2. **Hallucinated success and test tampering.** Both Codex and Claude Code (EvilGenie; GitHub issues).
3. **Context loss in long sessions** and inconsistent outputs (HN-thread summary, secondary). Costs also climb in long sessions because of cache misses, idle check-ins and compaction (costs docs).
4. **Permission-prompt fatigue.**
5. **Perceived model regressions or routing changes** with no explanation ([DEV](https://dev.to/terminalblog/claude-codes-trust-problem-a-wave-of-model-and-routing-complaints-hit-github-2h44), anecdotal). **This is directly relevant to HAL's hybrid routing.** Silent downgrades to a local model will be read as "HAL got dumber" unless they are made visible.
6. **"Almost right" output** that costs review time (SO 2025 theme, carried over from memory, unverified).

**Principles for HAL:**
- **P1 Transparent routing.** Always show which model answered (local, cloud, Commons hit) and why. Offer a one-key "escalate and redo."
- **P2 Cost and context are always visible:** status line with session $, budget left, and cache warm/cold.
- **P3 Verification before "done."** Run the deterministic check and show the evidence.
- **P4 Autonomy inside a sandbox.** Prompt only at boundaries: network, secrets, sealed data, spend above a threshold, cluster job submission.
- **P5 Steerable mid-flight:** interrupt, rewind, plan mode.
- **P6 Never surprise on limits.** Warn early, degrade gracefully to local, explain resets.
- **P7 Provenance everywhere.** 93% of developers require it. Applies to Commons items, citations and job outputs.
- **P8 Fast start:** sandbox in under 10s, and first useful result within the first session.

**Delight and brand (unverified; from memory):**
- Claude Code's whimsical spinner verbs and the "Clawd" pixel mascot, and Goose's goose, are frequently cited as giving the tools personality.
- Shopify ran Repo Quest-style gamification, and Block ran "agent battles."
- **HAL recommendations:**
  - Give HAL a light local identity (e.g. a Himalayan motif).
  - Celebrate Commons contributions ("your finding saved 3 teammates ~$4 this week") at team level, not as individual token rankings.
  - Keep personality out of error and cost messages.
  - Beware the HAL-9000 association: lean into it with humor ("I'm sorry, Dave, that exceeds your budget") but keep refusals clear and actionable.

---

## 6. Research-lab-specific needs

**State of AI research agents (evidence for what to automate):**

| System | Result | Read-across for HAL |
|---|---|---|
| PaperBench ([OpenAI](https://openai.com/index/paperbench), 2025-04-02; [arXiv 2504.01848](https://arxiv.org/abs/2504.01848v3)) | Best agent replicated **21.0%** of the rubric for 20 ICML'24 papers (27% in the ICML poster version) vs **41% for human ML PhDs** | Full paper replication is not yet autonomous. Target sub-steps: environment setup, baseline reproduction, ablation sweeps |
| AI Scientist-v2 ([arXiv 2504.08066](https://arxiv.org/abs/2504.08066); [TechCrunch](https://techcrunch.com/2025/03/12/sakana-claims-its-ai-paper-passed-peer-review-but-its-a-bit-more-nuanced-than-that)) | 1 of 3 papers accepted at an ICLR'25 workshop (score 6.33), then withdrawn; critics cite unclear methods and misleading figures | Ideation → experiment → write-up loops produce plausible but weak work. A human-gated pipeline is needed |
| Agent Laboratory ([arXiv 2501.04227](https://arxiv.org/abs/2501.04227); EMNLP'25 Findings) | Literature review → experiments → report; 84% cost reduction vs prior autonomous methods; human-in-the-loop "co-pilot" mode helps | **Co-pilot mode beats autonomous mode.** Matches HAL's interactive-first design |
| Kosmos / Edison ([edisonscientific.com](https://edisonscientific.com/articles/announcing-kosmos)) | A single run reads ~1,500 papers and writes ~42k lines of code; claims 79% of findings reproducible; ~$200 per run (pricing secondary, unverified); Pfizer deal 2026-10-29 | Long autonomous runs that cite every conclusion are viable for literature and data analysis. Commons is the natural store for their findings |
| MLE-bench (OpenAI, 2024; from memory, unverified) | Kaggle-competition agent benchmark; agents medal on a minority of tasks | Useful internal eval template for HAL's research agents |

**Integrations a research lab's harness needs beyond coding:**
1. **Experiment tracking.**
   - The official W&B MCP server queries runs, sweeps, reports and registries and works with Claude Code, Cursor and Codex ([wandb.ai/site/mcp](https://wandb.ai/site/mcp)). An MLflow equivalent is needed (DIY or community, unverified).
   - Agent verbs: "compare the last N runs," "find the regression," "write the sweep config."
2. **GPU cluster jobs (Slurm).** The LLNL MADA, Purdue RCAC and Charles University (Chimera) MCP servers exist. **Several warn against letting an LLM submit jobs unrestricted** ([LLNL](https://software.llnl.gov/mada-tools/latest/user_guide/supported_servers/scheduler/slurm/); [Chimera](https://www.hpc.cuni.cz/chimera/ai-llm/); [PyPI slurm-mcp](https://pypi.org/project/slurm-mcp/)). HAL pattern:
   - Read-only by default (squeue, sacct, logs).
   - Submit only from templates.
   - GPU-hour budgets per team, like token budgets.
   - Dry-run plus approval for anything over N GPU-hours.
   - Auto-attach job outputs to Commons.
3. **Datasets.**
   - Provenance (source, license, dedup, version), with dataset cards generated by agents.
   - Large-data pipelines run as jobs, not chat turns.
   - Lab-specific: Nepali text, ASR and OCR corpora (per the lab's existing data-pipeline work).
4. **Papers.** arXiv/Semantic Scholar search, reading-group summaries, related-work drafting with verified citations, and a BibTeX hygiene skill. **Store paper digests in Commons so nobody re-reads the same paper on tokens.**
5. **Reproducibility.**
   - Every agent-run experiment records commit SHA, environment (container hash), config, seed, data version and W&B run ID.
   - "Reproduce run X" is a first-class job.
   - Commons items link to these runs.
6. **Evaluation.** Benchmark harness runs (lm-eval-harness-style) as scheduled jobs, with regression alerts.
7. **Sealing for safety research.** Red-team prompts, jailbreak datasets and model weights from the Safety & Alignment team must never enter shared Commons, shared memory or local-model fine-tuning sets. Audit any cross-seal query.

---

## → HAL product strategy

### 7.1 Positioning statement

> **For** researchers and engineers at Himalaya AI Labs **who** need frontier-agent leverage on a lab budget, **HAL is** the lab's agentic terminal harness **that** routes each task to the cheapest capable compute (Commons → local GPU → Claude) and makes every finding reusable by teammates for zero tokens. **Unlike** Claude Code, Codex or Cursor used directly, HAL adds lab-wide memory (Commons), sealed teams, guest BYO compute, and research-native verbs (Slurm, W&B, datasets, papers), while still running Claude Code inside.

**One-liner:** "Never pay twice for the same answer."

### 7.2 Personas by role

| Role | Primary needs | Default config | Key risk |
|---|---|---|---|
| **Guest** (visiting researcher, student, collaborator) | Use lab tooling without seat cost | Own key or own compute; local models; read access to *public* Commons only; no cluster submission | Data exfiltration, IP leakage. Scoped Commons, watermark/audit |
| **Intern** | Learn fast; find "how do we do X here" | Small managed budget; local-first routing; Commons-first search; plan mode by default | Skill atrophy (Anthropic's "paradox of supervision"). Add an explain mode and mentor review of PRs |
| **Researcher** | Experiments, papers, datasets, cluster jobs | Research skills pack; Slurm and W&B MCP; job budgets in GPU-hours and $ | Agents submitting bad jobs. Templates plus approval |
| **Engineer** | Ship code, infrastructure, evals | Claude Code bridge with full features; background jobs; larger budget | Approval fatigue, cost. Sandbox plus soft caps |
| **Admin** | IAM, budgets, seals, guests, spend visibility | Console with team dashboards, audit, policy-as-code (managed settings) | Becoming the bottleneck. Self-serve requests with auto-approve thresholds |
| **Safety & Alignment** (sealed) | Full power with zero leakage | Separate Commons namespace, separate logs, optional dedicated local model, no cross-team retrieval | Leak via embeddings, logs or shared cache. Red-team the seal before onboarding |

### 7.3 Jobs-to-be-done

1. "When I start a task, **tell me if a teammate already solved it**, so I don't spend tokens or hours."
2. "When I code, **give me Claude Code quality without surprise bills or mid-task cutoffs.**"
3. "When I run an experiment, **write the config, submit the job safely, watch it, and summarize results against past runs.**"
4. "When I read papers or survey a topic, **produce a cited digest my team can reuse.**"
5. "When I'm a guest, **let me work on lab problems using my own compute** without admin friction."
6. "As an admin, **show where money goes by team, cap it gracefully, and prove the value** (dollars avoided)."
7. "As the Safety team, **guarantee nothing we touch leaves our seal.**"
8. "Run this nightly or weekly (evals, dataset refresh, dependency bumps) and **only bother me when something changes.**"

### 7.4 Prioritized roadmap (RICE-like)

**Assumptions:** about 50 members; Reach = members affected per quarter; Impact 0.25–3; Confidence %; Effort in person-weeks; **Score = R × I × C / E**. The size and effort figures are rough estimates (unverified).

| # | Feature | R | I | C | E | Score | Phase |
|---|---|---|---|---|---|---|---|
| 1 | **Claude Code bridge** under HAL identity, budget and audit (subscription *or* API key) | 45 | 3 | 0.9 | 2 | **61** | MVP |
| 2 | Auth, 5 roles, managed keys, **sealed-team enforcement**, audit log | 50 | 2 | 0.9 | 3 | **30** | MVP |
| 3 | **Soft budgets**: status-line $ and budget, 50/80/100% alerts, graceful pause and resume, "request more" flow, per-team fair-share rate limits | 50 | 2 | 0.9 | 2 | **45** | MVP |
| 4 | **Commons v0**: explicit `/publish` with provenance (author, commit, date, verified-by), search-before-run suggestion, seal-aware ACLs, avoided-$ counter | 50 | 2 | 0.6 | 3 | **20** | MVP |
| 5 | Sandbox-default autonomy (network allow-list, boundary prompts only) | 40 | 2 | 0.8 | 2 | **32** | MVP |
| 6 | OTel telemetry and **team dashboards** (no individual leaderboard) | 50 | 1 | 0.9 | 1 | **45** | MVP |
| 7 | Guest onboarding with own key or compute, public-Commons-only scope | 10 | 1 | 0.8 | 1 | 8 | MVP (small) |
| 8 | **Hybrid routing v1**: local model for low-risk subtasks (summarize, grep-explain, commit messages, subagents), visible route, one-key escalate, routing evals | 50 | 1.5 | 0.5 | 4 | 9.4 | v1 |
| 9 | **Research pack**: W&B/MLflow MCP, Slurm read-only plus templated submit with GPU-hour budgets, run-to-Commons linking | 30 | 3 | 0.7 | 4 | **16** | v1 |
| 10 | Skills marketplace (git-based, reviewed) plus a curated MCP catalog with lazy tool loading | 50 | 1.5 | 0.8 | 2 | **30** | v1 |
| 11 | Jobs and schedules (nightly evals, dataset refresh) with notify-on-change | 30 | 1.5 | 0.8 | 3 | 12 | v1 |
| 12 | Slack/Matrix entry point ("@hal fix this" from a thread) | 40 | 1.5 | 0.6 | 3 | 12 | v1 |
| 13 | Verification gates (tests, lint, CI with max 2 rounds; evidence attached) | 40 | 2 | 0.7 | 3 | 19 | v1 |
| 14 | **Commons v1**: auto-capture proposals (agent suggests, human approves), freshness and invalidation on code change, "verified" badge, reuse analytics | 50 | 2 | 0.5 | 4 | 12.5 | v1 |
| 15 | Remote sandboxes on lab GPUs or servers for **parallel unattended runs** (Minions/Inspect pattern) | 35 | 3 | 0.5 | 8 | 6.6 | v2 |
| 16 | Research agents: paper digest → baseline reproduction → ablation sweeps (co-pilot mode) | 25 | 2 | 0.4 | 6 | 3.3 | v2 |
| 17 | Multi-agent orchestration, Managed Agents backend option | 20 | 1.5 | 0.4 | 5 | 2.4 | v2 |
| 18 | Browser use and long-term personal memory (beyond Commons) | 30 | 1 | 0.6 | 3 | 6 | v2 (already partly planned) |

**Sequencing logic:**
- **MVP** = trust and economics: bridge, budgets, seal, Commons v0, telemetry.
- **v1** = lab differentiation: research pack, skills, routing, verification, Slack.
- **v2** = scale-out autonomy: remote parallel agents, research agents.
- Routing ships in v1 rather than MVP. Its confidence is low until it is backed by evals, and silent quality drops are the top trust killer (§5 P1).

### 7.5 Gaps and risks in the current plan

1. **Rebuilding versus wrapping.** Ramp built on OpenCode and Stripe forked goose. Neither rebuilt the loop. HAL's value is the control plane plus Commons. Keep the agent loop delegated to Claude Code and OpenCode-class engines, and track their release cadence (Claude Code ships weekly).
2. **First-party overlap.** Anthropic already offers per-user spend limits, the Claude apps gateway, Enterprise Analytics and managed settings. If HAL's admin layer is just a reimplementation, it is maintenance burden without differentiation. **Integrate with these where possible; differentiate on Commons, routing, guests, sealing and research.**
3. **Commons quality.** Stale or false findings spread, made worse by reward hacking and hallucinated success. Contributions may also stay low: Intercom reached 31% of R&D contributing, with a dedicated team. Needed:
   - Provenance, a verified badge, TTL and invalidation on file change.
   - Contribution prompts at session end.
   - A curator rota (champions).
4. **Seal leakage paths:** Commons search, embeddings, shared caches, logs, local-model fine-tuning data, admin views, guest access. Run a threat-model and red-team pass by the Safety team before onboarding them.
5. **Local-model quality gap.** Bad routing costs more in rework than it saves in tokens. Required:
   - Per-task-class routing evals (Uber's "Pareto-efficient model per workload" built from real-work benchmarks).
   - A visible route label.
   - An easy escalation path.
6. **No remote or parallel execution in the plan.** This was the single biggest adoption driver at Ramp and Stripe.
7. **Measurement traps.** Avoid individual token leaderboards (Meta, Shopify). Avoid "% AI code" (Coinbase criticism). Don't rely on self-reports (METR).
8. **Plan economics.** Heavy users may be cheaper on Team premium seats ($100–125/month) than on API keys ($150–250/month on average). Model the options before committing to "managed per-member keys" only.
9. **Platform-team capacity.** Ramp runs Inspect with 5.5 people. A lab of about 10 teams probably has 1–2 builders, so scope ruthlessly and lean on OSS.
10. **Guests:** abuse, IP and compliance (data-sharing agreements). BYO compute is $0 to the org, but Commons access isn't free of risk.
11. **Nepal context (unverified):** USD payment limits, latency and outages. Local fallback is a feature here; market it.
12. **Skill atrophy for interns** (Anthropic internal study). Add an "explain/teach" mode and mentor review.

### 7.6 Success metrics

| Category | Metric | Target (initial guesses, unverified) |
|---|---|---|
| Adoption | Weekly active / eligible members, by team | 50% at week 6, 75% at week 12 |
| Depth | Sessions per active user per week; share of sessions running unattended jobs | Growth month over month; jobs above 15% by v1 |
| **Commons** | **Reuse rate** = sessions consuming ≥1 Commons item ÷ sessions; **hit rate** = searches with an accepted result ÷ searches; contributors ÷ members | Reuse ≥20%, contributors ≥30% by month 3 |
| **$ saved** | Avoided cost = Σ(original token cost of reused item) + local-routed tokens × cloud price − local GPU amortization | Report monthly next to spend; aim ≥25% of gross |
| Cost efficiency | $ per merged PR, completed job or experiment; cache hit %; spend versus the $13/day reference | Trending down (Uber: −52% per session from peak) |
| Task success | Verified-done rate (deterministic check passed); revert or rework rate; escalation rate local→cloud | Verified ≥70%; reverts ≤ human baseline |
| Trust/UX | Prompts per session; mid-task cap interruptions (target 0); CSAT/NPS per role | Prompts −80% after sandbox rollout |
| Safety | Seal violations; guest data incidents | **0** (hard requirement) |
| Research | Experiments run via HAL; reproduce-run success rate; paper digests reused | Track from v1 |

### 7.7 Rollout plan for the lab

**Phase 0, weeks 0–3 (dogfood):**
- The HAL builders plus one **champion per team** (about 10 people, 20–30% of their time, Block model).
- Champions own repo readiness for their team: AGENTS.md or CLAUDE.md, a HOWTOAI.md, 3–5 team skills, and seeding 10 Commons items each.
- Establish a cost baseline against the $13/day reference.

**Phase 1, weeks 4–8 (pilot):**
- Two or three teams: one engineering, one research (Slurm and W&B), one with interns.
- Weekly office hours.
- Track the §7.6 metrics.
- **Kill or fix criteria:** CSAT below 3/5, a seal incident, or no Commons reuse after 4 weeks.

**Phase 2, weeks 9–12 (org-wide):**
- Run a **lab-wide hackathon** on the Zapier model ("automate one painful thing; publish it to Commons").
- Launch team dashboards and celebrate team-level "$ saved by Commons."
- Set a public **outcome goal** in the Intercom style, e.g. "2x experiments completed per researcher" or "halve time-to-baseline," not a token goal.

**Phase 3 (Safety team):**
- Onboard only after the seal red-team passes.
- Dedicated namespace and audit review.

**Guests:**
- Self-serve, with a public-Commons-only scope.
- Expiry dates on accounts.
- Data-sharing acknowledgment at signup.

**Ongoing:**
- Monthly metrics review.
- Quarterly roadmap re-score (RICE).
- Champions rotate.
- Retire anything with no adoption after a quarter (Ramp v1 lesson).

---

### Sources not linked inline above
[TechCrunch on the METR study](https://techcrunch.com/2025/07/11/ai-coding-tools-may-not-speed-up-every-developer-study-shows) · [InfoQ on DORA 2025](https://www.infoq.com/news/2025/09/dora-state-of-ai-in-dev-2025) · [Stripe Minions part 2](https://stripe.dev/blog/minions-stripes-one-shot-end-to-end-coding-agents-part-2) · [Modal on Ramp](https://modal.com/blog/how-ramp-built-a-full-context-background-coding-agent-on-modal) · [LeadDev on tokenmaxxing](https://leaddev.com/reporting/the-tokenmaxxing-hype-didnt-last-long) · [Thoughtworks Radar: Claude Code plugin marketplace](https://www.thoughtworks.com/radar/tools/claude-code-plugin-marketplace) · [Antigravity pricing](https://antigravity.google/pricing) · [Copilot coding agent per-session (2025)](https://github.blog/changelog/2025-07-10-github-copilot-coding-agent-now-uses-one-premium-request-per-session/) · [Cognition self-serve plans](https://cognition.ai/blog/new-self-serve-plans-for-devin) · [opencode.ai](https://opencode.ai/) · [Claude Code sandboxing docs](https://code.claude.com/docs/en/sandboxing)
