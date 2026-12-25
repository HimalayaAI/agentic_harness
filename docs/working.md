# Checks and helper agents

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

When you correct how the agent writes code, it offers to save the correction as a rule (`rule_add`). The rule is kept only if it catches the example. In the TUI, `/verify` shows all of this. The details are in [findings/12](../findings/12-verification-pyramid.md).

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
