---
name: prove-it
description: Verify work against the real artifact and report pass, fail, unverified or blocked, with evidence
when: before saying anything is done, fixed, working or faster
functions: tools.shell
source: pstack (prove it works, explain the number), mstack (every step ends in a script's verdict), gstack (no self-certifying)
---
# Prove it

"Done" is a claim until something re-runs it.

1. **Check the real artifact**, not a proxy: the binary, the page, the command the user will actually run. Passing a mock isn't proof that the real thing works.
2. **Use a script, not your judgement.** Run the build, the tests, the linters and the project's test command. If the project or a skill has a check, run it with `skill_check`.
3. **Give one of four verdicts.** Report each claim as exactly one of these:
   - `pass`: shown by a run;
   - `fail`: a run shows it's wrong;
   - `unverified`: you couldn't establish it;
   - `blocked`: it couldn't run (sandbox, missing tool, no access).

   Never round `unverified` up to `pass`.
4. **Pin it.** Say what you checked against: the commit, or "uncommitted changes".
5. **Explain any number.** Every metric says how it was measured, what bounded it, and how noisy it is (runs, spread).
6. **End with the verdicts and evidence.** Give one line per claim: the command, the exit code, and the key output.
