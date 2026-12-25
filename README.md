# HAL

An open-source research agent for your terminal, written in Rust. Connect your own ecosystem to it (model servers, other agent harnesses, MCP servers, data services) and do research through it. It remembers what it finds, including how to use each thing you connected. HAL runs on your own machines: alone on a laptop, or on-prem for a whole organization. Nothing is hosted for you and nothing phones home. Licensed under [Apache-2.0](LICENSE).

HAL owns a small agent loop on the Claude Messages API, and the same loop drives local models (Ollama, llama-swap, vLLM) through an OpenAI-compatible adapter. The design and the research behind every decision are in [`findings/`](findings/README.md); start with [`findings/00-execution-playbook.md`](findings/00-execution-playbook.md).

## Status: the MVP slice of every week in the build plan (findings/00 §12) is built

The table lists what exists; what each part deferred is in the playbook's status sections (§15–§25). Running it on-prem for an organization: [`docs/operations.md`](docs/operations.md).

| Area | State |
|---|---|
| Agent loop | Streaming. Parallel read-only tools, serial writes. Approvals, doom-loop detection, todo re-injection, budget stop, refusal handling, escalation hint for local models |
| Claude client | Raw HTTP + SSE (there is no official Rust SDK), API `2026-10-21`. Adaptive thinking, explicit effort, 1h system cache + automatic transcript cache, eager tool streaming, server-side compaction, retries with jitter. Thinking and compaction blocks are replayed verbatim |
| Local client | **Ollama is auto-tuned**: HAL reads the model architecture and GPU memory, picks the largest context that stays fully on the GPU, sets it on each request, checks the real load (`/api/ps`), shrinks the context on CPU spill or out-of-memory, and remembers per model and GPU. Other OpenAI-compatible servers (llama.cpp, vLLM) report their context window, and HAL fits each request into it. Chat-only fallback for models without tool support |
| Tools | `bash` (sandboxed), `read_file`, `write_file`, `edit_file` (read-before-edit and staleness checks), `todo_write`, `delegate` (helper agents). Searching goes through bash (`rg`, `find`, `git`); `grep` and `glob` tools take over when bash is off or unsandboxed. Results are capped, and overflow goes to `.hal/out/` |
| Sandbox | bubblewrap: read-only root, writable workspace, private `/tmp`, secrets masked, no network. **Egress proxy:** allowlisted domains (`network.allow` in your user config or `--allow-domain`) reachable through HAL's proxy; private and metadata IPs refused after DNS; a repo's own config can't grant network access |
| Local-model reliability | Per-model recipes (Qwen3: thinking off, vendor sampling, thinking on while a check fails), tool-argument repair, verify-before-done, harness-run `test_cmd` gate, unattended mode with `NeedsInput`, run facts (what actually changed and ran) beside the model's claims. See playbook §16 |
| Gateway (`hald`) | Virtual tokens, users/teams, monthly budgets with reserve/settle, micro-dollar ledger, Anthropic passthrough that injects the org key, invite-code login and **device login** (`hal login <url>` shows a code; approve it at `/console/device`), `hal admin`, a web console (askama + vendored htmx; CSRF on every change), **Cedar** policy decisions (`policies/hal.cedar`, override with `HALD_POLICY`), **session sync** (each session's log, line-keyed and idempotent, team-scoped, 30-day retention; `[sync] sessions = false` opts out), and **OTel** spans per request when `OTEL_EXPORTER_OTLP_ENDPOINT` is set (metadata only). Not yet: passkeys/Rauthy, WIF |
| Policy | ask / accept-edits / plan / auto. Auto skips questions inside the boundary (workspace edits, sandboxed commands) but still asks before crossing it (writes outside the workspace, unsandboxed or destructive commands). Hard denies (`rm -rf /`, `curl \| sh`, force push…), secret paths, session grants. Secrets files in the workspace (`.env`, `*.key`, `*.pem`…) always need a human. Headless runs turn every "ask" into a deny |
| Hybrid routing | A local session with Claude credentials gets a Claude lane. Requests are classed trivial / routine / hard / bulk by fixed rules. Hard tasks, 2 malformed tool calls, the same check failing twice, a loop, context beyond the local window, or `/claude` bring up "route up to Claude?": the reason, both lanes with cost, what leaves the machine, and once / this session / keep local / never for this repo. Claude starts from a compact brief, not the local transcript, and the task stays on Claude until it ends. Every decision is logged. See playbook §19 |
| Context fitting | For fixed-window backends, each request is trimmed to fit: old tool outputs are masked first, then old exchanges dropped, and the stored transcript is never changed |
| Sessions | Append-only JSONL per session. `--resume` rebuilds the transcript and answers dangling tool calls |
| TUI | Matches the design in `UI/hal-cli-ui` character for character: `hal-ui` ports the reference renderer (character grid, widgets, the yeti's 19 poses, the 3D logo boot) and all 38 screens, each tested cell by cell against grids exported from the reference code. The live app maps the agent loop's events onto a typed UI event bus: transcript blocks, a stage panel with the pose for the current tool, the permission card, the end-of-task card. Reflows below 112 columns, truecolor → 256 colours → `NO_COLOR`, `/yeti off`, `HAL_REDUCE_MOTION=1` |
| Evals | `hal eval` runs a fresh workspace per trial, deterministic checks, pass@1 and pass^k, run facts per trial, JSON results. 10 tasks, each validated to fail untouched and pass a reference fix |
| Guests | `hal admin user add x@uni.edu --role guest --days 14`, then `hal admin invite`. Guest accounts always end, logins last 8 hours with no refresh, and the org's Claude is off unless `hal admin user claude <email> on`. On the guest's machine: always sandboxed, no network, local models by default, their own Anthropic key goes straight to Anthropic (never the org), and 3 denials in a row or 20 in total end the session. See playbook §20 |
| Commons | Team findings in Postgres + pgvector (`hald`), used by the agent's `commons_search` / `commons_get` / `commons_save` tools when logged in. Every finding has a UUIDv7 id, a byte-exact body with its sha256 (saving the same body again returns the same id), a documented `context_hash`, pinned sources, and embeddings stored per (finding, field, model). Retrieval: exact context tier, then English + Nepali full text, trigram and vectors fused with RRF; each hit is REUSE, VERIFY or MISS by the nine rules of findings/06 §5.4. Forced row-level security, guests see only the org-wide shelf, secrets refused, injection quarantined, hash-chained audit log. See playbook §22 |
| Jobs | `hal jobs add nightly-eval --prompt … --repo <git url> --cron "0 2 * * *" --budget 2`, `hal jobs run|list|disable|inbox`, `hal attach <run>`. Runner machines (`hal runner`, a `runner`-role token) claim runs from a `SKIP LOCKED` queue, clone the repo and run HAL headless and sandboxed with nobody to ask; each run spends through a short-lived token minted for the job's owner, so budgets apply; results go to the owner's inbox. See playbook §23 |
| MCP | Local servers (a command) and remote ones (a URL, with an API key or browser sign-in), from `hal mcp add`, `/mcp` or `[mcp.servers.<name>]` in your user config (a repo can't add servers). `hal mcp trust <name>` pins each tool's name, description and schema; a tool whose definition later changes is blocked. Calls ask, and results are fenced as data |
| Claude Code bridge | `hal --engine claude-code` runs turns on the `claude` CLI: `--bare`, an empty strict MCP config, a per-session config dir, routed through the gateway (key from `apiKeyHelper` = `hal token`), with HAL's policy answering Claude Code's permission requests and the stream mirrored into HAL's UI and log. See playbook §24 |
| Self-improving loop | Sessions record structured outcomes; each team's nightly dream proposes playbook lines (checks that confirmed work in 3+ sessions), routing changes (routine tasks local at ≥80% over ≥30 tasks, automatic rollback under 70%) and Commons re-verifications. Admins accept them on the console's Review page; accepted lines go into the team's next sessions' cached system prompt |
| Releases | CI on every push (fmt, clippy as errors, the full suite on Postgres + bubblewrap); nightly capability evals when an API key secret is set; tagged releases build and minisign-sign `hal`/`hald` with a `latest.json` you can mirror; `install.sh` builds from source in a checkout, otherwise it and `hal update` install only from the manifest URL you configure (there is no built-in release server), and only binaries whose sha256 and signature match the key pinned in your config |

## First boot: plan, theme, accent

The first time you run `hal` on a terminal it shows the logo, then asks three things:

- **Plan.**
  - *Individual*: everything stays on this machine in a local database. There are no accounts and no restrictions.
  - *Organization*: you join your org's HAL server (`hald`, running on the org's own machines) with the invite link your admin sends you (`https://<server>/join/<CODE>`). Roles and what each role can use and see come from that server.
- **Dark or light.**
- **An accent colour.** The presets are turquoise, blue, violet, green, amber and rose, or any `#RRGGBB`.

Every choice is previewed live on the whole screen. Your answers go to `~/.config/hal/profile.toml`.

The two plans each keep their own connection and data, and switching never mixes them:

| Plan | Data | Credentials |
|---|---|---|
| Individual | `~/.local/share/hal/individual/` | none |
| Organization | `~/.local/share/hal/orgs/<server>/` (one folder per org) | `~/.config/hal/orgs/<server>/credentials` |

```bash
hal setup                                    # change anything, interactively
hal setup --mode individual                  # switch plans; the org connection is remembered
hal setup --mode organization --invite https://hal.acme.internal/join/ABCD-EFGH-JKLM
hal setup --theme light --accent violet
```

## Findings, skills and roles

**Findings** are what HAL has established and checked: measurements, analyses, decisions. The agent searches them before redoing work (`commons_search`) and offers to save new ones (`commons_save`; you approve the exact text). Both plans use the same identity and reuse rules (`crates/hal-findings`). An answer is reused without re-checking only when the question and context match exactly, it was verified, and the files it depends on haven't changed.

- *Individual*: a local SQLite store (`~/.local/share/hal/individual/findings.db`) with full-text search, plus optional embeddings from any OpenAI-compatible endpoint:

  ```toml
  # ~/.config/hal/config.toml (user config only)
  [findings]
  embed_url = "http://127.0.0.1:11434/v1"   # e.g. Ollama
  embed_model = "nomic-embed-text"
  ```

  ```bash
  hal findings list | search "question" | show ID
  hal findings verify ID --how "re-ran the benchmark"   # trust t3, pinned to this commit
  hal findings invalidate ID --because "dataset was wrong"
  hal findings lint     # contradictions, changed/missing sources, expired, never verified; changes nothing
  hal findings log      # the append-only ledger of every change
  ```
- *Organization*: the org server's Commons (shared, team-scoped, reviewed in the console).

**Connections** (`hal eco`) are the rest of your ecosystem: model servers (OpenAI-compatible, Anthropic, Ollama), other agent harnesses (Claude Code and Codex, run read-only), HTTP agents (OpenAI-chat or plain JSON) and read-only data services. Each plan keeps its own list in its config folder, with keys in a separate `eco.keys` (mode 0600, hidden from the sandbox).

```bash
hal eco add tarka --kind openai --url https://tarka.example/v1 --key - <<< "$KEY"
hal eco add laptop --kind ollama --note "GPU box"
hal eco add himmy --kind agent --url http://himmy.local/chat --protocol json --request-field message --response-field reply
hal eco add evals --kind data --url http://evals.local/api
hal eco test tarka        # verdict + what was learned (models, latency), pinned to the config's hash
hal eco list | models NAME | ask NAME "question" | remove NAME
hal --provider tarka --model some-model     # run HAL itself on a connection
```

In the TUI, `/eco` shows your connections and adds, tests and removes them.

**MCP servers** give HAL more tools. They can be programs on your machine or remote services:

```bash
hal mcp add linear --url https://mcp.linear.app/mcp    # remote, signs in with your browser
hal mcp login linear                                   # prints the link too; on a remote box, paste back the address the browser ends on
hal mcp add ci --url https://ci.example/mcp --key - <<< "$KEY"   # or --key-env VAR
hal mcp add notes -- npx -y some-mcp-server ~/notes    # runs on this machine
hal mcp list && hal mcp trust linear                   # read its tools, then let HAL use them
hal mcp logout NAME | remove NAME
```

`/mcp` does the same in the TUI. Keys and sign-ins are kept in `~/.config/hal/mcp-auth/` (mode 0600, hidden from the sandbox) and are sent only to the URL they were made for, over https or inside your own network. HAL refreshes sign-ins itself. Each call to a remote server asks first and names the host. If a server doesn't let apps register themselves, use an API key or `--client-id`; servers that need a client secret aren't supported.

In the TUI, `/model` opens the model picker: search, a Recent list, your favorites (`ctrl+f`), and every model grouped by provider (Claude when you have access, your local server, and each model-server connection). `ctrl+a` connects a new provider: you give it a name, the kind (OpenAI-compatible, Anthropic or Ollama), a URL and an API key. The key is masked on screen and stored like `hal eco add`. HAL keeps the provider only if it answers. The model you choose is used from the next message on.

A test's verdict holds only for the config it tested: change the URL, model or key and it becomes *unverified* until you test again. On the individual plan, what a test learned is also saved as a finding (checked by script, t2), so the agent knows how to use each connection. The agent gets `eco_list`, `eco_ask` and `eco_fetch`. Every answer from another system comes back fenced and labelled as a claim to check, not proof, and each call asks for your approval.

**Skills** are short playbooks the agent loads when a task calls for one. The built-in set comes from several open agent "stacks" ([findings/10](findings/10-agent-stack-principles.md)): investigate, plan-review, review, prove-it, research, wiki and retro. Add your own as `~/.config/hal/skills/<name>/SKILL.md` or `<repo>/.hal/skills/<name>/SKILL.md`. A skill can carry a `check:` command; its exit code is the verdict (0 pass, 77 unverified, 126/127 blocked, anything else fail), and it runs only in the sandbox. `hal skills` lists what's loaded.

**Roles** (organization plan). Admins decide what each role may use: every function is *on*, *off* (shown but refused, with the reason) or *hidden*. The built-in roles are admin, member, guest and runner, and admins can add their own:

```bash
hal admin role list | show NAME | functions
hal admin role add researcher --from member --description "no shell"
hal admin role set researcher tools.shell off
hal admin user role sita@example.org researcher
```

They can also do this on the console's **Roles** page. The server enforces its own functions on every request. The hal client drops tools a role can't use before the agent ever sees them, and keeps the role's last known grants so the limits still apply offline.

## Verification: what "done" means

HAL doesn't take the agent's word that a change works. After any turn that changed files, it runs the repo's own checks, cheapest first, and sends the first failure back to the agent:

1. **repo rules** (`.hal/rules.toml`): corrections made permanent, checked against the lines the change adds. This includes import bans per folder and, optionally, no new comments.
2. **static analysis** and 3. **tests** (`.hal/verify.toml`, plus `test_cmd`).
4. **feature proofs** (`.hal/features.toml`): for each feature the change touches, the command that proves it still works.
5. **runtime checks**: drive the real thing.

After `max_attempts` (default 3) the turn ends with "Not verified: … needs your review" instead of claiming success. The commands run only in the sandbox. Unattended runs (`-p` with `--yes` or auto mode, and org jobs) are refused in a repo with no checks unless you pass `--unverified`.

```bash
hal verify init          # writes .hal/verify.toml from the lint/test setup it finds
hal verify show          # the checks, in the order HAL runs them
hal verify run           # run them on your uncommitted changes
hal verify rule no-print --pattern 'print\(' --message "use logging" --path 'src/**'
```

When you correct how the agent writes code, it offers to save the correction as a rule (`rule_add`). The rule is kept only if it catches the example. In the TUI, `/verify` shows all of this. The details are in [findings/12](findings/12-verification-pyramid.md).

## Helper agents: `/batch`

`/batch <task>` (or `/summit`) asks the main agent to split a task into up to 4 independent parts and hand each to a helper agent; it then checks and combines their reports. The main agent can also do this by itself with the `delegate` tool.

- Each helper starts with only its brief, with the same permissions, and can't delegate further. They run in parallel, except on Ollama, where they take turns.
- The view shows what each helper has spent (tokens only, on a local model) and the session's running total.
- `tab` picks a helper and `ctrl+k` stops it; the others go on. On an approval prompt, `ctrl+k` stops the helper that asks. A stopped helper hands back what it has (Claude gets one short last call for that; a local model's last words and steps are used as they are), its changes stay, and the main agent is told not to start it again.
- A helper that changes files owns specific paths, and no two helpers can own the same file. The edit tools refuse anything else, and in the sandbox its commands can write only those paths and git-ignored build folders. Helpers without files only read.
- Approvals come one at a time and name the helper. "Allow for this session" covers the others too.
- With a session budget, helpers share at most 75% of what's left. One that runs out of steps still reports what it has.
- HAL runs the repo's checks on all their changes when the main turn ends.
- Org admins control it with the `agents` function ("Helper agents").

Helpers run on the main model unless you choose another one for those that only read, in `/settings` or your own config:

```toml
[helpers]                     # ~/.config/hal/config.toml only; ignored in a repo's config
backend = "anthropic"         # or "local", or provider = "<a hal eco connection>"
model = "claude-haiku-5-5"
```

With only `model`, they stay on the main model's server, and picking another model in `/model` turns the setting off for that session. Helpers that change files always keep the main model. If the helper model can't be used, HAL says so once and uses the main one. Your org role's rules for local models and connections apply. Job runs ignore this setting.

**Memory.** Before HAL loads a local model through Ollama, it checks that enough memory is free. If not, it unloads idle Ollama models, waits up to two minutes, and then says what is missing instead of loading it anyway. Ollama also keeps old prompts in RAM, up to 8 GB; when less than 3 GB is free, HAL loads the model afresh, which takes seconds and frees them (`local.memory_check = false` turns this off). Helpers on a cloud model run fewer at a time when memory is short.

Without bubblewrap, commands aren't limited to a helper's paths: they ask for approval as usual, and read-only helpers get no shell.

## Research runs: `/research`

`/research <goal>` improves something that has a number, unattended: accuracy, a loss, speed, size. HAL works out a scoring command with you and asks before starting. From the shell:

```bash
hal research start "Raise validation accuracy" --score "python train.py" --files train.py \
  --data data --gpu --rounds 20 --max-usd 5 --confirm "python eval_test.py" --hidden data/test
hal research list | show ID | stop ID | resume ID | forget ID
```

1. **Baseline.** The unchanged code is scored at least twice; the difference is the noise.
2. **Rounds.** A fresh agent makes one change in its own git worktree, knowing what was tried before. HAL, not the model, commits it and scores it in a second, clean worktree.
3. **Keep or drop.** A change is kept only if it beats the best score by more than the noise; winners are scored again first. Every attempt is recorded, failures too.
4. **Confirm.** `--confirm` scores the winner once on held-out data. `--hidden` keeps that data from the agent (it must be git-ignored, or history would show it).
5. **You merge.** The winner is on the branch `research/<id>`. Your checkout is never touched. On the individual plan the results are also saved as a finding.

A run ends when it reaches its rounds, budget or hours, when nothing has helped for `--patience` rounds, or when you stop it. `/research` alone shows every run. While one is going, it and `hal research show` say how far it is, for example "case 3 of 6, about 5 min left". The times come only from what this run measured, so there are none at the start.

- The scoring command prints `score: NUMBER`. The files it names are locked unless you list them yourself, as `train.py` is above. It runs in the sandbox, without your keys (`--env NAME` passes one) and without the network unless you add `--network`.
- Calls to MCP servers and connections need your approval, so an unattended run can't make them unless you name the tools with `--allow-tool`; `--tool-calls` caps the total.
- The budget counts models HAL knows the price of. For others, limit the rounds or hours.
- The scoring command runs the changed code, so a change could in principle cheat by printing a score. Read the diff before you merge.
- It needs a git repository and bubblewrap.

The rules come from Karpathy's autoresearch and [auto-hillclimb](https://github.com/interstellarninja/auto-hillclimb).

## Studies: `/study`

`/study <question>` answers an open question from sources, in the background; the answer appears in the session. From the shell:

```sh
hal study "How does this repo handle retries, and what does https://example.com/spec say about it?" \
  --allow-tool mcp__docs__search --allow-domain docs.rs --max-usd 1 --minutes 20
```

HAL splits the question, and for each part first opens the files that hold the question's own words. Then a fresh agent that can only read collects more evidence: files, read-only shell commands in the sandbox, your saved findings, pages, and the connection tools you name with `--allow-tool` (at most `--tool-calls` calls). HAL keeps every result word for word. The model then has to quote what it claims:

- **HAL looks up each quote in the source it names.** Only white space, the kind of quote marks and a first letter's case may differ, and what you see is the source's own text. If the model named the wrong source but the quote is in another one, HAL cites the one that has it. A claim without a quote HAL found is listed under "Not backed by a source".
- **Claims that don't bear on the question are set aside** and listed as that.
- **A second request checks each claim**, seeing only the claim and the quoted passage. A refused claim gets one more chance: HAL cuts it down to what its quote shows and checks it again, so "coffee lowers mortality" becomes "large studies found lower mortality among coffee drinkers". When a question is about something named after a person ("Naismith's rule"), a passage that never mentions it doesn't count, so namesakes don't slip in; neither do siblings (the "Quillon editor" is no evidence about the "Quillon parser"). What the passage doesn't support, or contradicts, is listed as that.
- **The answer uses supported claims only**, with numbered sources (path, line and commit, address, paper and page, command or tool). A matching file that no claim mentions is asked about on its own, because small models tend to drop what doesn't fit. Conflicts between claims are checked pair by pair and shown, and so are parts nobody answered. It says what it rests on (how many papers, from when, and whether only their abstracts were read), and when that is one source or on second-hand claims.

This proves that a quote exists, not that its source is right, and the check is itself a model's. So on the individual plan the answer is saved as an unverified finding; `hal findings verify` is yours. `ctrl+c`, or stop in the `/study` panel, keeps what is there. `hal study` lists studies, `--show ID` shows one. Limits: `--max-usd`, `--steps` (model calls), `--minutes`. A study started with `/study` uses the model HAL was started with, not one picked later with `/model`.

**Follow-ups.** `hal study --follow last "And downhill?"` (or a study's ID; in a session `/study --follow last …`) builds on an earlier study of the same folder. The model rewrites your question so it stands alone, from the earlier question only, and the answer shows how it was read. Papers and pages read before are used again; files that were cited are read again, as they are now. It searches online only if you say so again.

**A second model as checker.** By default the model that writes the claims also checks them. `--check-model claude-opus-5-5` (also `--check-backend`, `--check-provider`) gives the checking to another one, or set it for all studies:

```toml
[study]                       # ~/.config/hal/config.toml only; ignored in a repo's config
check_model = "claude-opus-5-5"
```

The checker is sent the claims and the passages quoted for them, nothing else. HAL says so when that means another server.

**How good is it?** `hal study --score` asks questions with known answers over made-up files and grades the results by code: facts found, wrong statements that got through, disagreements shown. It also tests the checker alone (`--only checks`, about 3 minutes on a small GPU) on 80 claims, most of them about [real abstracts](crates/hal-cli/src/study/score-papers.toml); 27 are held back, so no prompt was tuned on them. Scores are kept, so you can compare models, checkers and versions; `--times 3` evens out luck. `--score FILE.toml` uses your own questions, in the form of [`score.toml`](crates/hal-cli/src/study/score.toml).

**Web pages.** `web_read` reads one public https page as text, in sessions and studies. HAL asks once per site and shows the full address, because an address can carry data out. Unattended runs only reach sites given with `--allow-domain` (or `network.allow` in your user config); a study also reads addresses written in the question. Private, loopback, link-local and metadata addresses are refused after DNS and on every redirect, and a redirect to another site is asked for separately. It sends no cookies or keys, refuses addresses that carry what looks like a secret, and doesn't use a proxy. A page can be a PDF.

**Papers and web search.** `paper_search` looks in arXiv and OpenAlex, and `web_search` in the engine you choose. In a session HAL asks first and shows the words it would send, because they leave your machine. Studies search only when told to:

```sh
hal study --papers "How does slope change hiking speed?" --report slope.md   # also writes slope.bib
hal study --web "Who worked out Naismith's rule?"
hal study --show ID --report slope.md                                        # a report of an earlier one
```

- The model turns your question into one or two short searches, without seeing any of your files. The exact words are printed and listed with the answer.
- `--papers` reads the abstracts of the best matches and up to two full papers per part, from arXiv only. With `--full-text` it also looks for free copies elsewhere: first in Europe PMC, a public archive for the life sciences (tables included), then at the address OpenAlex gives, often a publisher's; many of those turn programs away. Papers are kept as text in `~/.cache/hal/papers` for a month. Quotes name the page. When a search finds almost nothing, HAL tries once more in other words. Studies of other animals or of machines than you asked about are left out when there are better ones. Papers marked as retracted are left out, and the answer says so. HAL also looks, in OpenAlex, at what the best paper cites and what cites it; that finds original work a search by words misses.
- `--web` reads the top three pages. Without setup it searches the English Wikipedia only. For the whole web, use your own SearXNG server (its settings must allow the `json` format) or a Brave Search key:

  ```toml
  [search]                      # ~/.config/hal/config.toml only; ignored in a repo's config
  engine = "searxng"            # or "brave", with the key in BRAVE_API_KEY
  url = "http://127.0.0.1:8888"
  ```

- `--report FILE.md` writes the answer, the quotes, what wasn't established, what was searched, and references with a BibTeX file. Code puts it together from the checked record; no model writes any of it, so it can't invent a reference. `FILE.docx` makes a Word file and `FILE.html` a web page that prints well. The `/study` panel does the same, and shows how far a running study is.
- `hal study --show last --source 2` shows source 2 with its quotes in the text around them. `--compare ID ID` lists what a later study found that an earlier one didn't. `--resume ID` goes on with one that broke off or ran out: parts that were finished aren't read again.
- OpenAlex works without a key, with a small shared daily limit; set `OPENALEX_API_KEY` for your own.

**PDFs** are read with `pdftotext` (package `poppler` or `poppler-utils`) in a sandbox of its own, without network or your files. That needs bubblewrap. `read_file` opens PDFs in the workspace too, and studies search them. Scanned pages have no text and can't be read.

## HAL improves itself: `/improve`

HAL practises on test cases and rewrites its **playbook**: a few short lessons added to its instructions, kept separately for each model. It works with hosted and local models.

```bash
hal improve start                       # evals/tasks here plus your own cases; 5 rounds, $5 at most
hal improve adopt ID                    # use the result (hal improve undo MODEL goes back)
hal improve list                        # lessons, your cases, runs (hal improve delete NAME removes a case)
hal improve case fix-parser --prompt "Fix the date parser" --check "pytest -q tests/test_dates.py" --commit HEAD~1
```

1. **Cases.** Each has a request and a command that checks the result. `hal improve case` makes one from work you just did, starting from the commit before it. Those that went wrong teach the most.
   HAL also offers one itself, after a turn whose check failed on its own changes and then passed, or that put right what you had called wrong ("no, that's wrong", "still fails"). `ctrl+s` or `/case` saves it; otherwise nothing is kept. See below.
2. **Held back.** Some cases are set aside, always the same ones, and only used for the final check.
3. **Rounds.** HAL reads what failed, writes a new playbook without tools or access to the cases, and runs the practice cases again. Lessons that name a file from a case are refused: that's an answer, not a lesson.
4. **Keep or drop.** A playbook is kept only if more cases pass than luck explains. One that fails a security case that passed before is dropped at once. With few cases only big gains count, so add more.
   Another model can write the lessons: `--coach-model claude-opus-5-5` lets Claude coach a local model (also `--coach-backend`, `--coach-provider`, `--coach-base-url`; `/improve` offers it when your backend is local and Claude is set up). HAL tries the coach before it starts, its cost counts against `--max-usd`, and if the text of failed practice tasks goes to a server the improved model doesn't use, it says so first.
5. **You decide.** `adopt` accepts only a playbook that did no worse on the held-back cases. On an organization plan the playbook is the team's, accepted in the console.

**Cases from your work.** In a git repo with the sandbox on, HAL notes the workspace's files at the start of each request, uncommitted and new ones included. It writes outside the repo and doesn't touch your index, stash or branches; no git hooks or filters run. Files that usually hold secrets (`.env`, keys), ignored files and symlinks are left out, and big repos (over 20,000 files, or 1,000 changed ones) are skipped. Before HAL offers a case, it runs the check in the background: it must fail on the files from before and pass on the finished ones, without your repo's folder in reach. So a check that needs ignored files, such as a virtual environment, gives no case. Tests the turn wrote are kept apart from the files HAL practises on, and the original repo is hidden during practice. Cases stay in `~/.config/hal/cases`; the snapshots go when the session ends. Your corrections are recognized in English only. To turn the offers off, use `/settings` or:

```toml
[improve]
offer_cases = false
```

The loop follows Palantir's [AutoResearch and the Fine-Tuning Ontology](https://www.palantir.com/assets/xrfr7uokpv1b/71GBpNOzMizxDnonP5d7ea/67a9967e58df7b8703269d0b60a33401/AutoResearch_and_the_Fine-Tuning_Ontology.pdf): held-back cases, thresholds set first, failures steering the next try, a person approving, real work adding cases. Theirs trains model weights; HAL changes only its instructions.

To run HAL on auto-hillclimb's own benchmarks, see [adapters/auto-hillclimb](adapters/auto-hillclimb/README.md).

## Build and run

```bash
./install.sh                         # from a checkout: builds hal + hald, installs to ~/.local/bin
hal doctor                           # backends, sandbox, paths

# Claude through your org's gateway (token from your admin)
hal login https://hal.example.internal hal_vt_...
# …or directly with a key
export ANTHROPIC_API_KEY=...
hal                                  # TUI
hal -p "fix the failing test"        # headless; answer on stdout, progress on stderr
hal -p "..." --json                  # one JSON event per line

# Local models (Ollama must have the model pulled first; --model takes an
# exact `ollama list` name, and is optional if only one model is pulled)
ollama pull qwen3:8b                    # once
hal --backend local --model qwen3:8b   # default URL http://localhost:11434/v1

hal --resume                          # continue the latest session here
hal eval --backend anthropic          # run evals/tasks, results in evals/results/
```

Useful flags: `--mode ask|accept-edits|plan|auto`, `--effort low..max`, `--budget 2.00`, `--no-sandbox`, `--allow-network`, `-C <dir>`, `--yes` (headless: approve prompts once each; hard denies still apply).

Config files are layered, with later ones winning: `~/.config/hal/config.toml`, then `<workspace>/.hal/config.toml`. A repository's file can describe the project (`test_cmd`, model names, context size) and make HAL stricter. It can't choose where your code and API keys are sent, or loosen the mode, sandbox, network or budget: HAL ignores those and says so.

```toml
backend = "anthropic"          # or "local"
mode = "accept-edits"
budget_usd = 5.0
[anthropic]
model = "claude-opus-5-5"
effort = "medium"
[local]
base_url = "http://gpu-01.internal:8080/v1"
model = "qwen3-coder"
# Optional; the context is auto-tuned to the GPU by default.
# num_ctx = 16384           # fix the context window
# max_ctx = 32768           # cap for auto-tuning (prefill time grows with context)
# kv_cache_type = "q8_0"    # match the server (OLLAMA_KV_CACHE_TYPE); ~2x the context of f16
# think = false             # turn off thinking for speed
[routing]                   # local primary + Claude credentials (findings/00 §6)
# enabled = false           # turn the Claude lane off
# auto = true               # follow the class table without asking (default: ask)
# routine_local = true      # keep routine tasks local
# claude_model = "claude-sonnet-5-5"
```

`hal doctor` prints the local plan, e.g. `ctx 18432 (on GPU, f16 KV) · fits RTX 4070 Laptop 7 GiB, limited by memory`. What HAL learns about each model and GPU is stored in `~/.cache/hal/local-calibration.json`.

Project instructions: put `HAL.md` (or `AGENTS.md` / `CLAUDE.md`) at the repo root. It goes into the cached system prompt.

## Gateway (`hald`)

```bash
# On a machine inside your network: postgres + hald + caddy. Fill in deploy/.env first.
cp deploy/.env.example deploy/.env
docker compose -f deploy/compose.yaml up -d --build
docker compose -f deploy/compose.yaml run --rm hald bootstrap --email you@example.org   # prints an admin token once

hal login https://hal.example.internal <admin-token>
hal admin team add nlp --budget 200          # USD per month
hal admin user add sita@example.org
hal admin team member nlp sita@example.org
hal admin invite sita@example.org --team nlp         # one-time code; they run `hal login <url> --invite CODE`
hal admin budget set --user sita@example.org 50
hal admin usage
```

**Web console:** `https://<gateway>/console`. Sign in with an admin token. It has five pages:
- **Overview:** spend per day, teams against their caps, top users.
- **Users:** add, budget, invite, disable.
- **Teams:** create, set caps, add members.
- **Tokens:** list and revoke.
- **Requests:** the per-request audit trail.

Invites mean an admin never sees a member's token: the member's own machine turns the one-time code into one.

Members never hold the Anthropic key: `hald` drops any credential the client sends and injects the org key. Each request reserves its worst-case cost against the user's and the team's monthly caps (in one transaction), then settles to the real cost from the response's usage. When a cap is used up, HAL pauses the turn with the reason instead of erroring.

## The UI

```bash
hal                     # the TUI (3D boot first on interactive terminals; --no-intro skips it)
hal demo 03             # any mockup, played through the real UI with the mock backend
hal demo all            # every screen: → / space next, ← back, q quits
hal yeti                # the mascot sheet, every pose animating
```

The design lives in `UI/hal-cli-ui` (mockups, the reference renderer and the spec), and the reference code is never edited. `UI/tools/export_grids.py` runs it and exports what each screen draws; `cargo test -p hal-ui` compares every screen and animation frame against those grids. Screens that have no live data yet (MCP, Commons, the Claude Code bridge, batch, skills, admin) open from their slash commands as clearly labelled previews with sample data.

Who may see what (roles, teams, sealed teams, guests) is decided in one place, `hal_ui::policy`, from `~/.hal/org/policy.toml`; see `crates/hal-ui/assets/policy.example.toml`.

## TUI keys

`enter` sends; while working, `enter` queues the message. `\`+`enter`, `alt+enter` or `ctrl+j` inserts a newline. `esc` interrupts. `shift+tab` cycles the mode. `ctrl+o` expands tool output and thinking. `/model` picks the model (`ctrl+f` favorite, `ctrl+a` connect a provider).

Slash commands that show your real data: `/skills` (what's loaded and from where), `/settings` (plan, models, privacy, file paths; also `ctrl+g`), `/commons [words]` (your findings, or a search of the org Commons), `/mcp` (servers and each tool's pin state), `/eco` (your connections and their last test), `/chiya` (an org's background jobs), `/admin` (an org's users and roles) and `/verify` (the checks HAL runs before a turn may end). `/effort low|medium|high|max` sets how hard Claude thinks. `/batch <task>` splits a task across helper agents, `/research <goal>` runs a scored research loop, `/study <question>` answers from checked sources, `/improve` tunes HAL on your own test cases, and `/case` keeps the last turn that taught HAL something as one (all below). `/pack` isn't built yet and says so. `hal demo` still plays the design mockups. `pgup`/`pgdn` scroll. `ctrl+c` twice, or `ctrl+d`, exits.

The panels are editable in place. `↑↓` selects a row, `←→` changes a choice (it saves at once), and `enter` edits a value, opens a row's actions or opens a form. Each change is written to your config, keeping your comments, and checked before it's saved. Then the panel reloads to show it. What you can change:
- `/settings`: theme and accent (applied at once), backend, effort (applies to the running session), local server URL, escalation to Claude, the session budget, the mode HAL starts in, sandbox, network, embeddings, and on the org plan session sync and switching plans.
- `/mcp`: add a local or remote server, sign in, trust its tools, remove it.
- `/eco`: add, test and remove connections.
- `/verify`: set up checks, add or remove checks, rules and features, and set the attempt count.
- `/commons`: mark a finding verified, or retire it.
- `/chiya`: run a job now, or stop its schedule.
- `/admin`: change someone's role.

Changes HAL can't apply to a running session (backend, sandbox) say "from your next session". MCP servers and connections don't need one: once you add, trust, sign in to or remove one, here or with `hal mcp` / `hal eco` in another terminal, HAL reconnects in the background, tells you what changed and uses it from your next message. "Allow for this session" ends for a tool whose server or connection changed. On hosted models a changed tool list costs one prompt-cache miss.

Approvals: `1` (or `enter`) allows once. `2` allows for this session, and the dialog shows the exact pattern being granted. `3` or `esc` declines; type first to tell HAL what to do instead.

## Layout

```
crates/
  hal-proto      message/event types; unknown blocks are kept verbatim
  hal-providers  Anthropic SSE client, OpenAI-compatible client, retry, pricing, mock
  hal-tools      tool registry and built-in tools, truncation, validation
  hal-sandbox    bubblewrap wrapper
  hal-policy     allow/ask/deny decisions, hard denies, grants, modes
  hal-core       agent loop, session log, prompts, events
  hal-tui        terminal UI
  hal-findings   what a finding is: identity hashes, reuse rules, secret/injection scan
  hal-cli        `hal` binary: CLI, headless, eval runner, config, login/admin, local findings store
  hald           control plane: tokens, budgets, ledger, gateway (axum + sqlx/Postgres)
deploy/          docker compose for hald (postgres, caddy)
evals/tasks/     eval tasks (task.toml + repo/ + hidden checks)
findings/        research and the execution playbook
```

## Tests

```bash
cargo test --workspace        # ~250 tests: SSE, replay, policy, sandbox + egress, tools, skills, findings, agent loop, TUI, gateway, roles
# Gateway tests need Postgres (they skip when HALD_TEST_DATABASE_URL is unset, and fail if it's set but down):
docker run -d --name hald-dev-pg -e POSTGRES_USER=hald -e POSTGRES_PASSWORD=hald -p 127.0.0.1:55432:5432 pgvector/pgvector:pg16
HALD_TEST_DATABASE_URL=postgres://hald:hald@127.0.0.1:55432/hald cargo test -p hald
cargo clippy --workspace --all-targets
```

The agent loop is tested against a scripted provider (`hal_providers::mock`). The real HTTP path was exercised end to end against a mock Messages API server: cache layout, thinking replay, append-only transcript, and 529 retry.

## License

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
