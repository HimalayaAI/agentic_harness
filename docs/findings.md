# What HAL remembers, and who may see it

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

**Skills** are short playbooks the agent loads when a task calls for one. The built-in set comes from several open agent "stacks" ([findings/10](../findings/10-agent-stack-principles.md)): investigate, plan-review, review, prove-it, research, wiki and retro. Add your own as `~/.config/hal/skills/<name>/SKILL.md` or `<repo>/.hal/skills/<name>/SKILL.md`. A skill can carry a `check:` command; its exit code is the verdict (0 pass, 77 unverified, 126/127 blocked, anything else fail), and it runs only in the sandbox. `hal skills` lists what's loaded.

**Roles** (organization plan). Admins decide what each role may use: every function is *on*, *off* (shown but refused, with the reason) or *hidden*. The built-in roles are admin, member, guest and runner, and admins can add their own:

```bash
hal admin role list | show NAME | functions
hal admin role add researcher --from member --description "no shell"
hal admin role set researcher tools.shell off
hal admin user role sita@example.org researcher
```

They can also do this on the console's **Roles** page. The server enforces its own functions on every request. The hal client drops tools a role can't use before the agent ever sees them, and keeps the role's last known grants so the limits still apply offline.
