# Build the HAL CLI user interface

You are building the terminal UI for **HAL**, the internal agentic harness of Himalaya AI Labs. The attached zip holds the finished design: 38 screen mockups, 3 animations, the reference code that drew them, the brand guide and a machine-readable spec. Your job is to turn that design into a real, interactive terminal app that looks the same, character for character, and behaves the way the screens imply.

This task is **the UI layer only**. Behind it, put clean interfaces and a mock backend that emits realistic events, so every screen and state can be shown without real models, keys or databases. Do not build the IAM gateway, the Commons database, model inference or the Claude Code process bridge for real unless asked; define their interfaces and fake them.

## What is in the zip

```
mockups/        38 PNG screens (01–39; 07 was retired) + boot.gif, working.gif, yeti_animations.gif
reference/      Python that rendered every mockup — read it, it is the exact spec
  engine.py       character grid + colours (Term.put / box / fill), brand palette constants
  kit.py          reusable widgets: header, user bar, tool line, stage, prompt box, status bar,
                  toast, options list, table, meter, badges, role colours
  sprites.py      the yeti mascot: pixel art, poses, frames, half-block blitter, mini sherpa
  logo3d.py       the HAL mark extruded to 3D and rasterised to ASCII (z-buffer + lighting)
  screens.py      boot, home, working, edit+permission, summit, done
  screens2.py     screens 08–39 (backends, IAM, guests, teams, Commons, Claude bridge, MCP,
                  context, budgets, errors, batch, browser, files, memory, skills, security)
assets/         hal_logo.png (source of the mark) — the brand guide PDF is attached separately if needed
spec/           screens.json (id, title, features, mockup path) · palette.json (every colour)
```

**Order of truth:** the PNG mockup first, then the reference code (exact text, column positions and colours), then this prompt. If they disagree, follow the PNG and tell me.

The reference renderer writes PNGs through PIL and uses absolute font paths (DejaVu Sans Mono, Poppins). That is only for the mockups; your app prints to a real terminal and needs neither.

## Stack

Use **Python 3.11+ with Textual (and Rich)**, so you can import `sprites.py` and `logo3d.py` almost unchanged. They already produce characters and RGB colours. If you have a strong reason to pick something else (for example TypeScript + Ink), say why first. Package it as `hal`, with `pipx install .` working.

## Design system (non-negotiable)

- **Reference size: 112 × 40 cells.** Every mockup is laid out on that grid. Above it, centre the layout; at 80–111 columns, reflow two-column screens into one column and truncate with `…` (never wrap tables mid-row); below 80 columns, show a polite "make the window wider" panel.
- **Colour:** 24-bit truecolor. Fall back to the nearest 256-colour value when `COLORTERM` lacks truecolor. Respect `NO_COLOR`. All values are in `spec/palette.json`; never invent new hues.
  - Background is brand navy `#0B1D3A`; the status bar is `#081631`.
  - Turquoise `#40CFDE` is the primary accent; brand blue is lifted to `#5C9DFF` for text.
  - Status tones are ok `#93CB90`, warn `#F2C46D`, bad `#F28B9B`.
  - Role badges: Guest, Intern, Researcher, Engineer and Admin each have a fixed colour.
  - Team badges: each of the 10 teams has a fixed colour.
  - Diff lines use leaf-green and violet tinted backgrounds, never red/green defaults.
- **Glyphs:** box drawing with rounded corners `╭╮╰╯`. Half and full blocks are `▀ ▄ █`, and quadrant blocks are used for the wordmark. Status marks are `✓ ✗ ◐ ○ ◆ ▲`, the prompt marker is `❯`, and blocks meters use `▰▱`. Line meters are `━` (filled) on `─` (empty).
- **Voice:** calm, grounded, specific, like the copy in the mockups. No hype and no exclamation marks except the greeting.

## Shared components (build these first, from kit.py)

1. **Header line:** `◆ HAL  v0.1.0  <model>  <cwd>` on the left. On the right, the user, then the team badge with ▾ (if any), then the role badge.
2. **User message bar:** the full-width panel colour `#10284D` with `❯` and the message.
3. **Tool line:** a state mark (`✓` ok, `◐` running, `✗` fail, `○` waiting, `◆` from cache), an icon, the bold function name in 7 columns, the arguments, and a right-aligned dim result.
4. **Stage panel:** a bordered box with a title on the left and a hint on the right. The mascot (32 × 12 cells) sits on the left; text starts at column 40 with a verb line, detail lines, a meter and a footer. This is where the active work animates.
5. **Prompt box:** a 3-row rounded box with a `❯` prompt. Its placeholder shows a block cursor on the first letter.
6. **Status bar:** the bottom row on `#081631`: `◆ mode · context` on the left, context meter, timer and cost on the right.
7. **Toast:** one or two rows on a 12% tint of its tone, with a `▌` edge bar, icon, bold title and body. There are five kinds: ok, warn, bad, info and hal.
8. **Options list:** numbered choices. The selected one has a turquoise tint, a `❯` and bold text. Arrow keys move, ⏎ confirms, number keys jump.
9. **Table, meter, badge, key-value row:** as in kit.py, with zebra rows and numbers right-aligned.

## The yeti mascot

`sprites.py` is the full specification: palette, the 20 × 23 px body built from a mirrored half, face variants and every prop. Render 2 vertical pixels per cell with `▀`, using the foreground for the top pixel and the background for the bottom one.

- **Animation:**
  - Run at about 4 frames per second, with every pose looping its 2–3 frames.
  - On odd frames the yeti bobs up 1 px.
  - Idle blinks every third frame.
  - Pause all animation when the terminal loses focus.
  - Hold one frame when `HAL_REDUCE_MOTION=1`.
- **One pose per event** (see `POSES` / `ORDER` / `ORDER2`):

| Pose | When | Pose | When |
|---|---|---|---|
| idle | waiting for input | chiya | bash / long command |
| think | model thinking | flags | plan / todo progress |
| read | file read | pack | context compaction |
| scout | grep / glob | ask | permission prompt |
| web | web search / fetch | whiteout | error / retry |
| carve | write / edit | summit | task done |
| commons | Commons lookup | keys | IAM / key actions |
| rope | Claude Code bridge | lantern | advisor consult |
| caravan | batch / scheduled | hearth | local model running |
| denied | role limit hit | | |

- **Mini sherpa:** an 8 × 8 px figure (`mini()`) for each subagent on the summit screen and in compact places.
- `/yeti off` swaps every pose for a one-line spinner (`◐◓◑◒`) and the verb, for people who want plain output.
- The yeti is an **original design**. Keep it exactly as drawn: no shirt, no text on the body, brand-blue scarf with a turquoise knot. Do not swap in any third-party character.

## Boot sequence (screens 01, boot.gif)

Use `logo3d.py`. The mark builds outward from the inner diamond (L1-distance reveal with a bright cyan wavefront) while spinning one full turn around Y.

| Time | What happens |
|---|---|
| 0 → 1.0 s | Full spin with ease-out, extrusion depth shrinking to 0 |
| 0.95 s | Quadrant-block "HimalayaAI" wordmark types in |
| 1.25 s | Spaced subtitle appears |
| 0 → 1.6 s | Loader bar fills under rotating messages, then cuts to home |

- Target 25 fps. The final frame must be **face-on and undistorted**; the brand guide forbids skewing the static mark.
- Any key skips the intro, and so does `--no-intro`.
- Only show it on interactive TTYs.

## Screens to implement

`spec/screens.json` lists all 38 with the features each covers. Group them like this:

- **Core session:** 02 home · 03 working (thinking, tool lines, plan with `▰▱`, stage) · 04 edit diff + permission · 05 summit with sherpas climbing a contour mountain, progress as altitude to 8,848 m · 06 done card.
- **Backends & models:** 08 onboarding (managed key / own key / local / hybrid) · 09 own API key + token count and cost before sending · 10 local model running + "route up to Claude?" prompt · 11 `/model` (effort, thinking, fast mode, tier, residency, role locks).
- **IAM:**
  - 12 member list, with one member singled out
  - 13 issue a key (shown once)
  - 14 role matrix: Guest, Intern, Researcher, Engineer, Admin
  - 15 requests, usage and traces
  - 16 member-side limits: role denied, budget warn/stop, key suspended, request approved
  - 34 guest list + invite
  - 35 guest view. Guests bring their own compute and cost the org $0; auto mode is on by default with a safety floor.
- **Teams:**
  - 36 teams, leads, budget pools, team-owned resources
  - 37 team-to-team sharing matrix: default deny, Safety & Alignment sealed
  - 38 team switcher (ctrl+g) and team-scoped search
  - 39 `/settings › sharing`, where members pick which teams see their findings
- **Commons:** 17 hit (use a teammate's finding for 0 tokens) · 18 share a finding · 19 browse, stale and conflict states.
- **Claude Code bridge:** 20 live mirror of the claude CLI with relayed permission prompts · 21 not installed / sign-in / finished.
- **MCP & tools:** 22 `/mcp` manager (remote, stdio, tunnel, needs sign-in, failed, blocked) · 23 tool search, parallel calls, programmatic tool calls, structured output, streaming tool arguments.
- **Limits & errors:** 24 `/context` (segments, cache, diagnostics, compaction, context editing) · 25 budgets · 26 refusals, fallback, stream stop, network loss.
- **More:** 27 batch / background jobs / schedules / webhooks · 28 browser use with a half-block screenshot preview · 29 files + citations · 30 memory, advisor, outcomes, threads · 31 skills · 32 admin security.
- **33:** the mascot sheet. Build it as `hal yeti` so people can see every animation.

Key bindings shown in the mockups are part of the spec. Implement them as shown: ⇧tab mode, esc interrupt, ctrl+o expand thoughts, ctrl+t plan, ctrl+g team switch, slash commands, number keys in option lists, and so on. Slash commands to support: `/model /effort /backend /context /budget /commons /claude /mcp /skills /batch /chiya /summit /plan /pack /settings /yeti /admin`. `/admin` is visible only to admins and team leads.

## Architecture

- **Event bus:** a typed stream that the UI only listens to:
  - `session.*`, `thinking.*`
  - `tool.call` / `tool.result`, each with name, args, state and result
  - `permission.request` / `permission.answer`
  - `plan.update`, `subagent.*`, `commons.hit` / `commons.saved`
  - `budget.warn` / `budget.stop`, `iam.denied`, `bridge.*` (Claude Code), `mcp.*`, `error.*`

  Each event picks the stage pose and the lines it shows.
- **State:** current user, role, active team, policy (loaded from TOML shaped like the policy blocks on screens 14 and 37), budgets, context usage.
- **Mock backend:** `hal demo <id>` (e.g. `hal demo 17`) plays a scripted event sequence that ends in exactly the state of that mockup, with sample data copied from the reference code. `hal demo all` walks through every screen. This is how I will review the work.
- **Permissions in the UI:** never show content the active role or team may not see. For example, sealed and unshared teams must not appear in search at all. Put that rule in one view-model layer and test it.

## Acceptance criteria

1. `hal demo NN` matches mockup NN at 112 × 40: same text, positions within one cell, same colours. Add snapshot tests that render each demo to a text grid and compare against a stored grid. Give `Term` in engine.py an "export grid" helper to generate the expected grids from the reference code.
2. Animations are smooth with no flicker or full-screen redraws; CPU stays under about 5% while idle.
3. Works in iTerm2, WezTerm, Kitty, Windows Terminal and GNOME Terminal. Resizing reflows without crashing.
4. Devanagari (हाम्रो AI, राम्रो AI) prints as text and relies on the terminal font. Never lay it out cell-by-cell.
5. Accessibility: `/yeti off`, `NO_COLOR`, `HAL_REDUCE_MOTION`, and every state also has a text label (never colour alone).

## Work plan

Reply first with a short plan and any questions, then build in this order, showing me each phase:

1. Components + mascot + boot
2. Core session screens (02–06)
3. Backends, IAM, guests, teams (08–16, 34–39)
4. Everything else (17–33)

Keep the reference code untouched in `reference/` and write the app in `hal/`.
