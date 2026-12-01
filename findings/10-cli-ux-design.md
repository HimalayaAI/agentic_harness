# 10 · CLI/TUI UX & interaction design for HAL

Track: UX and interaction design. Rendering performance and framework internals are covered elsewhere.
Collected 2026-12-01. Anything not confirmed from a fetched page is marked **(unverified)**.
**Search budget note:** the shared WebSearch quota ran out partway through this track. Codex cloud, Cowork's panel, OpenCode details, Heroku colour rules, GitHub Primer CLI, 12-factor CLI, Textual and the mascots are therefore partly from prior knowledge and marked (unverified). Re-check them before quoting.

---

## 1. CLI design guidelines and terminal realities

### 1.1 Canon

| Source | Rules that matter for HAL |
|---|---|
| **clig.dev** (https://clig.dev/, fetched 2026-12-01) | Human-first. Primary output goes to stdout and messages to stderr. Check `isatty` on each stream separately. Disable colour when `NO_COLOR` is non-empty, `TERM=dumb`, or `--no-color` is passed. Show no animations when stdout is not a TTY. "Responsive is more important than fast": print something within **100 ms**. Prompt only when stdin is a TTY. Support `--no-input`. Every prompt needs a flag equivalent. Rewrite errors for humans, with the most important line last and red used sparingly. Scale confirmation to the danger: severe actions mean typing the resource name, or a `--confirm=<name>` flag for scripts, plus `--dry-run`. Never read secrets from flags or env vars; use a file or stdin. On Ctrl‑C, exit fast and say what a second Ctrl‑C will do. Design crash-only. Config precedence: flags > env > project > user (XDG) > system. |
| **Heroku CLI style guide** (https://devcenter.heroku.com/articles/cli-style-guide) | Topics are plural nouns and commands are verbs (`apps:create`). Flags are preferred over args. Prompts must be bypassable with flags. Action and spinner output goes to **stderr** ("out-of-band"), e.g. `Enabling maintenance mode for ⬢ myapp... done`. Use a few contrasting colours (magenta/cyan/blue/green/gray), with yellow and red reserved for warnings and errors. Output stays grep-parseable (table rows, not sectioned headers), with `--json` for `jq`. Adding output fields is fine; changing existing ones breaks users. |
| **NO_COLOR** (https://no-color.org/) | Applies when the variable is set and non-empty, whatever its value. User config or CLI flags **may override** it. It covers colour only, not bold or underline. |
| **12-factor CLI apps** (Jeff Dickey, 2017, medium.com/@jdxcode, returned 403) **(unverified, from memory)** | Great help (`-h`, `--help`, `help`). Prefer flags to args. Show `--version`. stdout/stderr discipline. Errors carry codes, instructions and a debug path. Be fancy only on a TTY. Prompt only when TTY. Use tables, be fast, encourage contributions, follow XDG. |
| **GitHub CLI / Primer CLI guidelines** (primer.style redirect resolved to a 404) **(unverified, from memory)** | Glyphs `✓` (success, green), `X`/`✗` (fail, red), `!` (warning, yellow), `-` (neutral). Pair state with a symbol, never colour alone. Lowercase sentence-like messages. In non-TTY mode `gh` prints machine-readable tab-separated output with no truncation. Every interactive prompt has a flag equivalent. |

### 1.2 Terminal capabilities (design for the lowest common denominator, then enhance)

- **Colour.** Detect truecolor through `COLORTERM=truecolor|24bit`, or more reliably with a DECRQSS round-trip. ssh and sudo do not forward `COLORTERM` by default. tmux has truecolor from 2.2. Apple Terminal.app supports truecolor only from macOS 26 Tahoe, and many Windows SSH clients (PuTTY-likes, Termius, Hyper) do not. Fall back to 256 colours and then 16 (https://github.com/termstandard/colors). **HAL brand colours must degrade to ANSI-16 roles** (accent, ok, warn, err, dim). Claude Code's theme set includes `dark-ansi`, `light-ansi` and **daltonized** presets for the same reason (https://code.claude.com/docs/en/terminal-config).
- **Unicode width.** Terminals disagree on emoji width. 🧑‍🌾 measures 2 cells in Ghostty, WezTerm, iTerm and Contour, 4 in Kitty, tmux, Alacritty, GNOME and Warp, **5 in Windows Terminal** and **6 in Terminal.app**. tmux and its host terminal can disagree with each other. The remedies are mode 2027 (rarely supported) or a `CSI 6n` cursor-position probe (Mitchell Hashimoto, 2023-10-02, https://mitchellh.com/writing/grapheme-clusters-in-terminals). → **Never put ZWJ emoji or VS16 sequences in layout chrome.**
- **Complex scripts (Devanagari, Nepali).** Terminals render codepoint by codepoint on a 1-char = 1-cell grid, so conjuncts and matras overflow or misalign. wcwidth miscounts clusters, and when the app and the terminal disagree the cursor drifts and text gets overwritten. Kitty and foot support **OSC 66 text-sizing** (the app declares the cell width). Ghostty has OSC 66 in progress, and its claimed 1.3 complex-script improvements did not help Indic scripts in the author's testing. tmux inside Kitty can block OSC 66. Proposed standards (Unicode TCSS, mode 2027) are stalled (Santhosh Thottingal, 2026-03-22, https://thottingal.in/blog/2026/03/22/complex-scripts-in-terminal). Ubuntu users report Tilix breaking Devanagari ligatures (https://discourse.ubuntu.com/t/ubuntu-budgie-24-04-tilix-terminal-not-rendering-devanagari-ligatures-correctly/60599). Konsole and mlterm reportedly have CTL support **(unverified)**.
- **Inline graphics, for a pixel yeti or browser preview thumbnails.**
  - **Kitty graphics protocol:** Kitty, Ghostty, WezTerm.
  - **Sixel:** Windows Terminal ≥ 1.22, VTE ≥ 0.76, Konsole, mlterm, foot. Kitty and Ghostty do not support Sixel.
  - **iTerm2 OSC 1337:** iTerm2, WezTerm, mintty.
  - **tmux:** passes only Sixel, and only when built with `--enable-sixel` and `allow-passthrough on`. Kitty images work in tmux only through Unicode placeholders. Zellij is Sixel-only.
  - Sources: yazi docs, Ghostty discussion #2496 (https://yazi-rs.github.io/docs/image-preview, https://github.com/ghostty-org/ghostty/discussions/2496). Secondary sources disagree, and WezTerm's Sixel support is unclear.
  - → **A half-block (`▀▄`) truecolor cell sprite is the universal path. Native image protocols are an optional enhancement only.**
- **Keyboard.** Shift+Enter works without setup in Ghostty, Kitty, iTerm2, WezTerm, Warp and Windows Terminal ≥ 1.25. VS Code, Cursor and Zed need a keybinding written to their config. gnome-terminal, older Windows Terminal and JetBrains cannot do it at all, so Ctrl+J and `\`+Enter must always work. On macOS, Option shortcuts need "Option as Meta". Inside tmux, `extended-keys` and `allow-passthrough` are required (https://code.claude.com/docs/en/terminal-config).
- **Notifications.** Ghostty, Kitty and iTerm2 accept OS-notification escapes; iTerm2 needs its alerts enabled first. Other terminals get a BEL, or nothing. **OSC 7501 Program Status Protocol** lets the terminal show per-tab working/waiting/done state. The tab title can carry a status glyph as a fallback. Inside tmux, passthrough is needed (same source).
- **Alternate screen vs. scrollback.** Fullscreen alt-screen rendering fixes flicker and keeps memory flat. The cost is that native Cmd+F, tmux search and copy-on-select stop working, so the app has to rebuild search (`Ctrl+O` then `/`), dump the transcript to scrollback (`[`), open it in `$EDITOR` (`v`) and handle copy over OSC 52. Mouse capture is "the most common friction point, especially over SSH or inside tmux", so there must be an opt-out (`DISABLE_MOUSE`). iTerm2 `tmux -CC` is incompatible. tmux ≤ 3.6 lacks synchronized output. Windows Terminal/ConPTY needs full repaints (https://code.claude.com/docs/en/fullscreen). The flicker fix is described as a long-running pain point (steipete, https://steipete.me/posts/2025/signature-flicker; issue mirrors such as https://claudeissues.com/issue/10835-bug-terminal-scrolling-infinite-loop-or-uninterruptible-high-speed-scrolling-bug and https://claudeissues.com/issue/9935-excessive-scroll-events-causing-ui-jitter-in-terminal-multiplexers-4-000-6-700-s).

### 1.3 Accessibility in terminals

- **Problem statement.** xogium.me, 2026-01-05 (https://xogium.me/the-text-mode-lie-why-modern-tuis-are-a-nightmare-for-accessibility): "text mode" is not accessible. Canvas-style TUIs (Ink, Bubble Tea, tcell) jump the hardware cursor around, redraw constantly and run spinners and timers, which floods Speakup and NVDA with noise. Large histories can lag keystroke echo by up to 10 s in Ink. gemini-cli accessibility issues #3435 and #11305 were left open. The post recommends linear output, a single focus area, scrolling regions, and the ability to suppress status updates.
- **Reference implementation: Claude Code screen-reader mode** (https://code.claude.com/docs/en/accessibility)
  - **Turning it on.** Opt-in through a flag, an env var or the user setting. *Project settings cannot enable it.* The first line confirms the mode, e.g. `[Screen Reader Mode: on via flag]`, followed by a 3 s quiet period before the prompt.
  - **What it renders.** Plain linear text: no box drawing, no colour-only cues, no redraws, static spinners. Tables become `Header: value` sentences. Diffs are `+`/`-` lines.
  - **Searchable labels.** `you:`, `claude:`, `thinking:`, `tool:`, `tool error:`, `error:`, `warning:`, `Permission Required:`, `Cost:`.
  - **Menus.** Become **numbered lists** with a `Select with numbers` prompt. Yes/no prompts take a typed `y`/`n`.
  - **Announcements.** Mode changes are announced once (`[plan mode on]`). Deleted words are announced. The BEL rings on reply done, prompt waiting, and any tool that ran longer than 5 s.
  - **Navigation.** OSC 133 marks give jump-to-prompt.
  - **Other settings.** `prefersReducedMotion`, a cursor that stays visible for magnifiers, and daltonized themes.
  - **Known gaps.** The mode is not auto-detected, and attached background sessions still use the alt-screen.
- Gemini CLI reportedly ships a `--screen-reader` flag **(unverified; secondhand via https://claudeissues.com/issue/11002-feature-add-a-screen-reader-mode-for-better-accessibility-with-nvda-and-jaws)**.

---

## 2. Agent-CLI interaction patterns

### 2.1 Claude Code (the reference HAL's bridge mirrors)

Source: https://code.claude.com/docs/en/interactive-mode unless noted. All verified 2026-12-01.

- **Input.** `/` for commands and skills, `!` for shell mode (output goes into context), `@` for file mentions, `:` for emoji shortcodes, `?` on empty input for the shortcut panel.
  - Pastes over 800 characters or 3 lines collapse to `[Pasted text #1 +120 lines]`.
  - `Ctrl+G` opens `$EDITOR`. `Ctrl+S` stashes the draft. `Ctrl+_` undoes input. Optional vim mode.
  - Images paste in as `[Image #N]` chips.
- **Interrupt and rewind.**
  - `Esc` stops mid-turn, keeps the work done so far, and sends queued messages next.
  - `Esc Esc` on an empty prompt opens **rewind**: restore code+conversation, conversation only, or code only; "summarize from here/up to here" with optional guidance; or "never mind".
  - Snapshots cover the last 100 checkpoints and survive resume.
  - Limits: Bash-only file changes and background-subagent edits are **not** tracked, and a restore can clobber external edits (https://code.claude.com/docs/en/checkpointing).
- **Ctrl‑C / Ctrl‑D.** Interrupt, then clear input, then a second press exits. Ctrl‑D needs a second press within 800 ms.
- **Modes (`Shift+Tab`).** Manual → acceptEdits → plan → (bypass) → auto. The current mode is announced and colour-accented (plan, autoAccept and bash border tokens).
  - The plan-approval prompt offers: "Yes, and use auto mode", "Yes, manually approve edits", "No, keep planning", and `Ctrl+G` to edit the plan first (https://code.claude.com/docs/en/permission-modes).
- **Permission prompt options.** Once / session-scoped ("…for this session") / "Yes, and switch to auto mode" / reject with feedback. `Tab` on Yes or No opens a comment field so the answer carries guidance.
  - Out-of-project reads get a four-way choice: allow from now on / allow this time / block from now on / block this time.
  - Protected paths (`.git`, `.claude`, shell rc files, `.mcp.json`…) always prompt; allow rules cannot pre-approve them.
- **Queued messages and steering.** `Enter` while Claude works queues the message, shown grey until consumed.
  - A queued message is delivered **between tool calls in the same turn**.
  - Commands wait until the turn ends.
  - `Ctrl+Enter` sends now, moving running work to the background when possible.
  - `Up` takes queued text back for editing.
  - Settings commands (`/model`, `/effort`, `/fast`) apply immediately, with stated semantics for when they take effect.
- **Visibility.**
  - `Ctrl+O` opens the transcript with timestamps and model per message, expands collapsed lines (e.g. `Called slack 3 times`), and supports `/` search, `n`/`N`, `{`/`}` prompt jumps, `[` dump to scrollback and `v` open in editor.
  - `/focus` shows only the last prompt, one-line tool summaries with diffstats, and the final answer.
  - `Ctrl+T` toggles the **task checklist** (up to 5 visible; persists across compaction).
  - `/tasks` shows background shells and subagents.
  - `Ctrl+B` backgrounds the running Bash command or agent.
  - `/diff` opens a side panel that accumulates changes as they happen.
- **Status line.** A user script receives JSON on stdin (model, cwd, git worktree, context_window, cost, rate_limits incl. five_hour/seven_day, prompt_cache hit_ratio and miss causes, effort, PR) plus `COLUMNS` and `LINES`. Updates are event-driven and **debounced to 300 ms**, with an optional refresh interval. The right side of the row carries system toasts (MCP errors, context-low) (https://code.claude.com/docs/en/statusline).
- **Session recap.** After at least 3 minutes away with the terminal unfocused and at least 3 turns, a one-line recap of up to 400 characters appears, generated in the background.
- **Usage limits.** On a usage-limit stop, Claude waits and auto-continues, and the footer shows the reset time.
- **Agent view** (`claude agents`, research preview, https://code.claude.com/docs/en/agent-view)
  - **Rows.** One row per background session, grouped *Pinned / Ready for review / Needs input / Working / Completed*. Row summaries come from a cheap model and update mid-turn. A PR badge is coloured by PR state.
  - **Status.** Animated = working, yellow = needs input, dim = idle, green = done, red = failed, grey = stopped. Glyph shapes distinguish states for colour-blind users.
  - **Keys.** `Space` peeks and replies without attaching. `Enter`/`→` attaches. `←` on an empty prompt detaches and backgrounds; the footer then shows `← N agents` / `← N done`. Double-press `Ctrl+X` to stop or delete.
  - **Dispatch and notifications.** Typing a prompt dispatches a new session into its own **git worktree**. The tab title shows the waiting count. Notification hooks fire `agent_needs_input` / `agent_completed`.
  - **Finishing.** Sessions commit and push, may open a draft PR, and never push to main.
- **Subagents.** Background subagents surface their permission prompts in the main session. Each subagent gets one of 8 named colours so its lines stand out in the transcript (https://code.claude.com/docs/en/sub-agents, https://code.claude.com/docs/en/terminal-config).
- **User reactions**
  - **Praise:** the speed of Esc-interrupt-and-redirect, rewind, and auto mode cutting prompts.
  - **Complaints:** flicker and scroll-jump across many issues (fixed by the fullscreen renderer, but that broke native selection and search for some users, see §1.2), permission fatigue (§3), and mouse capture over SSH and tmux.

### 2.2 Other harnesses

| Tool | Notable UX (source) | Reactions / lessons |
|---|---|---|
| **Codex CLI** | `/permissions` (what Codex may do), `/model` (model + reasoning effort), `/status`, `/review` (uncommitted, commit or base branch; non-mutating), `/init` → AGENTS.md. `codex resume` picker scoped to the repo, with search. `--image` and image paste. `--search` live web search shown in the transcript. Composer shows "**100% context left**". Users can "steer the active turn" (https://learn.chatgpt.com/docs/codex/cli). Approval presets Read-only / Auto / Full Access; `Esc Esc` to backtrack and edit an earlier message **(unverified)**. | The "% context left" framing is clearer than raw tokens **(opinion)**. In Trajectory Labs' injection eval, GPT‑5.6 Sol succeeded on 5.83% of injection attempts in Codex Auto-review mode vs 19.03% in Full Access (https://claude.com/blog/auto-mode-default-in-claude-code). |
| **Gemini CLI** | `Shift+Tab` cycles default/auto_edit/plan (plan is skipped while busy). `Ctrl+Y` toggles YOLO. `Ctrl+O` expands blocks. `Ctrl+T` shows the full TODO list. `Tab Tab` toggles minimal vs full UI. `Ctrl+G` opens the prompt or plan in an editor; `Ctrl+X` adds collaborative comments on a plan. **`Tab` queues the prompt**. `Esc Esc` rewinds (https://geminicli.com/docs/reference/keyboard-shortcuts). `/restore` needs checkpointing enabled. | Strong accessibility criticism of its Ink-based rendering (xogium). A one-key YOLO toggle is convenient but makes high-risk mode easy to enter. |
| **OpenCode** | Leader key `Ctrl+X` with a 2000 ms timeout; keybinds configurable in `tui.json` (https://opencode.ai/docs/keybinds). `Tab` switches build/plan agents; `/undo` and `/redo` work on snapshots; `/share` makes a link **(unverified)**. | Leader chords avoid collisions with readline but are less discoverable. |
| **Amp** | A command palette replaced slash commands (2025-10-28). "Look Ma, No Flicker" TUI (2025-09-02), full rebuild (2026-05-06), **sidebar removed** (2026-08-27; reasons not stated). Shift+Enter queue (2025-06-26), `/queue` (2025-08-18), messages steer sooner (2026-09-08). **Handoff replaces compaction**: move to a new thread with distilled context (2025-10-23, 2026-01-13). Agents panel (2026-01-09). Public thread sharing ended (2026-06-02); workspace sharing remains. "The Dial" low/med/high/ultra replaced smart/rush/deep (2026-07-09). "Explain Usage" answers where tokens went (2026-08-21) (https://ampcode.com/chronicle). | The sidebar removal suggests persistent side panels did not earn their space **(inference)**. Handoff is a cleaner mental model than opaque auto-compaction. |
| **Aider** | `/ask`, `/code`, `/architect` modes. `/add` and `/drop` for files in context. `/tokens`, `/diff`, **`/undo` = revert the last aider git commit**, `/copy`, `/web`, `/voice`. `Ctrl‑X Ctrl‑E` opens the editor; `--vim` for vi keys (https://aider.chat/docs/usage/commands.html). Auto-commits every edit by default **(unverified)**. | Git as the undo substrate is simple and trusted. An explicit file context set is predictable but manual. |
| **Crush (Charm)** | Permission popup: **allow once / allow for session / deny**. Provably read-only bash (`ls`, `git status`) is auto-allowed. `--yolo`. `Ctrl+P` palette, `Ctrl+L` model picker mid-session (context kept). Session picker shows busy or attached-elsewhere. Live-preview theme editor (https://github.com/charmbracelet/crush, https://next-docs.charm.land/crush/using-crush/permissions.html). | Praised as "glamorous" and polished. The New Stack judged the project and TUI not yet mature (https://thenewstack.io/?p=22797440). |
| **Warp** | Agent mode vs terminal mode in one surface. Conversations are made of blocks. Prompt queueing. **Context indicator appears past 20% and turns red near the limit**, with a breakdown (system, tools, history). Auto-summarize. New conversation after a shell command, 3 h idle or a topic shift. **Exiting a running agent requires confirmation within about 2 s** (https://docs.warp.dev/agents/using-agents). | Progressive disclosure of context: hidden until it matters. |
| **Cowork** | Shows "each step: the files it opens, tools it uses, and choices it makes". Optional plan-first; "Redirect, or stop anytime". "**Deleting anything needs your approval**". Asks per app for computer use. Hand off desktop → phone (https://claude.com/blog/cowork-research-preview). A dedicated right-side progress checklist plus artifacts/context panel **(unverified)**. | Non-developer audience: approval reserved for deletion and significant steps, not every tool call. |

### 2.3 Cross-tool consensus (the de-facto standard HAL should not fight)

- **Muscle memory:** `Esc` = stop, `Esc Esc` = rewind/clear, `Shift+Tab` = cycle autonomy mode, `Ctrl+O` = expand/transcript, `Ctrl+T` = todo list, `Ctrl+G`/`Ctrl+X Ctrl+E` = external editor, `Ctrl+R` = history search, `?` = help.
- **Composition:** queue-while-working is standard; Enter queues, with a send-now variant. Tool calls are collapsed to one line with expand-on-demand. The todo list lives near the input, not in the scroll.
- **Permissions:** Once / Session / Deny+feedback is the convergent prompt; persistent rules live in a settings command, not in the prompt.
- **Context:** shown as "% left", progressively disclosed.

---

## 3. Human-oversight UX research

- **Rubber-stamping is measured, not hypothetical.**
  - Users approve **93%** of manual permission prompts (Anthropic engineering, 2026-03-25, https://www.anthropic.com/engineering/claude-code-auto-mode).
  - Later data puts it at **97%**, and users **reject 39% of plans but only 3% of individual permission requests** (claude.com blog, 2026-08-07, update 2026-10-22, https://claude.com/blog/auto-mode-default-in-claude-code).
  - In a 1,053-tester controlled study, **humans caught 13.6% of dangerous commands while the classifier caught 89%**, and human block rates *fell* over longer sessions.
  - In production, 6.3% of manually approved sessions contained an unrequested harmful action vs 2.4% in auto mode.
  - → **Per-call prompts are a weak control. Plans are where human judgment actually engages.**
- **Sandboxing reduces prompts by 84%** (Anthropic, 2025-10-20, https://www.anthropic.com/engineering/claude-code-sandboxing). Filesystem and network boundaries let the agent act freely inside them; only crossing a boundary (a new domain, a path outside the tree) prompts. Both kinds of isolation are needed.
- **Auto-mode classifier UX** (2026-03-25 post)
  - Two stages: a fast filter, then chain-of-thought.
  - The classifier sees user messages and tool calls only, not the agent's prose, so it judges actions rather than justifications.
  - **A block returns to the agent as a tool result**, telling it to find a safer path. A false positive costs about one retry.
  - **Escalate to the human after 3 consecutive or 20 total denials.** In headless mode the run terminates instead.
  - Published error rates: 0.4% false positives, 17% false negatives on real overeager actions, called "the honest number".
  - Hard-deny rules (e.g. exfiltration) cannot be classifier-approved.
  - Admins can set `defaultMode` or `disableAutoMode`.
- **Practitioner reports** (secondary):
  - Fatigue drives people to the skip-permissions flag (https://spin.atomicobject.com/permission-fatigue-claude-code/, https://rajiv.com/blog/2026/03/31/stop-asking-me-configuring-claude-code-permissions-for-uninterrupted-flow/).
  - Each "don't ask again" adds one allowlist entry, so trust accretes one approval at a time.
  - Compound shell commands still prompt even when every part is allowed.
- **Progressive trust patterns observed:**
  - Session-scoped grants (Crush, Claude).
  - Mode ladder Manual → acceptEdits → auto (Claude) and default → auto_edit → YOLO (Gemini).
  - Provably read-only commands auto-allowed (Crush, Claude).
  - Protected paths that always prompt (Claude).
  - Admin-pinned ceilings (managed settings).
- **Explaining risk.** No fetched source shows a "risk rationale" line in prompts. Claude shows the exact command or diff plus the scope of the grant. → For HAL, **show what, where, reversibility and the grant scope in words**. Avoid adjectives.
- **Undo beats confirm.**
  - Checkpoint-based rewind (Claude) and git-commit-based `/undo` (Aider) let users approve quickly because mistakes can be reversed.
  - Rewind limits must be shown honestly: Claude Code documents that bash- and subagent-made changes are not restored.
  - GitHub keeps a 90-day restore window for some deleted repos (https://docs.github.com/en/repositories/creating-and-managing-repositories/deleting-a-repository).
- **Long tasks:**
  - Todo or checklist (Claude, Gemini, Cowork).
  - One-line live summary per agent from a cheap model (agent view).
  - Recap on return (Claude).
  - Terminal and OS notifications when input is needed or work is done, plus the bell for screen readers.
  - Auto-continue after limits, with the reset time displayed.
- **Honesty about failure:**
  - Show denials and blocks as first-class events, not swallowed retries.
  - Rewind is labelled "No code restore" where no checkpoint exists.
  - Fallback-model switches are a labelled `warning:` line.
  - Publish miss rates.
  - HAL should label escalations (local → cloud), fallbacks and partial results explicitly.

---

## 4. Multi-agent and parallel UX

- **Claude Code agent view** (above) is the most complete public terminal design:
  - State-grouped rows, a cheap-model one-line summary per row, peek-and-reply without attaching, attach/detach with `←`/`→`, a dispatch box, worktree-per-agent, PR badges, a tab-title count and notification hooks.
  - Subagents of a session do not get their own rows, which keeps the list at the level of the user's intent.
- **Background tasks.** `Ctrl+B` moves the running tool or agent to the background. `/tasks` lists shells and agents. `Ctrl+X Ctrl+K` stops all background subagents (double-press confirm). Queued messages travel with a backgrounded session.
- **Amp.** Agents panel (2026-01-09). Subagents (oracle, librarian) are summoned by name in prose. **Cross-client:** a CLI thread can be continued from the web (https://ampcode.com/chronicle).
- **Codex cloud.** Tasks list with status, multiple attempts per task, diff review → PR or apply locally (`codex apply`) **(unverified; the doc URL returned 404)**.
- **Cowork.** Large jobs are "split into chunks that run together", and progress is shown step by step (https://claude.com/blog/cowork-research-preview). Panel specifics are **(unverified)**.
- **Design takeaways for "sherpas":**
  1. Group by *what the user must do* (needs input > ready for review > working > done), not by spawn order.
  2. Give each agent a colour **and** a glyph or name.
  3. One line per agent while running; detail on demand.
  4. Route every child's permission prompt to the single foreground prompt queue with the child's name.
  5. Use a worktree per write-capable agent, with a merge/review step at the end ("summit").
  6. One stop-all key with double-press confirm.

---

## 5. Admin / IAM: terminal vs web

**When a TUI is the wrong tool** (synthesis; general UX knowledge, **unverified** as research claims):

| Better in TUI | Better in a web console |
|---|---|
| Self-service: view my keys, usage, budget, limits; request access; accept an invite | Bulk tables (users × roles × teams), sort, filter, multi-select, CSV export |
| An operator doing a single quick action from where they work (`hal admin key issue --user x`) | Role/permission **matrices**, policy diff and review, audit-log browsing with time-range filters |
| Approving a request inline when a notification arrives | Charts: spend, telemetry, latency trends (`/budgets` can show a sparkline; deep analytics belong on the web) |
| Scriptable admin via flags or `--json` (clig: every prompt has a flag) | SSO/OAuth/SAML setup, guest invite links, sharing links that non-developers open |
| | Managers, finance and security staff who don't live in a terminal |
| | Screen-reader users: web a11y tooling is mature; TUI a11y is not (§1.3) |

→ **HAL keeps the CLI admin verbs scriptable and adds a thin web console for matrices, audit, analytics and guests.** The TUI admin screens become read-mostly summaries with deep links (OSC 8 hyperlinks) to the web page.

**Display-once secrets in a terminal.**
- Anything printed lands in scrollback, tmux history, `script`/asciinema recordings and screen-share. GitHub's PAT docs recommend minimal scopes, an expiry (default 30 days in URL pre-fill), owner approval for org tokens, and removal of classic tokens unused for a year (https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens). The fetched page did *not* state the "shown once" rule; it is common practice **(unverified)**.
- HAL pattern:
  1. Default to **write to a 0600 file or the OS keychain**, or `--stdout` for pipes.
  2. When shown interactively, render on the alt-screen (not scrollback) with the key masked except the prefix and last 4. Offer `c` (copy via OSC 52 or the native clipboard, with a toast naming the path, as Claude Code does) and `r` (reveal while held). Require `Enter` to acknowledge "I've stored it", then clear.
  3. Use a recognisable prefix (`hal_sk_…`) for secret scanning, like GitHub's `ghp_` **(unverified)**.
  4. Never accept keys through flags or env (clig); read API keys through a masked prompt or stdin.

**Destructive confirmations (tiered, per clig):**
- **Mild** (revoke my own session): no prompt, plus undo toast.
- **Moderate** (remove a member from a team): y/N with a consequences line.
- **Severe** (delete a team, revoke an org-wide key, purge a Commons entry): **type the name** (GitHub repo-delete pattern: separate "I understand the effects" step, then type the name, https://docs.github.com/en/repositories/creating-and-managing-repositories/deleting-a-repository), `--confirm=<name>` for scripts, `--dry-run`, and soft-delete with a restore window where possible.
- **Never put a destructive option first or default.** Never make `Enter` alone confirm a severe action.

---

## 6. Delight, brand, i18n

- **Mascots** (all **unverified**, general knowledge): Claude Code's welcome mascot "Clawd"; GitHub's Octocat (originally stock art by Simon Oxley); the Go gopher (Renée French). They work as **identity in low-stakes surfaces** (welcome, empty states, docs, swag, error pages), not as chrome that competes with work output. Crush leans into "glamorous" brand and themes and gets praise for polish alongside "not yet mature" critiques (§2.2).
- **When animation helps vs annoys** (synthesis):
  - **Helps:** proof-of-life during waits (clig: respond within 100 ms), state transitions (working → needs input), first-run delight.
  - **Annoys:** a startup delay on every launch, motion while reading, redraw-induced flicker (the most-complained-about Claude Code issue class), screen-reader noise, SSH latency.
- **Startup and motion budget:** never block input. Accessible tools expose `prefersReducedMotion` (Claude) and gate animation on TTY (clig).
- **Personality in copy:** spinner verbs and whimsy are fine in the *spinner*. Errors, permission prompts and admin flows must be plain. Amp, Crush and Claude keep prompts literal (observed).
- **Nepali/Devanagari:** see §1.2. Practical rules:
  - Allow Devanagari in **flowing prose** (model output, Commons entries), where misalignment only affects the tail of a line.
  - **Ban it from fixed-width layout** (tables, boxes, columns, status line, the input box when the cursor must be exact) unless the terminal supports OSC 66 (Kitty, foot) *and* HAL is not inside tmux.
  - Measure with grapheme clusters, and verify with a `CSI 6n` probe where cheap.
  - Offer romanised labels (`HAL_LANG=ne-Latn`) and put localised admin UI in the web console, where HarfBuzz shaping just works.
  - Test terminals: Kitty, WezTerm, Ghostty, GNOME/VTE, Windows Terminal, Terminal.app, inside and outside tmux.

---

## → HAL UX spec

### A. Interaction principles (10)

1. **Prompt is king.** The input box is always live, even during the boot animation, streaming and sherpa runs. Typing never waits. Enter while busy **queues**, and the queued message is delivered between tool calls.
2. **Esc always stops; nothing is lost.** Esc interrupts and keeps partial work. Esc Esc rewinds. Every turn is checkpointed. State clearly what rewind cannot undo (bash side effects, remote calls, sherpa worktrees until merged).
3. **The plan is the approval unit.** Users actually reject plans (39%) but rubber-stamp calls (97%). Approve the plan, then run inside a sandbox. Prompt per call only when a boundary is crossed: new domain, path outside the project, secret, spend over budget, irreversible remote action, or local → cloud escalation.
4. **Boundaries over prompts.** Sandbox filesystem and network by default. Read-only commands are auto-allowed. Protected paths always prompt. Admin policy sets ceilings users can't exceed.
5. **Say what, where, how reversible.** Every prompt shows the literal command or diff, the target, the reversibility and the scope of the grant. No vague risk adjectives.
6. **Progressive disclosure.** One line per tool call or sherpa. Detail with `Ctrl+O`. Context and cost appear when they matter (Warp shows context past 20%; HAL can use 50% and warn at 80% / 95%).
7. **Honest state.** Blocks, denials, fallbacks, escalations, retries and partial failures are labelled lines (`warning:`, `blocked:`), never silent. Show "% context left" and spend in currency.
8. **Colour is never the only signal.** Every state has a glyph and a word. Everything degrades to ANSI‑16, `NO_COLOR` and screen-reader mode.
9. **Brand lives at the edges.** The yeti, boot logo and witty copy belong on welcome, idle, empty and summit states. Prompts, errors and admin flows are plain.
10. **Scriptable twin.** Every interactive flow has a flag/`--json` equivalent and a `--no-input` failure mode. Admin bulk work goes to the web console with deep links from the TUI.

### B. Keybinding map (aligned with Claude Code, Gemini and Codex so the bridge and muscle memory transfer)

| Key | Action |
|---|---|
| `Enter` | Send; while busy → queue |
| `Ctrl+J` / `Shift+Enter` / `\`+`Enter` | Newline (Ctrl+J always works) |
| `Ctrl+Enter` / `Ctrl+X Ctrl+S` | Send queued now |
| `Esc` | Interrupt turn / close dialog / deny focused prompt |
| `Esc Esc` | Empty input → rewind menu; else clear draft (recoverable with ↑) |
| `Ctrl+C` | Interrupt → clear input → (2nd) exit; show what 2nd press does |
| `Ctrl+D` ×2 | Exit |
| `Shift+Tab` | Cycle autonomy: Ask → Accept-edits → Plan → Auto (admin can cap). Announce the change |
| `Ctrl+O` | Transcript/detail view (`/` search, `n/N`, `{ }`, `[` dump to scrollback, `v` open in `$EDITOR`) |
| `Ctrl+T` | Toggle plan/todo checklist |
| `Ctrl+B` | Background current tool/sherpa |
| `←` (empty prompt) / `→`, `Enter` | Open sherpa board (detach) / attach |
| `Space` (on board) | Peek + reply without attaching |
| `Ctrl+X Ctrl+K` ×2 | Stop all sherpas |
| `Ctrl+R` | Reverse history search |
| `Ctrl+G` | Edit prompt / plan in `$EDITOR` |
| `Ctrl+S` | Stash/restore draft |
| `Alt+P` / `Alt+T` | Model picker / thinking toggle |
| `Ctrl+L` | Redraw |
| `Tab` (in prompt dialog) | Add a note to the answer |
| `1`–`9` | Pick menu option (always, not just in a11y mode) |
| `?` (empty input) | Shortcut panel |

Avoid one-key YOLO (Gemini's `Ctrl+Y`). Bypass/YOLO mode is reachable only by flag plus an admin policy check.

### C. Slash-command set (≈25 visible, fuzzy matched, recently-used first)

- **Session:** `/help` `/clear` `/compact` (with optional focus text) `/handoff` (new thread with a distilled brief, Amp-style) `/rewind` (`/undo`) `/resume` `/export` `/recap`
- **Model & cost:** `/model` (backend, model, effort; local vs cloud; escalation policy) `/context` `/budget` (spend, limits, `% left`) `/status` (one screen: model, mode, sandbox, MCP health, versions)
- **Work:** `/plan` `/tasks` (todos + background) `/sherpas` (board) `/diff` `/review` `/batch` `/schedule`
- **Capabilities:** `/mcp` `/skills` `/memory` `/commons` (search · save · browse) `/browser` `/files`
- **Trust:** `/permissions` (rules, session grants, protected paths; `--json`) `/sandbox`
- **Bridge:** `/claude` (attach/mirror Claude Code session)
- **Setup:** `/login` `/logout` `/config` `/theme` `/terminal-setup` `/doctor` `/feedback`
- **Admin:** `/admin`, which opens a read-mostly summary and deep links to the web console. Admin *verbs* live in `hal admin …` subcommands (noun-verb: `hal admin keys issue`, `hal admin users list --json`), not as many slash commands.

### D. Permission prompt template

```
╭─ HAL needs approval ─────────────────────────────────── sherpa: tests-2 ─╮
│ Run shell command  · outside sandbox: network → registry.npmjs.org       │
│                                                                          │
│   npm install --save-dev vitest@3.2.4                                    │
│                                                                          │
│ Where      ~/proj/web (worktree hal/tests-2)                             │
│ Effects    writes package.json, package-lock.json, node_modules/         │
│ Undo       ✓ files restorable via rewind · ✗ network fetch can't be undone│
│ Why        plan step 3/7 "add test runner"                               │
│                                                                          │
│ › 1 Yes, once                                                            │
│   2 Yes, allow  npm install *  to registry.npmjs.org  for this session   │
│   3 No — tell HAL what to do instead (Tab to add a note)                 │
│                                                    Esc deny · ? details  │
╰──────────────────────────────────────────────────────────────────────────╯
```

**Rules:**
- **Command and diff:** show the literal command or diff, truncated with `+N lines (Ctrl+O)`. Edits show a word-level diff.
- **Grant scope:** option 2 shows the **exact pattern** being granted. Persistent "always" grants live only in `/permissions`, never in the prompt.
- **Severe actions:** irreversible or shared-impact actions (force-push, remote delete, spend over budget, sending email or messages, admin ops) get **no session option** and require typing the target name.
- **Local → cloud escalation:** the prompt must show the destination provider, the approximate tokens or cost, and **what data leaves the machine** (files, Commons entries).
- **Sherpas:** a sherpa's prompt carries its name and colour and queues in the single foreground prompt. Show `N more waiting`.
- **Denials:** after 3 consecutive or 20 total classifier or policy denials, stop and ask the human (Anthropic thresholds).
- **Screen-reader mode:** `Permission Required:` label, numbered options, typed number answer.

### E. Layout rules

| Width | Layout |
|---|---|
| **< 80** | Degraded single column. Hide the yeti stage and the side panels. The status line shrinks to `mode · model · ctx% · $`. Tool lines get middle-truncated paths. |
| **80–111** (design floor; must be fully functional) | Single column: transcript, then todo strip (≤ 5 lines, Ctrl+T), input box, then 1-line status. Yeti becomes a **1-cell glyph or 1-line text** in the status line. Sherpa board is full-screen on `←`. Diffs unified. Modals take full width. |
| **112–159** (the plan's canvas) | Transcript plus a **right rail of ≤ 30 cols**: plan/todo, sherpa mini-list, context and cost meters. Yeti stage is a small sprite (≤ 12×6 cells) at the top of the rail, shown only while working or at the summit, never above the input. Diffs can be side-by-side only if each pane gets ≥ 50 cols. |
| **≥ 160** | Optional third column for the `/diff` panel or browser preview. Cap prose width around 100 cols (Claude's `maxProseWidth`) so lines stay readable. The sherpa board can be docked. |

**General rules:**
- The input stays fixed at the bottom.
- **Never reflow on spinner updates.**
- Honour `COLUMNS`/`LINES` changes live.
- Middle-ellipsis paths.
- Keep all Devanagari and emoji out of fixed-width cells (§6).
- Every panel can be toggled off.
- Classic scrollback mode stays available (`hal --no-fullscreen`) for users who need native search, select and screen readers.

### F. Animation and motion budget

1. **Boot logo:** ≤ 1 s, **first launch per version only** (or `hal --splash`). Skip on any key. The input is accepted from frame 0. Something visible within 100 ms. Never on non-TTY, `TERM=dumb`, CI (`CI` set), screen-reader mode, reduced motion or `--quiet`. **Subsequent launches show a static logo line.**
2. **At most one animated region at a time:** the spinner *or* the yeti, never both. The yeti animates only while working or on a state change (summit), freezes when idle for more than 10 s, and stops when the terminal loses focus (focus events).
3. **Frame rate:** ≤ 10 fps for sprites and spinners **(recommendation; unverified as a standard)**. Use synchronized output (DEC 2026) when supported. Under tmux < 3.7, without sync, or on Windows ConPTY, drop to static or 2 fps.
4. **Reduced motion** (`HAL_REDUCED_MOTION=1`, setting, a11y mode): static glyph spinners (`working…`) and no shimmer, gradients or sprite motion. State changes are still shown by text.
5. **Graphics tiers for the pixel yeti:** Kitty/iTerm2/Sixel images (opt-in, not in tmux), then half-block truecolor, then 256-colour half-block, then ASCII, then none. Detect once at startup and allow an override with `HAL_GRAPHICS=`.
6. **No motion in prompts, errors or admin screens.**
7. **SSH:** detect `SSH_TTY`, default to the half-block tier and a lower fps.

### G. Accessibility checklist

- [ ] `--screen-reader` / `HAL_SCREEN_READER=1` / user setting (project config can't enable it), with a confirmation line at startup.
- [ ] Linear output: no box drawing, no redraws, static progress, `you:` `hal:` `tool:` `sherpa[name]:` `warning:` `error:` `Permission Required:` labels.
- [ ] Menus become numbered lists; y/n prompts are typed.
- [ ] Tables are read as `Header: value`, and diffs as `+`/`-` lines.
- [ ] BEL on reply done, input needed, and tool runs longer than 5 s. Optional OS notification and OSC 7501 status.
- [ ] OSC 133 prompt marks for jump-between-turns.
- [ ] Every colour cue paired with a glyph and word; daltonized and ANSI-16 themes; contrast check on light and dark backgrounds.
- [ ] `NO_COLOR` honoured (config or flag may override); `TERM=dumb`; non-TTY ⇒ plain.
- [ ] Reduced motion; magnifier-friendly visible cursor that follows focus.
- [ ] Mouse optional (`HAL_DISABLE_MOUSE`), with every action reachable by keyboard.
- [ ] Classic scrollback renderer available. In fullscreen, provide transcript search and dump-to-scrollback.
- [ ] Admin parity in the web console with WCAG-tested pages.
- [ ] Test matrix: NVDA + Windows Terminal, VoiceOver + Terminal.app/iTerm2, Speakup/Orca on Linux, plus inside tmux and over SSH.

### H. Screen-by-screen notes (plan numbering from findings/README.md; screen 07 isn't listed there, so check the plan)

| # | Screen | Verdict | Notes |
|---|---|---|---|
| 01 | 3D logo boot (1 s) | **Change** | First run per version only, skippable, input live from frame 0, static otherwise (§F). Budget for "something visible" is 100 ms. |
| 02 | Home | Keep | Recent sessions (resume picker), sherpas needing input, budget/context glance, a tip. Static yeti. Must work at 80 cols. |
| 03 | Working view (yeti stage + plan + tool calls) | **Change** | Transcript first. Plan/todo in the rail or strip. Tool calls one line each, expanded with Ctrl+O. Yeti small, in the rail, only animated while working; hidden below 112 cols. |
| 04 | Edit diff + permission | Keep, rework | Use template §D. Word-level diff, `Tab` note, session grant shows its pattern. Prefer plan approval plus `acceptEdits` so in-project edits rarely prompt. |
| 05 | Parallel sherpas | Keep | Agent-view model: grouped by needs-input / review / working / done, one line each, peek with Space, attach with →, worktree per sherpa, stop-all. |
| 06 | Summit / results | Keep | Brand moment (yeti summit, once). Then a plain summary: what changed (diffstat), tests, cost, warnings and failures, next actions (review diff, PR, rewind). |
| 08 | Onboarding: pick backend | Keep | ≤ 3 steps. Every choice has a flag equivalent. Skippable when org policy sets a default. |
| 09 | API key entry | Keep, harden | Masked input or stdin, stored in the keychain, never echoed, never flags or env. Validate with a cheap call and show only the prefix and last 4. |
| 10 | Local inference + hybrid escalation prompt | Keep, critical | The escalation prompt must state destination, data leaving, cost and reason (e.g. "local model failed tests twice"). Offer once / this session / never for this repo. Show local vs cloud in the status line. |
| 11 | /model | Keep | Picker with effort dial (Amp's "The Dial"). Show price and context per option. Applies to the next request, with a cache-invalidation warning (as Claude does). |
| 12 | Admin: users | **Move to web** | TUI: `hal admin users list --json` plus a read-only summary with a link. |
| 13 | Issue key | Keep in CLI (verb), web for bulk | Display-once flow (§5); default to file or keychain; type-to-confirm on revoke of shared keys. |
| 14 | Roles | **Move to web** | Matrix editing and policy diff are web-shaped. TUI shows "your role and what it allows". |
| 15 | Requests / telemetry | **Split** | Approve or deny a request inline from a notification (TUI). Telemetry charts on the web. |
| 16 | Member limits | **Split** | Members see their limits in `/budget`. Admins edit them on the web or with `hal admin limits set`. |
| 17 | Commons hit | Keep | Inline one-line card: "Commons: similar answer from @team (3 d ago) · use / ignore / view". Cite the source and staleness; never auto-apply silently. |
| 18 | Commons save | Keep | One-key save after summit with a redaction preview: show exactly what is shared and with whom. |
| 19 | Commons browse | Keep (light) | Search list in the TUI. Rich browse and moderation on the web. Nepali content goes in flowing text, not columns. |
| 20–21 | Claude Code bridge mirroring | Keep | Reuse Claude Code's keymap and labels so mirrored sessions feel native. Clearly badge "mirrored: Claude Code" and which side owns permissions. |
| 22 | /mcp manager | Keep | List with health glyph and word, tool counts, auth state, enable/disable. OAuth flows open the browser. |
| 23 | Parallel / programmatic / structured tool calls | **Merge** into 03 / Ctrl+O | A `Called X ×N` collapsed line plus the transcript view. A separate screen is not needed. |
| 24 | /context | Keep | "% left" bar, breakdown (system / tools / history / files / memory), cache hit ratio, and compact or handoff actions. |
| 25 | Budgets | Keep | Currency, % of limit, reset time, per-sherpa spend. Warn at 80%, block at 100% with an admin-request path. |
| 26 | Refusals / errors | Keep | Plain copy and no mascot humour. Say what happened, what HAL tried and the next step, with the most important line last (clig). Distinguish model refusal, policy block, sandbox block, provider error and budget stop. |
| 27 | Batch / schedule | **Split** | Create from the CLI (`/schedule`, flags). The run history and calendar view are better on the web. Notify on completion. |
| 28 | Browser / computer preview | Keep, tiered | Image protocol when available, otherwise a URL plus a text snapshot of the accessible DOM. Per-site approval. Never require graphics. |
| 29 | Files / citations | Keep | OSC 8 hyperlinks to files and URLs, numbered citations, Ctrl-click to open. |
| 30 | Memory / advisor / outcomes | Keep | Show what was remembered, with an undo toast. `/memory` to review and delete. |
| 31 | Skills | Keep | List and toggle with descriptions. Show when a skill was auto-invoked (one line). |
| 32 | Admin security | **Move to web** | Policy, audit log and incident view. The TUI shows only "your session's sandbox and policy". |
| 33 | Yeti | Keep, constrained | Single sprite system with idle, working, waiting, summit and error poses. Obeys §F; off in a11y and reduced motion. |
| 34–35 | Guests / guest view | **Web** for invite and management. TUI guest view keeps the TUI with the restricted mode visibly badged. | |
| 36–39 | Teams, team sharing, member teams, sharing settings | **Move to web** (TUI read-only plus `hal admin teams …` verbs) | Sharing scopes need clear previews of who sees what; the web does this better. Show the current team and sharing scope in the TUI status or `/status`. |

**Cuts / merges summary:**
- **Merge:** 23 into the working view and transcript.
- **Make conditional:** the boot animation.
- **Move to a web companion:** 12, 14, 32 and 36–39 (plus the analytics halves of 15, 16 and 27). The TUI keeps scriptable `hal admin` verbs and read-only summaries with OSC 8 deep links.
