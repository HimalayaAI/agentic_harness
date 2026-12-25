# Setting HAL up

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
