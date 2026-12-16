---
name: plan-review
description: Review a plan before building it, starting from data shapes, the smallest design and its failure modes
when: before a change touching 3+ files, a new feature, a schema or API change, or "how should we…"
source: gstack (/plan-eng-review), pstack (foundational thinking, subtract before you add, redesign from first principles)
---
# Plan review

Answer these in writing before any code:

1. **What has to be true when we're done?** Write it as checks that can be run, not adjectives.
2. **Search before building.** What already exists in this repo, in its dependencies and in the findings? Reuse beats new code.
3. **Data first.** Which data structures and states does this need? Make illegal states impossible to represent, and validate at the boundary.
4. **Subtract before you add.** What can be deleted or simplified so the new thing fits as if it had always been there? Plan no compatibility shims that nobody asked for.
5. **Failure modes.** What happens on bad input, a partial failure, a retry, a concurrent run or a resume? Operations should be idempotent.
6. **Smallest verifiable steps.** Split the work into steps that each end in a check (a test, a command, a screenshot).
7. **Sanity check.** If the plan is bigger than the problem, cut it. Give the user the plan with one recommendation, not a menu.
