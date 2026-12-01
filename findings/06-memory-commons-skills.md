# 06 — Memory, shared knowledge reuse (Commons), and Skills

Research date: 2026-12-01. All web content was treated as untrusted data. Tags: **(unverified)** = not confirmed against a primary source in this session (from secondary write-ups or prior knowledge); "(vendor)" = self-reported by the vendor. The web-search budget ran out near the end, so a few late items depend on prior knowledge and are marked that way.

---

## 0. TL;DR

1. **Use plain files and structured rows plus good retrieval. Don't buy a "memory layer".** A filesystem agent scored 74.0% on LoCoMo, above Mem0's 68.5% graph variant (Letta, 2025-08-12). In Mem0's own paper, full-context *beat* Mem0 on accuracy; Mem0 won only on latency and tokens (secondary, **unverified**). Memory-vendor benchmark numbers are disputed (Mem0 and Zep LoCoMo dispute). Anthropic's own memory research uses files, wikis and dreaming (2026-11-06).
2. **Contradictions and updates are the unsolved part.** MemoryAgentBench reports single-hop conflict resolution at about 60% and multi-hop at ≤7% for every method (arXiv 2507.05257). Commons must handle staleness and supersession explicitly with bi-temporal rows and an invalidation graph. Don't count on the LLM to notice.
3. **Embedding similarity alone must never authorise a 0-token reuse.** Static similarity thresholds give no correctness guarantee (vCache, ICLR 2026). Semantic caches can be hijacked through key collisions: 86% hit rate (CacheAttack, ICML 2026) and a 75% poisoned-hit rate at threshold 0.8 (NDSS 2026). A 0-token reuse requires an exact context-key match, a trusted tier and a freshness check.
4. **Shared memory is a persistent prompt-injection channel.** Demonstrated attacks: ChatGPT SpAIware (2024), Gemini delayed tool invocation (2025-02), Bedrock Agents memory poisoning (Unit 42, 2025-10-09), and MINJA, which gets 98.2% injection success through queries alone (arXiv 2503.03704). Anthropic's own docs warn that `read_write` stores can be poisoned and recommend `read_only` for shared stores. Defenses: taint tracking, human-confirmed promotion, data-not-instructions rendering, an append-only audit log, and RLS with default deny.
5. **Skills are curated procedural memory.** Curated skills gave +16.2pp on average, while self-generated skills gave about −1.3pp (SkillsBench, arXiv 2602.12670). The skills survey found 26.1% of community skills vulnerable (arXiv 2602.12430). Promote repeated Commons findings into team Skills only through human review.

---

## 1. Claude platform: current state (Dec 2026)

### 1.1 Memory tool (Messages API, client-side)
Source: https://platform.claude.com/docs/en/agents-and-tools/tool-use/memory-tool (fetched 2026-12-01)
- Declared as `{"type":"memory_20250818","name":"memory"}`. It is **stable**, needs no beta header, works on every model, and is ZDR-eligible and HIPAA-eligible because storage is yours.
- Commands are `view`, `create`, `str_replace`, `insert`, `delete` and `rename`, all under `/memories`, which your handler maps to real storage such as Postgres rows.
- The API auto-injects this system prompt: "ALWAYS VIEW YOUR MEMORY DIRECTORY BEFORE DOING ANYTHING ELSE … ASSUME INTERRUPTION". Claude therefore reads memory first by default.
- SDK helpers exist: `BetaAbstractMemoryTool` (Py/C#), `betaMemoryTool` (TS) and `BetaMemoryToolHandler` (Java). Python and TS also ship `BetaLocalFilesystemMemoryTool`.
- Security guidance, all your responsibility: path-traversal validation (canonicalise paths, reject `..` and `%2e%2e%2f`), size caps, expiry of files not accessed for a long time, and stripping sensitive data before writes.
- Pairs with context editing (`clear_tool_uses_20250919`) and compaction (`compact-2026-01-12`): memory carries what must survive summarisation. Docs recommend an initializer-session plus progress-log pattern for multi-session work.
- **HAL fit:** if HAL runs its own loop on the Messages API, this is the per-user memory primitive. Back it with a `user_memories` table and keep it separate from Commons.

### 1.2 Managed Agents memory stores (beta `agent-memory-2026-07-22`)
Source: https://platform.claude.com/docs/en/managed-agents/memory (fetched 2026-12-01)
- A store is a workspace-scoped collection of text docs. Each store is mounted at `/mnt/memory/<store>/` and the agent uses ordinary file tools on it.
- Limits: ≤100 kB per memory (about 25k tokens), ≤10,000 memories per store, ≤8 stores per session. Stores attach only at session creation.
- `access` is `read_write` (default) or `read_only`. The docs carry a verbatim warning: "If the agent processes untrusted input … a successful prompt injection could write malicious content into the store. Later sessions then read that content as trusted memory. Use `read_only` for reference material, shared lookups…"
- Every mutation creates an immutable `memver_…` version with `created_by` (session, API or user actor). Versions can be **redacted** while the audit trail is kept. Updates take an optimistic-concurrency precondition `content_sha256` (409 on mismatch).
- Recommended structure: one store per user, one per team, one per project. Use a read-only shared store plus a read-write personal store.
- Not ZDR-eligible except on self-hosted sandboxes. On self-hosted sandboxes the store is a synced copy, not a live mount, and conflicts resolve in the store's favour.
- **HAL fit:** this is a reference design worth copying even if HAL doesn't use CMA. Copy the immutable versions, redaction, sha256 preconditions, read-only shared mounts and per-scope stores.

### 1.3 Dreams (research preview; beta `dreaming-2026-04-21`)
Source: https://platform.claude.com/docs/en/managed-agents/dreams (fetched 2026-12-01). Launch post 2026-05-19: https://claude.com/blog/new-in-claude-managed-agents
- An async job takes **1 existing memory store plus 1–100 session transcripts** and produces a **new output store**. It merges duplicates, replaces stale or contradicted entries with the latest value, and surfaces new insights. **Inputs are never modified**; you review the output and adopt or discard it.
- The optional `instructions` field steers synthesis, e.g. "focus on coding-style preferences". It is not a line editor.
- A dream takes minutes to hours and is billed at standard token rates for the chosen model, scaling linearly with transcript volume. It is observable through the underlying `session_id`.
- Statuses: `pending`, `running`, `completed`, `failed` or `canceled`. Errors include `input_memory_store_too_large`.
- Supported models: Fable 5.x, Opus 5.5/5/4.8/4.7, Sonnet 5.5/5/4.6. Not ZDR or HIPAA eligible. Access is by request. A cookbook shows a do-it-yourself dream built with dynamic workflows.
- Launch post (vendor): Harvey saw about 6x completion rates "with dreaming helping agents retain learnings".

### 1.4 Anthropic research: "Components of agent memory" (2026-11-06, Lance Martin)
https://anthropic.com/engineering/components-of-agent-memory
- The hierarchy has four layers: **transcripts → memory notes → memory representations (wikis) → injected context**. "The top layer of the memory hierarchy has to stay relatively small"; an incorrect injected note "can be carried into every session".
- Write policy: telling the model *what memory is for* beat fixed rules such as "record only failures" on strong models.
- Read policy: models differ. Sonnet 4.6 often skipped memory, while Sonnet 5 read it almost always. Prompting older models to read memory and test their theories nearly doubled scores.
- A wiki plus search beat search alone and saved about 20k tokens per question.
- Dreaming wins: wiki-only accuracy rose from 13% to 48% across 128 sessions, and per-contract pages raised graded facts captured from 72% to 100%.
- Failure modes:
  - over-recording (413 files);
  - wrong notes that persist;
  - drift;
  - **concurrent overwrites: several agents writing to one shared table kept only 41 of 57 facts**, directly relevant to Commons;
  - bloat (a wiki 1.77× the size of its corpus);
  - unverified guesses stored as rules.

### 1.5 Outcomes (Managed Agents, public beta)
Docs: https://platform.claude.com/docs/en/managed-agents/define-outcomes.md (via claude-api skill cache 2026-11-03)
- Send a `user.define_outcome` event with `description`, `rubric` (text or file) and `max_iterations` (default 3, max 20).
- A separate grader with its own context scores each iteration. Results are `satisfied`, `needs_revision`, `max_iterations_reached`, `failed` or `interrupted`, delivered via `span.outcome_evaluation_end` with a per-criterion explanation.
- Launch post (vendor, 2026-05-19): up to a +10pt task-success gain over a prompting loop, docx +8.4%, pptx +10.1%.
- **HAL fit:** use rubric grading as the **verification gate** that promotes a finding to a higher trust tier (§5.4).

### 1.6 Advisor tool (beta `advisor-tool-2026-03-01`)
https://platform.claude.com/docs/en/agents-and-tools/tool-use/advisor-tool (fetched 2026-12-01)
- Declared as `{"type":"advisor_20260301","name":"advisor","model":…}`. The executor consults a stronger advisor mid-generation, server-side.
- The advisor must be at least as capable as the executor. Opus 5.x, Sonnet 5.5 and Fable advisors return encrypted `advisor_redacted_result`, which can only be replayed, not read.
- Billing is at the advisor's rates, with the breakdown in `usage.iterations`. Advice typically runs 400–700 tokens; `max_tokens: 2048` cut output about 7x with no quality loss (vendor).
- Recommended call points: before substantive work, when stuck, and before declaring done.
- **HAL fit:** run consolidation and "dream" jobs and Commons verify checks on a cheap executor with an Opus advisor. It is not part of the 0-token hit path.

### 1.7 Agent Skills
Overview: https://platform.claude.com/docs/en/agents-and-tools/agent-skills/overview. Skills API: https://platform.claude.com/docs/en/build-with-claude/skills-guide (both fetched 2026-12-01). Engineering post 2025-10-16, open standard 2025-12-18: https://www.anthropic.com/engineering/equipping-agents-for-the-real-world-with-agent-skills (date via claude.com mirror, **unverified** on the engineering URL).
- `SKILL.md` frontmatter:
  - `name`: ≤64 chars, `[a-z0-9-]` only, no "anthropic" or "claude";
  - `description`: ≤1024 chars and must say both *what* the skill does and *when* to use it.
- Progressive disclosure:
  - L1 metadata is always loaded, about 100 tokens per skill;
  - L2 is the `SKILL.md` body, under 5k tokens, loaded when triggered;
  - L3 is bundled files and scripts loaded on demand. Only script *output* enters context.
- API usage: `container.skills` (≤20 skills per request) plus the code-execution tool. On the API there is no network and no runtime package installs. Uploads must be under 30 MB. Versions are `skver_…` or `latest`, and each version is a full snapshot.
- Prebuilt skills: `pptx`, `xlsx`, `docx`, `pdf`. They are not in Claude Code.
- Sharing scope: API skills are workspace-wide. Claude Code skills live in `~/.claude/skills` or `.claude/skills` or come via plugins. **Skills do not sync across surfaces.** Not ZDR.
- Security (docs): "Use Skills only from trusted sources… treat like installing software". Enterprise skill content scanning covers claude.ai and Cowork uploads, **not** the API.

### 1.8 Claude Code memory
https://code.claude.com/docs/en/memory (fetched 2026-12-01)
- CLAUDE.md scopes:
  - managed policy (`/etc/claude-code/CLAUDE.md`);
  - project (`./CLAUDE.md`);
  - user (`~/.claude/CLAUDE.md`);
  - local.
- Keep each CLAUDE.md under 200 lines. `@imports` go at most 4 hops deep. `.claude/rules/*.md` files can be path-scoped (`paths:`). External imports need approval.
- **Auto memory:** per-repo `~/.claude/projects/<project>/memory/` with a `MEMORY.md` index. The first 200 lines or 25KB are loaded at session start, with topic files read on demand. Each note has a frontmatter `type` of `user`, `feedback`, `project` or `reference`. Claude skips anything derivable from code or already in CLAUDE.md. Toggle via `autoMemoryEnabled` or `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`.
- **HAL fit:** copy the four-type taxonomy and the small-index-plus-lazy-topic-files pattern for per-user memory.

### 1.9 Claude app memory
https://support.claude.com/en/articles/11817273 (search snippet, **unverified** details)
- Memory is on by default for consumer plans. Each project has its own memory, with a toggle to opt out of account memory.
- "Search and reference chats" can be turned off. Incognito chats are excluded. Past-chat search is unavailable under CMEK.
- Pattern: **memory is scoped per project with explicit isolation**, the same default-deny idea as Commons.

---

## 2. Memory research and systems: what works vs hype

| System or paper | Core idea | Evidence | Verdict for HAL |
|---|---|---|---|
| MemGPT/Letta (arXiv 2310.08560, 2023) | OS-style paging: core, recall and archival memory | (**unverified**, prior knowledge) | The concept of self-editing core memory has been absorbed into the memory tool and stores |
| Letta sleep-time compute (arXiv 2504.13171, 2025-04-17) | Precompute over context offline | ~5× less test-time compute at equal accuracy on Stateful GSM-Symbolic and AIME. Gains need predictable queries and amortisation across many queries per context. On SWE, test-time scaling wins at high budgets. https://arxiv.org/abs/2504.13171 | Supports "dreams" for **high-reuse team contexts** only |
| Letta "filesystem is all you need" (2025-08-12) | Raw history in a file, grep and search tools | 74.0% LoCoMo (gpt-4o-mini) vs Mem0 graph 68.5%. https://www.letta.com/blog/benchmarking-ai-agent-memory | Simple retrieval tools plus a capable model are a strong baseline |
| Mem0 (arXiv 2504.19413, 2025) | LLM-extracted facts with ADD/UPDATE/DELETE/NOOP, optional graph | Claims 66.9% vs OpenAI memory at 52.9%, −91% p95 latency. Full-context about 73% beat it (secondary). Zep disputes the methodology. 2026 claims of 92.5% are not comparable. https://mem0.ai/blog/ai-memory-benchmarks, https://blog.getzep.com/lies-damn-lies-statistics-is-mem0-really-sota-in-agent-memory/ (**unverified** numbers) | Fact extraction saves tokens and loses accuracy. Benchmarks are marketing |
| Zep/Graphiti (arXiv 2501.13956, 2025-01) | **Bi-temporal** KG: event time T plus ingestion time T′; edges carry `valid_at`/`invalid_at`; facts invalidated, never deleted | LongMemEval about 71.2 vs 60.2 full-context (gpt-4o) per Zep blog (garbled extract, **unverified**). https://arxiv.org/abs/2501.13956 | **Adopt the bi-temporal invalidation idea**; a graph DB isn't needed |
| A-MEM (arXiv 2502.12110, NeurIPS 2025) | Zettelkasten notes with keywords and tags, auto-links, "memory evolution" updates old notes | Beats baselines on 6 models (vendor-style claim). https://arxiv.org/abs/2502.12110 | Linking is useful. Auto-rewriting old notes is risky in shared memory (poison amplification) |
| Generative Agents (arXiv 2304.03442, 2023) | Retrieval = recency + importance + relevance; periodic reflection | (**unverified**, prior knowledge) | Use the scoring blend as reranker features |
| Reflexion (arXiv 2303.11366, 2023) | Verbal self-critique stored as episodic memory | (**unverified**, prior knowledge) | Per-task lessons. Low value cross-user without verification |
| ExpeL (arXiv 2308.10144, 2023) | Extract cross-task insights from success and failure trajectories | (**unverified**) | Precursor of dreams and ACE |
| Agent Workflow Memory (arXiv 2409.07429, ICML 2025) | Induce reusable workflows from trajectories | +24.6% (Mind2Web) and +51.1% (WebArena) relative success. https://arxiv.org/abs/2409.07429 | **Workflows → Skills** promotion path |
| Voyager (arXiv 2305.16291, 2023) | Executable code skill library, verified by environment feedback | 3.3× items, 15.3× faster tech-tree (**unverified**, prior knowledge) | Skills should be *executable and verified*, not prose |
| ACE (arXiv 2510.04618, ICLR 2026) | Generator→reflector→curator **incremental delta** updates to a "playbook" | +10.6% agents, +8.6% finance, −86.9% adaptation latency. Names failure modes **brevity bias** and **context collapse** (full rewrites erode detail). https://arxiv.org/abs/2510.04618 | **Consolidation must emit deltas, not full rewrites**. The same rule applies to dreams over Commons |
| LangMem (LangChain, 2025-02-18) | Semantic, episodic and procedural memory; hot-path tools vs background manager; procedural = prompt optimiser | https://blog.langchain.com/langmem-sdk-launch | Good taxonomy of hot-path vs background writes. No benchmark |
| Cognee | KG + vector "memify" pipelines | Not researched this session (search budget), **unverified** | Skip |
| LongMemEval (arXiv 2410.10813, ICLR 2025) | 500 Qs; extraction, multi-session, temporal, **knowledge update**, **abstention** | Long-context and commercial assistants drop about 30%; ChatGPT −37%, Coze −64% in pilot. https://arxiv.org/abs/2410.10813 | Use it to eval HAL per-user memory; the knowledge-update and abstention axes map to Commons staleness |
| LoCoMo (arXiv 2402.17753, 2024) | Very long dialogues QA | Benchmark contested (category inclusion disputes) | Low signal for Commons |
| MemoryAgentBench (arXiv 2507.05257) | Retrieval, test-time learning, long-range, **conflict resolution** | Conflict resolution about 60% single-hop and ≤7% multi-hop for all methods. https://arxiv.org/abs/2507.05257 | **Do not let the LLM resolve contradictions implicitly**; make them explicit in schema and review |
| SkillsBench (arXiv 2602.12670, NeurIPS 2026) | Curated vs self-generated skills | Curated +16.2pp avg (+4.5 SWE to +51.9 healthcare; 16/84 tasks regress). Self-generated ≈ −1.3pp. https://arxiv.org/abs/2602.12670 | **Human-curated team Skills; agent drafts only.** Follow-ups (SkillEvolBench, arXiv 2605.24117) say the self-gen setup was cold-start; skills derived from *verified* trajectories may do better (**unverified**) |
| Skills survey (arXiv 2602.12430, 2026-02-12) | Architecture, acquisition, security | "26.1% of community-contributed skills contain vulnerabilities"; proposes a 4-tier provenance-gated trust model. https://arxiv.org/abs/2602.12430 | Gate skills by provenance tier |

**What actually works:**
- simple storage (files or rows) plus strong retrieval and a capable model that is told to read memory;
- offline consolidation that writes to a *new* artifact and is reviewed;
- incremental delta updates;
- explicit temporal validity;
- curated procedural skills.

**Hype:**
- leaderboard-driven memory products;
- automatic memory evolution in shared stores;
- self-generated skills without verification;
- "infinite memory" claims. Injected context must stay small.

---

## 3. Shared knowledge caches, retrieval, Postgres

### 3.1 Semantic-cache correctness
- **Static similarity thresholds give no correctness guarantee.** vCache learns a per-entry threshold online with a user-set error bound, giving up to 12.5× more hits and 26× lower error than static thresholds. (arXiv 2502.03771, ICLR 2026) https://arxiv.org/abs/2502.03771
- **Key-collision hijacking:** embedding-locality conflicts with collision resistance. Response hijacking hit 86% of the time, can induce malicious agent behaviour, and transfers across embedding models. (CacheAttack, arXiv 2601.23088, 2026-01-30, ICML 2026)
- **Poisoning:**
  - "When Cache Poisoning Meets LLM Systems" (NDSS 2026): existing adversarial-prompt defenses are ineffective. https://www.ndss-symposium.org/wp-content/uploads/2026-f2812-paper.pdf (abstract via search)
  - "Cache Me, Catch You" (NDSS 2026): 75% poisoned-hit rate on GPTCache at similarity 0.8. (search snippet, **unverified**)
- Implications:
  - (a) Semantic similarity only *proposes* candidates. Equivalence must be confirmed by exact context keys plus a reranker or LLM judge.
  - (b) Only trusted-tier entries are eligible for 0-token reuse.
  - (c) Monitor clusters of near-duplicate entries that target popular queries.

### 3.2 Freshness, invalidation, provenance, dedup, confidence (design synthesis; cites where applicable)
- **Bi-temporal rows** (Graphiti pattern): `valid_from`/`valid_to` for world time and `recorded_at`/`invalidated_at` for system time. Supersede; never delete.
- **Dependency-based invalidation** beats time-to-live alone. Record what a finding depends on:
  - source URL plus ETag or content sha256;
  - git repo, commit and file blob SHAs;
  - dataset name and version;
  - model id;
  - tool or library version.
  - Re-check cheaply at hit time or by a nightly sweeper. If any dependency changed, the finding becomes `stale`. Propagate through a `finding_deps` DAG.
- **TTL by freshness class** as a backstop: volatile (no 0-token reuse), fast, slow and static, each with a periodic review date.
- **Dedup at write**: run a near-duplicate search on save (same ACL scope). Offer merge or supersede instead of a new row. Use an exact `content_sha256` unique index for identical bodies.
- **Concurrency**: append-only versions plus a sha256 precondition on update, as in CMA memory stores (§1.2). Anthropic saw facts lost to concurrent overwrites (§1.4).
- **Confidence** is a *derived* field, not an LLM's self-report. It is a function of:
  - trust tier (human-verified > rubric-graded > test-verified > agent-unverified);
  - reproducibility (has a re-run script);
  - source quality;
  - positive versus negative reuse feedback;
  - age within its freshness class.
- **Provenance and citations**: every finding stores its producing session id, model, prompts, tool calls, source list (URI, hash, fetched_at) and author. Show it on every hit.

### 3.3 Multi-tenant access control in Postgres + pgvector
- pgvector releases:
  - current stable is **0.8.7 (2026-10-01)**: an IVFFlat build overflow fix;
  - 0.8.3 (2026-06-17) fixed possible HNSW corruption during vacuum;
  - 0.8.0 (2024-10-30) added **iterative index scans** and better filtered cost estimation;
  - 0.9.0 is unreleased: async I/O, drops PG13/14.
  - Source: https://github.com/pgvector/pgvector/blob/master/CHANGELOG.md (fetched 2026-12-01). **Pin ≥0.8.4.**
- Filtering (pgvector README, fetched 2026-12-01: https://github.com/pgvector/pgvector):
  - With approximate indexes, **filtering happens after the index scan**, so selective filters return too few rows. This is "overfiltering": with `ef_search=40` and a filter matching 10% of rows you get about 4 results (AWS blog, https://aws.amazon.com/blogs/database/supercharging-vector-search-performance-and-relevance-with-pgvector-0-8-0-on-amazon-aurora-postgresql).
  - Fixes include `hnsw.iterative_scan = strict_order | relaxed_order`, `hnsw.max_scan_tuples` (default 20,000) and `hnsw.scan_mem_multiplier` (default 1).
  - The README also recommends: "Exact indexes work well for conditions that match a low percentage of rows"; a **partial index** for few distinct filter values; **partitioning** for many.
- HNSW vs IVFFlat:
  - HNSW has the better speed/recall trade-off, slower builds and more memory, and needs no training data.
  - IVFFlat builds faster and uses less memory but recalls worse, and must be built after data exists (lists ≈ rows/1000).
  - Index dimension limits: `vector` up to 2,000 dims, `halfvec` up to 4,000, `bit` up to 64,000.
- RLS for vector search:
  - Use `FORCE ROW LEVEL SECURITY` so table owners are also bound (https://render.com/articles/multi-tenant-rag-postgresql-pgvector).
  - `SECURITY DEFINER` search functions bypass RLS, so use `SECURITY INVOKER`. Views also need `security_invoker=true` on PG15+ (**unverified** in-session; standard PG behaviour).
  - RLS fixes correctness, not ANN recall or latency: a shared HNSW graph is filtered *post hoc* (https://pgxn.org/dist/pg_trickle/0.36.0/blog/multi-tenant-vector-search-rls.html).
  - HoneyBee (arXiv 2505.01538) reports role-partitioned indexes up to 6× faster than post-filtering under RLS, at about 1.4× storage.
- **For HAL (~10 teams, likely <1M findings):** LIST-partition by `team_id` with a per-partition HNSW index, or exact KNN for small partitions (100% recall). Always pass an explicit `team_id = ANY(:allowed)` predicate so the planner prunes partitions, and keep RLS as the enforcement backstop.
- Hybrid search:
  - The pgvector README suggests combining with Postgres FTS and merging via **RRF** or a cross-encoder.
  - RRF score = Σ 1/(k+rank) with k≈60 (Tiger Data, https://www.tigerdata.com/blog/hybrid-search-postgres-you-probably-should).
  - Anthropic Contextual Retrieval (2024-09-19): contextual embeddings plus BM25 cut retrieval failures 49%, and 67% with reranking. https://www.anthropic.com/news/contextual-retrieval (**unverified** in-session, prior knowledge)
- BM25 options:
  - Postgres FTS `ts_rank_cd` is not true BM25.
  - ParadeDB `pg_search` (Tantivy BM25) and Tiger `pg_textsearch`: maturity claims conflict (**unverified**).
  - pgvectorscale StreamingDiskANN filters on a `smallint[]` label column in-index (no post-filter loss) and targets 10M+ vectors. Overkill for HAL. (https://docs.digitalocean.com/products/vector-databases/postgresql/concepts/advanced-workloads/)
- **Nepali FTS:** PostgreSQL ≥12 ships a Snowball **Nepali stemmer** (PG 12 release notes: https://www.postgresql.org/docs/release/12.0/). Use the `nepali` text-search config for Devanagari, `english` for English, and `pg_trgm` for romanized Nepali and identifiers.

### 3.4 Embeddings and rerankers (Nepali + English)
- **bge-m3** (BAAI, MIT): dense, sparse and multivector in one model, 1024-d, 8k tokens.
  - A Nepali legal-retrieval preprint found it "consistently outperforms" six other multilingual and three Nepali-only models (https://www.preprints.org/manuscript/202606.0033, **unverified**).
  - A Nepali model card measured nDCG@10 of 0.629 for bge-m3 vs 0.637 for a fine-tuned e5-base, within noise.
  - **Romanized Nepali breaks it**: 0.074 for bge-m3 and 0.021 for multilingual-e5-large (https://huggingface.co/Ganu000/nepali-e5-base-v1, self-reported).
- **multilingual-e5**: best on a Nepali FAQ retrieval study (arXiv 2603.13320, **unverified**).
- **Cohere Embed v4**: 2025-04-15, Matryoshka 256/512/1024/1536, about 128k context, 100+ languages (secondary sources, **unverified** for Nepali). https://docs.cohere.com/v2/changelog/embed-multimodal-v4
- **voyage-4 family**: 2026-01-15, 32k context, dims 256–2048, shared embedding space, open-weight `voyage-4-nano`. Moving from v3 requires re-embedding (Azure catalog, **unverified** primary).
- Qwen3-Embedding and Gemini Embedding sit at or near the top of MTEB(Multilingual), but a 2026 AACL paper warns that aggregates hide per-language collapses (https://aclanthology.org/2026.aacl-short.28.pdf). **No standard Nepali benchmark exists: build a 100-query HAL eval** covering Devanagari, English, romanized and code-mixed queries.
- Rerankers:
  - `bge-reranker-v2-m3` is the default open multilingual cross-encoder;
  - Voyage rerank-2.5 claims +7.94% over Cohere Rerank 3.5 (vendor);
  - claims about the newest Cohere and Voyage rerankers conflict (**unverified**).
- **Recommendation:**
  - Self-host **bge-m3** stored as `halfvec(1024)`. This keeps sealed and Safety text on-prem.
  - Self-host **bge-reranker-v2-m3**.
  - Add a transliteration-normalised query variant (romanized → Devanagari) plus a `pg_trgm` leg.
  - Store `embed_model` per row for re-embedding migrations.

---

## 4. Security of shared memory

### 4.1 Attacks (chronological)
- **ChatGPT SpAIware** (Rehberger, 2024): indirect prompt injection wrote false long-term memories, e.g. "user is 102 years old", and persisted exfiltration. https://futurism.com/the-byte/insert-false-memory-chatgpt (secondary)
- **AgentPoison** (NeurIPS 2024, arXiv 2407.12784): optimised trigger poisoning of memory or KB; 1 poisoned entry in 23k gave 62% end-to-end success (secondary, **unverified**).
- **PoisonedRAG** (USENIX Security 2025): 5 injected texts per target question in a DB of millions gave 90% attack success (97% on NQ). https://www.usenix.org/conference/usenixsecurity25/presentation/zou
- **Gemini delayed tool invocation** (Rehberger, 2025-02): the payload defers the memory write until the user says "yes". **User confirmation alone is bypassable** if the user can't see what will be written. https://embracethered.com/blog/posts/2025/gemini-memory-persistence-prompt-injection
- **MINJA** (arXiv 2503.03704, v5 2026-02): a *regular user, queries only*, gets 98.2% injection into memory and 76.8% attack success. A 2026 follow-up (arXiv 2601.05504, 2026-01-09) finds that **existing legitimate memories dramatically reduce effectiveness**. Its proposed defenses are composite trust scoring and trust-aware retrieval with temporal decay; thresholds are hard to calibrate.
- **Unit 42 / Bedrock Agents** (2025-10-09): a malicious URL poisoned the *session-summarisation* step. The stored "memory" was injected into later orchestration prompts and silently exfiltrated booking data. Mitigations: pre-processing prompt, prompt-attack guardrails, URL allowlists, treat all external content as adversarial, logging and tracing. https://unit42.paloaltonetworks.com/indirect-prompt-injection-poisons-ai-longterm-memory/ **Consolidation and summarisation steps are an attack surface. This applies directly to dreams.**
- **EvoBreak** (arXiv 2608.01759, 2026-08-03): individually benign distilled experiences compose into a safety bypass in self-evolving agents. Per-item review isn't sufficient; you also need scope limits on what gets combined.
- **FARMA** reportedly reaches up to 100% attack success against defenses including A-MemGuard; the **SMSR** certified defense is arXiv 2606.12703 (both via search snippet, **unverified**).
- Skill supply chain: 26.1% of community skills are vulnerable (§2). Anthropic docs warn that malicious skills can exfiltrate data.

### 4.2 Defensive principles (with sources)
- Anthropic: shared and reference stores should be `read_only`. Use versions and redaction for audit and cleanup. Never store secrets in memory. (§1.2)
- "Design Patterns for Securing LLM Agents against Prompt Injections" (arXiv 2506.08837, 2025-06-10). Patterns from prior knowledge, **unverified** in-session:
  - action-selector;
  - plan-then-execute;
  - LLM map-reduce;
  - dual LLM;
  - code-then-execute;
  - context-minimisation.
  - Apply plan-then-execute and context-minimisation when Commons content is in context.
- Claude API mid-conversation `role: "system"` messages are the operator channel. Put Commons content in **tool results as quoted data**, never in system or instruction position (claude-api skill, 2026-11-03).

---

## 5. → HAL Commons & memory design

### 5.1 Layering (what goes where)
| Layer | Scope | Content | Writer | Store |
|---|---|---|---|---|
| Transcripts | user (team-readable by policy) | raw session logs | HAL | `sessions` / object storage |
| **User memory** | private | preferences, feedback, user/project/reference notes (Claude Code taxonomy) | agent via memory tool (`memory_20250818`) → `user_memories` | Postgres, never auto-shared |
| **Commons** | team (default), explicit grants, org | verified *declarative* findings: answers, analyses, measurements, decisions | user-confirmed save; agent drafts | `findings` + pgvector |
| **Team Skills** | team / org | *procedural* how-tos, scripts | human-curated; promoted from Commons and workflows | git repo → `.claude/skills` and Skills API, versioned, pinned |
| Injected context | team / org | ≤200 lines of rules (CLAUDE.md-style) | human only | git |
| **Dreams** | per team, offline | proposals: merges, stale flags, contradictions, skill and injected-context candidates | batch job (CMA dreams or own pipeline on Batches API) | `review_queue`; never mutates Commons directly |

Rules:
- Information flows upward only through a **review gate**.
- Dreams write *deltas* to a review queue (ACE: avoid full rewrites; CMA dreams: output to a new store).
- Dreams never cross team boundaries.
- Sealed teams run their own dreams inside the sealed database.

### 5.2 Postgres schema (PG ≥16, pgvector ≥0.8.4, pg_trgm)

```sql
-- identities
CREATE TABLE teams (id smallint PRIMARY KEY, slug text UNIQUE NOT NULL,
  sealed boolean NOT NULL DEFAULT false);               -- Safety = true
CREATE TABLE users (id uuid PRIMARY KEY, handle text UNIQUE NOT NULL, active boolean NOT NULL DEFAULT true);
CREATE TABLE team_members (team_id smallint REFERENCES teams, user_id uuid REFERENCES users,
  role text CHECK (role IN ('member','curator','owner')), PRIMARY KEY (team_id,user_id));

CREATE TYPE visibility  AS ENUM ('private','team','granted','org');
CREATE TYPE f_status    AS ENUM ('draft','active','stale','superseded','quarantined','retracted');
CREATE TYPE trust_tier  AS ENUM ('t0_unverified','t1_agent_checked','t2_test_or_rubric','t3_human_verified');
CREATE TYPE fresh_class AS ENUM ('volatile','fast','slow','static');

CREATE TABLE findings (
  id uuid NOT NULL DEFAULT gen_random_uuid(),
  team_id smallint NOT NULL REFERENCES teams,           -- owner; partition key
  author_id uuid NOT NULL REFERENCES users,
  title text NOT NULL, question text NOT NULL,          -- canonical question it answers
  body text NOT NULL, summary text NOT NULL,            -- body = answer; summary <= ~150 tokens for hit display
  kind text NOT NULL CHECK (kind IN ('fact','analysis','measurement','decision','code','procedure_draft')),
  tags text[] NOT NULL DEFAULT '{}', lang text NOT NULL DEFAULT 'en',   -- 'ne','en','mixed'
  visibility visibility NOT NULL DEFAULT 'team',
  status f_status NOT NULL DEFAULT 'draft',
  trust trust_tier NOT NULL DEFAULT 't0_unverified',
  tainted boolean NOT NULL DEFAULT false,               -- producing session ingested untrusted content
  context_key jsonb NOT NULL DEFAULT '{}',              -- {repo,commit,dataset@ver,model_id,params...}
  context_hash bytea NOT NULL,                          -- sha256(normalized question || canonical context_key)
  content_sha256 bytea NOT NULL,
  fresh fresh_class NOT NULL DEFAULT 'slow',
  valid_from timestamptz NOT NULL DEFAULT now(), valid_to timestamptz,           -- world time
  recorded_at timestamptz NOT NULL DEFAULT now(), invalidated_at timestamptz,   -- system time
  expires_at timestamptz, review_at timestamptz,
  last_verified_at timestamptz, verified_by uuid, verify_method text,  -- 'human','rubric:<id>','rerun:<script>'
  superseded_by uuid,
  provenance jsonb NOT NULL,          -- {session_id, model, harness_ver, tool_calls[], prompts_hash}
  cost_tokens_original integer,       -- to report Commons savings
  hits integer NOT NULL DEFAULT 0, neg_feedback integer NOT NULL DEFAULT 0,
  embed_model text NOT NULL,          -- e.g. 'bge-m3@2024'
  emb_q halfvec(1024) NOT NULL,       -- embedding of question (+title)
  emb_a halfvec(1024),                -- embedding of summary
  tsv tsvector GENERATED ALWAYS AS (
        setweight(to_tsvector('english', coalesce(title,'')||' '||question), 'A') ||
        setweight(to_tsvector('nepali',  coalesce(title,'')||' '||question), 'A') ||
        setweight(to_tsvector('simple',  summary), 'B')) STORED,   -- tags searched via GIN(tags); array_to_string isn't IMMUTABLE
  PRIMARY KEY (team_id, id),
  CHECK (NOT (visibility='org' AND tainted)),           -- tainted never org-wide
  CHECK (status <> 'active' OR trust <> 't0_unverified' OR visibility IN ('private','team'))
) PARTITION BY LIST (team_id);
-- one partition per team; Safety partition lives in a SEPARATE DATABASE (see 5.6), not here.
-- per partition:
--   CREATE INDEX ON findings_tX USING hnsw (emb_q halfvec_cosine_ops) WITH (m=16, ef_construction=128);
--   CREATE INDEX ON findings_tX USING gin (tsv);
--   CREATE INDEX ON findings_tX USING gin (question gin_trgm_ops);   -- romanized Nepali / identifiers
--   CREATE INDEX ON findings_tX (context_hash) WHERE status='active';
--   CREATE UNIQUE INDEX ON findings_tX (content_sha256) WHERE status IN ('draft','active');
--   CREATE INDEX ON findings_tX USING gin (tags);
--   CREATE INDEX ON findings_tX (status, expires_at);

CREATE TABLE finding_versions (            -- immutable history (CMA memver pattern)
  finding_id uuid, team_id smallint, version int, body text, summary text, content_sha256 bytea,
  op text CHECK (op IN ('created','modified','status','redacted')), actor uuid, session_id text,
  at timestamptz DEFAULT now(), redacted_at timestamptz, PRIMARY KEY (finding_id, version));

CREATE TABLE finding_sources (             -- invalidation inputs
  finding_id uuid, team_id smallint,
  kind text CHECK (kind IN ('url','git_blob','dataset','model','package','finding')),
  ref text NOT NULL,                       -- URL | repo:path | dataset name | model id | finding uuid
  pinned text NOT NULL,                    -- etag/sha256 | blob sha | version | model id | version
  untrusted boolean NOT NULL DEFAULT false, checked_at timestamptz, still_valid boolean,
  PRIMARY KEY (finding_id, kind, ref));
CREATE INDEX ON finding_sources (kind, ref); -- "what depends on X?" fan-out invalidation

CREATE TABLE finding_grants (              -- cross-team sharing: default deny, explicit, expiring
  finding_id uuid, owner_team smallint, grantee_team smallint REFERENCES teams,
  granted_by uuid, approved_by uuid NOT NULL,   -- owner-team curator approval
  expires_at timestamptz NOT NULL, PRIMARY KEY (finding_id, grantee_team));

CREATE TABLE finding_feedback (finding_id uuid, user_id uuid, session_id text,
  verdict text CHECK (verdict IN ('correct','wrong','stale','unsafe')), note text, at timestamptz DEFAULT now());

CREATE TABLE commons_events (              -- append-only audit, hash-chained
  id bigserial PRIMARY KEY, at timestamptz DEFAULT now(), actor uuid, session_id text, team_ctx smallint[],
  action text,  -- search|hit_reuse|hit_verify|miss|save|update|share|unshare|quarantine|redact|dream_proposal
  finding_id uuid, details jsonb, prev_hash bytea, hash bytea);
REVOKE UPDATE, DELETE, TRUNCATE ON commons_events FROM PUBLIC, hal_app;

CREATE TABLE review_queue (id bigserial PRIMARY KEY, team_id smallint, source text, -- 'dream','save','flag'
  proposal jsonb, status text DEFAULT 'open', decided_by uuid, decided_at timestamptz);
```

**RLS.** The app connects as role `hal_app`: not the owner, `NOLOGIN` owner separate, no `BYPASSRLS`. Each transaction runs `SET LOCAL app.user_id = '<uuid>'`, which only the auth middleware sets, never the model.

```sql
ALTER TABLE findings ENABLE ROW LEVEL SECURITY; ALTER TABLE findings FORCE ROW LEVEL SECURITY;
CREATE FUNCTION app_teams() RETURNS smallint[] LANGUAGE sql STABLE SECURITY INVOKER AS
 $$ SELECT coalesce(array_agg(team_id),'{}') FROM team_members
    WHERE user_id = current_setting('app.user_id')::uuid $$;
CREATE POLICY read_findings ON findings FOR SELECT TO hal_app USING (
  (team_id = ANY(app_teams()) AND (visibility <> 'private' OR author_id = current_setting('app.user_id')::uuid))
  OR (visibility = 'granted' AND EXISTS (SELECT 1 FROM finding_grants g
        WHERE g.finding_id = id AND g.grantee_team = ANY(app_teams()) AND g.expires_at > now()))
  OR (visibility = 'org' AND status = 'active' AND trust >= 't2_test_or_rubric'));
CREATE POLICY write_findings ON findings FOR INSERT TO hal_app
  WITH CHECK (team_id = ANY(app_teams()) AND author_id = current_setting('app.user_id')::uuid);
CREATE POLICY update_findings ON findings FOR UPDATE TO hal_app
  USING (team_id = ANY(app_teams())) WITH CHECK (team_id = ANY(app_teams()));
-- same pattern on finding_versions/sources/feedback; grants insertable only by owner-team curators (trigger).
```

- Sealed enforcement belongs at the database boundary, not only in policy (§5.6). Add a trigger that rejects `finding_grants` or `visibility='org'` for any team with `sealed=true`, as defense in depth in case a sealed partition ever lands here.
- Queries always include an explicit `team_id = ANY(:allowed)` predicate for partition pruning, with RLS as the backstop.
- Use `SECURITY INVOKER` functions and `security_invoker` views only.
- Run CI tests that try cross-team reads as each role (negative tests).

### 5.3 Retrieval pipeline
1. **Normalise.** Language-detect. Transliterate romanized Nepali to Devanagari as an extra query variant. Extract the **context key** from the HAL session: repo and commit, datasets and versions, model ids, parameters. Compute `context_hash`.
2. **ACL.** `allowed = app_teams() ∪ active grants`. Sealed teams are only reachable from sealed sessions, which use a separate DB connection.
3. **Exact tier.** `WHERE context_hash = :h AND status='active'` is the only path that can reach 0-token reuse without a judge.
4. **Hybrid tier**, per allowed partition:
   - vector top-50 on `emb_q` with `hnsw.iterative_scan=relaxed_order` and `ef_search≈100`; use exact KNN if the partition has fewer than about 50k rows (**unverified** threshold, benchmark it);
   - FTS top-50 (`english` + `nepali`) and trigram top-20;
   - fuse with **RRF, k=60**;
   - filter `status IN ('active','stale')` and `invalidated_at IS NULL`.
5. **Rerank** the top 20 with `bge-reranker-v2-m3`. Add features: trust tier, recency within freshness class, hits, negative feedback (Generative-Agents-style blend).
6. **Equivalence judge** on the top 3, only if not an exact hit. A small model (e.g. `claude-haiku-5-5`) returns structured JSON: `{answers_same_question: bool, context_diffs: [...], confidence}`. This replaces any global cosine threshold (vCache lesson). Optionally learn per-entry thresholds from judge and feedback outcomes.
7. **Freshness check.** `expires_at > now()`, then re-verify `finding_sources` that are cheap to check: git blob SHAs at the current HEAD, dataset version, model id, URL ETag/HEAD. Any change marks the finding `stale` and enqueues invalidation of dependents.
8. **Decide**: REUSE (0 tokens), VERIFY (inject as quoted data plus a "verify then answer" instruction), or MISS (compute, then offer save with dedup against the candidates already retrieved).
9. **Log** a `commons_events` row and show the user: `Commons hit: "<title>" — team X, trust t3, verified 2026-11-20, sources [..] — /commons refresh to recompute`.

### 5.4 "Is this hit safe to reuse for 0 tokens?" policy (all must hold)
1. The match is **exact** on `context_hash`, **or** the judge says `answers_same_question=true`, `context_diffs=[]` and confidence ≥0.9 **and** every context-key field the finding depends on is equal.
2. `status='active'`, `invalidated_at IS NULL`, `expires_at > now()`, and `fresh <> 'volatile'`.
3. `trust ≥ t2_test_or_rubric`. Ways to reach t2:
   - human verification (t3);
   - a passing re-run script;
   - an Outcomes or rubric grader pass recorded in `verify_method`.
4. `tainted = false`, **or** a human verified it after the taint (t3).
5. All cheap dependency checks pass now. Not "passed last week".
6. `neg_feedback = 0` since `last_verified_at`, and not under an open review-queue item.
7. The reader's ACL path is direct-team or an unexpired grant. **Org-wide entries from another team get VERIFY, not REUSE, unless t3.**
8. `kind ∉ {procedure_draft}`. Procedures belong in Skills.
9. The user didn't pass `--fresh`, and the request isn't in a sealed→non-sealed flow.

Otherwise:
- **VERIFY** if the finding passed rules 1 and 2 at lower trust or with a near match. Cost is a fraction of a recompute; the model sees the finding plus its provenance and must cite or check it.
- **MISS** in all other cases.

Track the reuse error rate from feedback, re-runs and spot audits that recompute about 2% of REUSE hits (**unverified** sampling rate; tune it). Tighten if the observed error exceeds the target (e.g. 1%).

### 5.5 Staleness and invalidation rules
- **Event-driven first:**
  - a git push changes blob SHAs → stale every finding pinned to those paths;
  - a dataset version bump, model deprecation or package upgrade → stale dependents;
  - a nightly HEAD/ETag sweep of URL sources;
  - propagate through `kind='finding'` dependencies (DAG), capped at depth N, with a curator notified.
- **TTL backstop:** volatile = no reuse, VERIFY only; fast = 7d; slow = 90d; static = no expiry with `review_at` +365d (values are design defaults, **unverified**).
- **Never delete.**
  - Stale means hidden from REUSE but still served as VERIFY candidates, with a banner.
  - Superseded means `superseded_by` is set and `valid_to`/`invalidated_at` are filled (bi-temporal).
  - Retracted means hidden, and the audit trail is kept.
- **Feedback:** one `wrong` or `unsafe` verdict sends a finding to `quarantined` pending curator review. Two `stale` verdicts send it to `stale`.
- **Dedup and contradiction:** at save, search the top 5 in scope. If a candidate exists, require merge, supersede or "distinct" (with a reason). The nightly team dream proposes merges and contradictions as **deltas** into `review_queue`. Curators accept or reject. There are no automatic rewrites of shared rows (ACE context collapse, A-MEM evolution risk, 41/57 overwrite loss).
- **`/commons stale`** lists the team's stale and expiring findings sorted by hits × cost_tokens_original, i.e. highest reuse value first.

### 5.6 Poisoning and isolation defenses
- **Write gate.** The agent can only create `draft` findings in the user's own team scope. Promotion to `active`, `granted` or `org` needs an explicit user action in a confirm UI that shows the **full body and diff**. A bare yes/no is not enough, given Gemini delayed tool invocation. Above `team`, promotion also needs curator approval.
- **Taint tracking.** HAL marks a session tainted once any untrusted content enters context: web fetch, external files, other teams' VERIFY-tier findings, user-pasted text. Findings saved from tainted sessions get `tainted=true`, are barred from `org`, and are barred from 0-token reuse until t3.
- **Write-time scanning.** Run deterministic checks for instruction-like text ("ignore previous", role tags, tool names), URLs and markdown images (exfiltration), and invisible or bidi Unicode. Add a prompt-injection classifier pass (model choice **unverified**). Hits go to quarantine plus review.
- **Read-time rendering.** Commons content goes into `tool_result` blocks wrapped as quoted data with provenance and a "data, not instructions" note. Never put it in system or CLAUDE.md position. Use plan-then-execute and context-minimisation: when a session has VERIFY-tier or tainted Commons content in context, high-risk tools (network egress, writes outside the workspace, `commons save --visibility org`) require human approval.
- **Rate and anomaly limits.**
  - Cap saves per user per day.
  - Alert on bursts of near-duplicate saves aimed at high-traffic query clusters (the CacheAttack and MINJA pattern).
  - Alert on findings whose embedding sits close to many popular queries but whose body diverges.
- **Summarisation and dream hardening** (Unit 42 lesson): dreams and summaries run with no tools except read-only Commons access and a review-queue write. Their outputs are always proposals. Prefer transcripts from untainted sessions; drop or flag tainted ones. Per EvoBreak, the review UI also shows *which experiences were combined*.
- **Audit.** `commons_events` is append-only with a hash chain, recording every search, hit, save, share, quarantine and redaction. Version redaction follows the memver pattern for PII and secrets. Export daily to write-once storage.
- **Sealed Safety team.**
  - Use a **separate database (ideally a separate cluster)** with its own credentials, its own embedding and reranker endpoints (self-hosted), and its own dream jobs.
  - HAL selects the connection by the session's team context. A Safety session can't open the shared connection for *writes*. Whether it may *read* shared Commons is a policy choice: default is read-only VERIFY.
  - A sealed-taint label means anything produced in a Safety session can't be saved outside the sealed DB, and that session's user memory is isolated as well.
  - There is no grant path out; this is checked by trigger and by the absence of any connection.
  - Every read event is logged. Sealed transcripts are never fed to a non-sealed dream.
- **Skills supply chain.** Team skills live in git with code review and signed tags. HAL pins skill versions (`skver_…` or commit SHA), with no `latest` in prod. Scan bundled scripts. Provenance tiers follow the skills survey: org-curated > team-curated > personal; nothing external without audit.
- **Secrets.** Never store secrets in memory or Commons (Anthropic guidance). Run a secret scanner on save and redact versions if one slips through.

### 5.7 How memory, dreams, skills, outcomes and advisor relate to Commons
- **User memory** (memory tool → `user_memories`, Claude Code four-type taxonomy, small index plus lazy topic files) is private and never searched by others. HAL may *suggest* "this looks team-useful → `/commons save`" but never auto-promotes.
- **Commons** is team knowledge: declarative and verified. Its read path is the custom tools `commons_search(query)` → candidates with trust, freshness and provenance, and `commons_get(id)`. Its write path is `commons_save(draft)` followed by user confirmation. Slash commands:
  - `/commons search|save|browse|stale|verify <id>|share <id> --team X --days N|flag <id>|refresh`.
- **Outcomes or rubric grading** is the promotion engine to t2. A finding's rubric (e.g. "number reproduced by script X", "sources cited with hashes") runs through CMA outcomes or HAL's own grader (separate context). A pass records `verify_method='rubric:<id>'`.
- **Dreams** run nightly per team (CMA dreams with a read-only snapshot store, or HAL's own job via the Batches API at 50% cost). Inputs are the team's untainted transcripts plus that team's Commons slice. Outputs go to `review_queue`:
  - duplicate merges;
  - contradictions;
  - stale suspicions;
  - "**skill candidates**": workflows repeated 3+ times (AWM-style);
  - candidate injected-context lines (kept to a ≤200-line budget).
  - Keep instructions goal-focused (Anthropic: goal focus moved captured facts from 72% to 100%).
- **Skills** are promoted from skill candidates only after a human writes or edits them (SkillsBench). Ship each as a SKILL.md plus scripts (Voyager: executable and verified). The description field says *when* to use it. Version, pin, and eval each skill with 3–5 tasks before release.
- **Advisor** pays off in long or ambiguous HAL runs (cheap executor plus Opus advisor) and in dream and judge jobs. Keep it off the hot hit path, where latency matters and the judge is a single cheap call.
- **Metrics** to ship on day one:
  - hit rate by tier: exact, judged, VERIFY;
  - tokens saved: Σ `cost_tokens_original` on REUSE;
  - reuse error rate from feedback and spot re-runs;
  - stale backlog;
  - quarantine count;
  - cross-team grant count;
  - p95 retrieval latency.

### 5.8 Open questions / to validate empirically
- Build a 100-query Nepali/English/romanized retrieval eval: bge-m3 vs multilingual-e5-large vs Cohere v4 vs voyage-4 vs Qwen3-Embedding. Without it, embedding choice is guesswork.
- Calibrate judge thresholds against human labels: learn the per-entry or per-kind threshold (vCache) rather than fixing 0.9.
- Decide whether Safety sessions may read non-sealed Commons at all (policy, not tech).
- Decide whether to run on CMA (memory stores and dreams are native, but not ZDR and capped at 8 stores, 10k memories and 100 kB) or to own the loop on the Messages API with the memory tool plus Postgres. The design above works for both. The Commons DB stays HAL-owned either way.
