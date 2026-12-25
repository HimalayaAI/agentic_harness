# Research runs and self-improvement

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

To run HAL on auto-hillclimb's own benchmarks, see [adapters/auto-hillclimb](../adapters/auto-hillclimb/README.md).
