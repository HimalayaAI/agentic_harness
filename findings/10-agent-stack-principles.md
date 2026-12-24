# 10. Principles from gstack, pstack, astack, mstack (and tstack)

Five public agent-skill stacks, read 2026-12-16, and the rules HAL takes from them. Each rule says where it lives in HAL, so a reviewer can check it is enforced rather than just written down.

| Stack | Source read | Core idea |
|---|---|---|
| gstack | `garrytan/gstack` (`ETHOS.md`, README) | Role skills in sprint order (think → plan → build → review → test). Honest work. Safety as hooks, not prose |
| pstack | `cursor/plugins/pstack` via the `backnotprop/pstack` mirror | 24 named principles that `poteto-mode` must cite against each decision. Playbooks (investigate, hillclimb, pause safely) |
| astack | No canonical repo: GitHub "astack" repos are small personal stacks, and none by that name is under `karpathy`. We use the Karpathy material it is usually linked to: `multica-ai/andrej-karpathy-skills`, `karpathy/autoresearch`, his llm-wiki gist | Think before coding, surgical changes, a fixed evaluator, memory as a maintained wiki |
| mstack | `manjunani/mstack` (`MauroProto/mstack` is a different pack collection) | Every step ends in a script's verdict, never the model's word |
| tstack | `t3dotgg/tstack` | Autonomy only when named. Handoffs are context, not proof |

## The rules

**R1. Verdicts, not claims.** From mstack, gstack "honest work" and pstack "prove it works".
- A step, check or finding is `pass`, `fail`, `unverified` or `blocked`, and `unverified` never counts as `pass`.
- Every verdict is pinned to what it was checked against: a commit, an input hash, or an adapter config hash.
- *In HAL:*
  - Run facts already sit next to the model's claims (playbook §16), and Commons hits already say REUSE / VERIFY / MISS.
  - Ecosystem adapters (phase 4) store each `hal eco test` result as a verdict pinned to the adapter's config hash.
  - A learned "how to use X" finding is `unverified` until a test passes.

**R2. Enforce in code, not in the prompt.** From gstack hooks and tstack permission lists.
- *In HAL:*
  - Policy hard-denies, the sandbox and Cedar already do this.
  - Org IAM (phase 3) is a function registry that is checked in `hald` and in the client.
  - A function a role can't use is hidden in the TUI and refused by the server.
  - The system prompt never carries a permission rule that only the prompt would enforce.

**R3. Autonomy is granted by name and per scope.** From tstack (`full-send` vs `full-stop`) and pstack "never block on the human".
- Reversible steps go ahead.
- Irreversible or outward-facing ones need a grant that names them.
- *In HAL:*
  - Modes and session grants already work this way.
  - Org roles grant functions by id, and admins add or remove roles (phase 3).
  - Individual mode grants everything, but the boundary prompts stay.

**R4. Memory is a ledger the agent maintains.** From Karpathy's llm-wiki and autoresearch, and pstack "make operations idempotent".
- Raw sources are immutable.
- Findings are maintained by the agent, with an append-only log beside them.
- Memory has three operations:
  - **ingest:** add a source and the findings it supports;
  - **query:** a good answer is filed back as a finding;
  - **lint:** surface contradictions, stale claims and orphans.
- *In HAL:*
  - Commons findings already have content-addressed UUIDv7 + sha256 ids and pinned sources.
  - Individual mode (phase 3) uses the same schema in one local SQLite file.
  - `hal findings lint` reports stale and contradicting findings, and never deletes on its own.

**R5. Search before building.** From gstack: say what is long established, what is new, and what you can reason out yourself.
- *In HAL:*
  - The research flow starts with `commons_search`, then the user's connected data adapters, then the web if it is allowed.
  - Only then does it answer or build.
  - The answer says which tier each claim came from.

**R6. Handoffs are context, not proof.** From tstack takeover and gstack "no self-certifying".
- *In HAL:* output from another harness or agent behind an adapter (Claude Code, Codex, himmy, an HTTP agent) is a lead.
  - HAL re-checks it before saving it as `pass`.
  - Every finding records which adapter or agent produced it, so the credit chain is kept.

**R7. Skills earn their place.** From gstack ("deleted /investigate after evals showed no gain"), mstack small packs and trigger tests, and pstack "guard the context window".
- *In HAL:*
  - Skills and adapter instructions load per task, not all at once.
  - Each one carries a token cost and an eval delta, measured against a no-skill baseline by `hal eval`.
  - The skill and adapter index is exported machine-readable (`hal eco list --json`), so other harnesses can read it.

**R8. Make illegal states unrepresentable; validate at the edge.** From pstack "type-system discipline" and "boundary discipline".
- *In HAL:*
  - The deployment mode is one enum, `Individual | Organization { server }`, chosen at first boot.
  - Adapter configs are parsed into typed variants when loaded.
  - There is no stringly "role" check deep in the code.

**R9. Explain the number.** From gstack and pstack.
- Each metric in a finding says how it was measured, what bounded it, and how noisy it is.
- *In HAL:* the finding schema has `method` and `noise` fields.
  - The dream loop's routing thresholds (≥30 tasks, ≥80%) are already stated this way.

**R10. The user decides.** From gstack "user sovereignty".
- Models recommend. Agreement between models, or between adapters, is shown to the user and never overrides what they asked for.
- *In HAL:* the route-up dialog, the review page for dream proposals, and the optional multi-model check on important findings all present options; none of them acts alone.

**R11. A fixed evaluator the agent can't edit.** From autoresearch.
- *In HAL:*
  - Eval checks are hidden from the agent and read-only (already true for `evals/tasks`).
  - Any self-improvement loop scores against checks it can't change.
  - Each change is kept only if no score drops.
  - `/research` (`hal research`) is this loop for any repo: the evaluator is locked, the unchanged code is scored twice for noise, every attempt is recorded, the winner is checked on held-out data, and a person merges. The noise and held-out rules follow auto-hillclimb.
  - `/improve` (`hal improve`) points the same loop at HAL, after Palantir's AutoResearch paper (2026; its figures are marked notional, so it is a design, not evidence). What maps: episode = eval case with a check; lighthouse set = held-back cases, fixed by name; thresholds = target pass rate and security cases that may not regress; failure modes feed the next recipe; approval gate = `adopt`; live operations = `hal improve case`. What doesn't: HAL tunes the playbook, not weights, data mixtures or training recipes.
  - Two equal baseline passes over a few cases don't mean zero noise, so the noise is at least the standard error of the difference between two pass rates.

**R12. Attack the premise; encode lessons in structure.** From pstack and gstack.
- *In HAL:*
  - The loop guard already stops after the same check fails twice.
  - The dream turns a lesson that repeats in 3+ sessions into a playbook line or a check, not more prose.

## Where each rule lives in HAL (status)

Update this table whenever a rule lands. Status is `done` (code plus a test that pins it), `partial`, or `planned`.

| Rule | Layer, crate or file | Status |
|---|---|---|
| R1 Verdicts, not claims | `hal_proto::verdict` (`Verdict`, `Check`, exit-code mapping); `skill_check` returns a pinned `Check`; the core prompt asks for pass/fail/unverified/blocked | partial: local findings carry a verdict and pin, `hal findings lint` reports verdicts and exits 0 / 1 / 2 for pass / fail / unverified; `hal eco test` returns a pinned `Check` (`config:<hash>`) that turns unverified when the connection's config changes |
| R2 Enforce in code | `hald` Cedar policy over role grants (`policies/hal.cedar`, `authz.rs`); `hal-cli/src/access.rs` never registers tools a role can't use (shell, edit, network, MCP, Commons, skills, Claude Code engine, local models, evals); the TUI hides commands of hidden functions | done (tests: `authz::custom_roles_and_floors`, `tests/iam.rs`, `access::tests`, palette test) |
| R3 Named, scoped autonomy | `hal_proto::functions` (one list, on/off/hidden per role), `hald/src/roles.rs` (admins create and remove roles; lock-out guards) | done |
| R4 Memory as a ledger | Commons ids and hashes (`hald/src/commons`); the `wiki` skill (ingest/query/lint); the individual SQLite store and `hal findings lint` | done: individual SQLite store (`hal-cli/src/findings.rs`) with the same rules as the org Commons (`hal-findings`), append-only `ledger` (triggers refuse UPDATE/DELETE), `hal findings lint` (contradictions, changed/missing sources, expired, never verified; changes nothing) |
| R5 Search before building | core prompt; `research` and `plan-review` skills (tiered sources) | done (prompt and skills) |
| R6 Handoffs are context | `review` skill (read-only, proven findings only); adapter output marked by source and re-checked | done: `eco_ask` / `eco_fetch` results are fenced and labelled "a claim to check, not proof"; harnesses run read-only (`claude -p --permission-mode plan`, `codex exec --sandbox read-only`); every call needs approval |
| R7 Skills earn their place | `hal_tools::skills`: index-only in the cached prompt, bodies on demand, role-gated, project/user/built-in with override; the built-in pack stays under 40 lines per skill (test) | partial: per-skill cost/eval deltas and `hal skills list --json` planned |
| R8 Illegal states unrepresentable | `hal_ui::profile` (`Plan`, `Deployment`), `hal_proto::functions::Grant`, skills parsed once at load | done |
| R9 Explain the number | `prove-it` skill; finding `method` and `noise` fields | partial |
| R10 The user decides | route-up dialog, dream review page, role changes only by admins | done (existing) |
| R11 Fixed evaluator | `evals/tasks` hidden checks; `research` skill (evaluator fixed before the loop) | done (existing and skill) |
| R12 Attack the premise; encode lessons | core prompt (test the belief after two failed fixes); doom-loop guard; `investigate` and `retro` skills; dream → playbook lines | done |

The built-in skill pack (`crates/hal-tools/skills/`) credits its sources:

| Skill | From |
|---|---|
| investigate | pstack |
| plan-review | gstack and pstack |
| review | gstack, pstack and tstack |
| prove-it | pstack, mstack and gstack |
| research | gstack and Karpathy's autoresearch |
| wiki | Karpathy's llm-wiki |
| retro | gstack and pstack |

## What we did not take

- gstack's role-play reviewers ("CEO review").
- tstack's PR-merging autonomy. HAL never merges or publishes by itself.
- Large skill packs. They work against R7.
