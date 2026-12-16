# Running HAL on-prem for an organization

This is the operator's guide: deploying the control plane, onboarding people, runners and jobs, the Commons, and keeping it all healthy. The design and its reasons are in [`findings/00-execution-playbook.md`](../findings/00-execution-playbook.md); section numbers below point there.

## 1. Deploy the control plane (`hald`)

One VM runs Postgres (with pgvector), `hald` and Caddy for TLS (§2).

```bash
cp deploy/.env.example deploy/.env        # set POSTGRES_PASSWORD, HALD_DOMAIN, HALD_UPSTREAM_KEY
docker compose -f deploy/compose.yaml up -d --build
docker compose -f deploy/compose.yaml run --rm hald bootstrap --email you@example.org --team admins
```

`bootstrap` prints the first admin token once. Sign in to `https://<domain>/console` with it.

| Setting | What it does |
|---|---|
| `HALD_UPSTREAM_KEY` | The org's Anthropic key. It lives only on this server; members never see it (§1.2). |
| `HALD_POLICY` | A Cedar policy file replacing the built-in `crates/hald/policies/hal.cedar`. A broken policy stops startup. |
| `HALD_EMBED_URL`, `HALD_EMBED_MODEL`, `HALD_EMBED_MAX_DISTANCE` | Commons embeddings (TEI). Start it with `--profile embeddings` and set `HALD_EMBED_URL=http://tei:80`. Without it, the Commons uses full text and trigram only. |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | OTLP/HTTP traces: one span per gateway request, metadata only (no prompts). |
| `HALD_LOG` | Log filter, e.g. `hald=debug`. |

Caddy streams SSE (`flush_interval -1`) and serves `/admin/*` to private ranges only.

`hald` runs migrations on start. Its background loop does the following:
- **every 20 seconds:** queues due job schedules and reaps runs whose runner went quiet;
- **once every 20 hours per team:** runs the dream;
- **hourly:** drops session transcripts older than 30 days.

## 2. People

- **Members:**
  - **Device login (preferred):** they run `hal login https://<domain>`. The terminal shows a code. They approve it at `/console/device`, either signed in with a token from another machine or by reading the code to an admin who approves it for them.
  - **Invites:** `hal admin invite <email> --team <team>` gives a single-use code for `hal login <url> --invite <code>`. The admin never sees the resulting token.
- **Roles:** `admin`, `member`, `guest`, and `runner` for machines. Team leads (`hal admin team member <team> <email> --lead`) can verify Commons findings and see their team's sessions.
- **Budgets:** `hal admin budget set …`, per user and per team, monthly. A used-up cap pauses sessions gracefully.
- **Guests** (§20): `hal admin user add x@uni.edu --role guest --days 14`, then an invite.
  - Guest logins last 8 hours; the account ends on its date.
  - On their machine HAL is always sandboxed, with no network and local models by default. Their own key, if they use one, goes straight to Anthropic.
  - Three denials in a row, or 20 in total, end the session.
  - The org's Claude stays off unless `hal admin user claude <email> on`.

## 3. Runners and jobs

A runner is any Linux machine with `hal`, `git` and bubblewrap (§23):

```bash
hal admin user add runner-1@example.org --role runner
hal admin team member ops runner-1@example.org
hal admin token issue runner-1@example.org --team ops      # → hal_vt_…
HAL_GATEWAY_URL=https://<domain> HAL_TOKEN=hal_vt_… hal runner   # under systemd, ideally
```

Members define jobs: `hal jobs add nightly-eval --prompt "…" --repo <git url> --cron "0 2 * * *" --budget 2` (UTC).

Each run:
- is cloned fresh and runs headless and sandboxed in auto mode, with nobody to ask;
- spends through a 3-hour token minted for the job's owner, so their team pays and the caps apply;
- streams its events (`hal attach <run>`) and lands in the owner's inbox (`hal jobs inbox`).

Private repos need a deploy key on the runner. gVisor per job is the next isolation step.

## 4. The Commons

Members' sessions get `commons_search`, `commons_get` and `commons_save` when logged in (§22).
- **Saving:** every save is shown to the person in full before it's stored. Saves with secrets are refused; injection-like text is quarantined for review.
- **Trust:** leads raise findings to t3 with the verify action.
- **Reuse:** only exact-context, t2-or-higher, unexpired findings whose file dependencies still match are reused for zero tokens. Everything else comes back as VERIFY.

Before trusting an embedding model for Nepali, run the 100-query retrieval eval (findings/06 §5.8).

## 5. The self-improving loop

The console's **Review** page lists each team's proposals, each with the sessions it came from:
- playbook lines (e.g. "To verify a change here, run `cargo test`");
- routing ("keep routine tasks local", at ≥80% over ≥30 tasks);
- Commons findings to re-verify.

Accepting a playbook line puts it in that team's next sessions. Every playbook change is a version. Routing rolls itself back under 70%, and the rollback is listed under recent decisions (§24).

## 6. Claude Code

`hal --engine claude-code` runs turns on the `claude` CLI. It's isolated (`--bare`, no repo hooks or MCP), routed through the gateway via `apiKeyHelper = hal token`, and HAL's policy answers its permission requests (§24).

## 7. MCP servers

Users add servers to `~/.config/hal/config.toml`; a repository can't:

```toml
[mcp.servers.docs]
command = "docs-mcp"
args = ["--stdio"]
```

`hal mcp list` shows each tool. `hal mcp trust docs` pins the definitions. A tool whose description or schema later changes is blocked until it's trusted again.

## 8. Releases and updates

- **Releasing:** tag `vX.Y.Z`. The release workflow builds `hal` (Linux x86_64 and aarch64, macOS arm64) and `hald` (Linux), signs each binary with your minisign key (`MINISIGN_KEY` secret), and publishes `latest.json`.
- **Installing:** `install.sh`. With `HAL_PUBKEY` set, it also verifies the signature.
- **Updating:** `hal update` installs a newer release only if both the sha256 and the signature check out against the key pinned in the user's config:

  ```toml
  [update]
  pubkey = "RW…"                     # your release signer's minisign public key
  url = "https://<domain>/releases/latest.json"     # required: HAL has no built-in release server
  ```

## 9. Health and recovery

- **Backups:** `pg_dump` the `hald` database nightly. It holds accounts, tokens (hashes only), the ledger, the Commons, sessions (30 days), jobs and playbooks.
- **Audit:** the Commons audit log is append-only and hash-chained. `hald::commons::verify_chain` recomputes it.
- **Rotating the org key:** change `HALD_UPSTREAM_KEY` and restart. Members' tokens are unaffected.
- **Revoking a person:** disable the user in the console. Their tokens stop on the next request.
- **CI:** every push runs fmt, clippy (warnings are errors) and the whole suite against Postgres. The `eval` workflow runs the capability evals nightly when an API key secret is set.
