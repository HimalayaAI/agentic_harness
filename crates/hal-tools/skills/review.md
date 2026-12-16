---
name: review
description: Review a change read-only and report only findings a run can prove
when: before finishing a task that changed code, "review this", a PR or diff to check
functions: tools.shell
source: gstack (/review), pstack (/interrogate, test behaviour not implementation), tstack (read-only reviewer brief, review budgets)
---
# Review

Review **read-only**: don't edit while reviewing. Collect the findings first, then fix.

1. **Brief.** Note the intent of the change, the base commit, what is out of scope, and the current check results.
2. **Read the diff against its intent.** Is every changed line needed for the request? Flag unrelated edits.
3. **Hunt for real defects:**
   - wrong behaviour on edge inputs;
   - error paths;
   - concurrency and resume;
   - security (secrets, injection, paths outside the workspace);
   - places where callers weren't updated.
4. **Prove each finding.** A finding survives only if a run shows it, such as a failing test, a command or a minimal repro. Unproven suspicions go in a short "unverified" list, never in the main findings.
5. **Budget.** Do at most 3 review-and-fix rounds (5 for security, auth or data-loss changes). If the fixes make the change noticeably bigger, stop and ask.
6. **Report** each finding with its verdict and evidence, then what you fixed and what you left alone.
