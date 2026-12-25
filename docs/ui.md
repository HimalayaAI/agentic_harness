# The terminal UI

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
