# 12 · The verification pyramid, enforced

Source: the deck "How to ship with AI agents" (after Lauren Tan / poteto). Its claim: improve the loop before you automate it, and the loop is mostly verification. This note records what HAL turns from advice into behaviour, and what it leaves out.

## What the deck says, and what HAL does about it

| Deck | HAL enforces it by |
|---|---|
| The pyramid: codebase, then static analysis, then verification, then prose, then human review. Cheapest first | After a turn that changed files, HAL runs the repo's checks itself, cheapest first: **repo rules** (in-process regexes on the added lines), then **static analysis**, **tests**, the **feature proofs** the change touches, and **runtime checks**. It stops at the first failing layer and sends that layer's output back to the agent |
| The agent checks its own work, and a claim is not evidence | The turn can't end as done while a check fails. After `max_attempts` (default 3) it ends with "Not verified: <layer> still fails … needs your review", which is the pyramid's top layer. "verified: rules · tests · feature login" appears only when something actually ran and passed |
| A feature map: what exists, how users reach it, and what proves it works | `.hal/features.toml`: `[[feature]] name / how / paths / proof`. When a change touches a feature's paths, its proof runs |
| Correct once, lint forever | `.hal/rules.toml` `[[rule]]`. Rules are checked against the lines a change adds, so old code doesn't block new work. The agent has a `rule_add` tool, and the prompt tells it to offer one when you correct it. A rule is saved only if its regex catches the bad example and doesn't catch the good one. `hal verify rule` adds one by hand |
| Directory structure is context, and import bans | `[[ban_import]] from = "src/ui/**" pattern = "db"` refuses imports a folder may not make |
| Comments are liabilities | `[comments] added = "deny"` refuses new comment lines in matching files |
| Code is memory: agents copy what they see | A prompt line: copy the codebase's patterns, because workarounds get copied too |
| Don't automate a bad loop; trust unlocks scale | Unattended runs (headless with `--yes`, `auto` or `accept-edits`, and org jobs) are **refused** when the repo has no checks at all. `--unverified` overrides this for a single run. `hal eval` is exempt because its grader is the check |

## Guard rails on the gate itself

- The checks are loaded once at session start, so a turn can't loosen its own gate. If a turn edits `.hal/`, HAL warns that the checks changed and that the change takes effect next session. Rules don't apply to `.hal/` itself.
- The commands come from the repo, which a cloned repo controls, so they run only inside the bubblewrap sandbox, never unsandboxed. With the sandbox off, the turn ends "Not verified … review the change yourself".
- If the model already ran the exact check after its last edit and it passed, HAL doesn't run it again.
- `test_cmd` (from config or `--test-cmd`) joins the tests layer, so repos that only set it keep working as before.

## Files

```
.hal/verify.toml     max_attempts; [static] [tests] [runtime] commands = [...]
.hal/features.toml   [[feature]] name, how, paths (globs), proof
.hal/rules.toml      [[rule]] id, message, pattern, paths, exclude
                     [[ban_import]] from, pattern, message
                     [comments] added = "deny", paths
```

Unknown keys are errors, and HAL reports them at startup. A typo can't silently switch a check off.

## Commands

`hal verify init` (detects Cargo, npm, pyproject and Go, and never overwrites), `hal verify show`, `hal verify run [--all]` (exit 0 pass, 1 fail, 77 nothing to check), `hal verify rule ID --pattern … --message … [--path …] [--example …]`. The TUI has `/verify`.

## Left out

- Formal methods (TLA+, Lean) and UI property tests. A repo can still add them as `static` or `runtime` commands; HAL doesn't generate them.
- An automatic feature map. HAL reads the one you write and doesn't infer it.
- Judging prose rules (AGENTS.md) with a model. Only checks that can be run are enforced.
