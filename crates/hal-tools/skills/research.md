---
name: research
description: Answer a research question from known findings, connected data and the web, with tiered sources and a fixed evaluator
when: "find out", "compare", "what's the best…", an experiment, a benchmark, an open question
source: gstack (search before building), astack/Karpathy (autoresearch: fixed evaluator, keep or discard, results ledger)
---
# Research

1. **Search in tiers, and label every claim with its tier:**
   - **known**: an existing finding (`commons_search`), the repo, or the docs;
   - **connected**: the user's ecosystem adapters and data services;
   - **new**: the web, if it's allowed;
   - **reasoned**: your own inference, marked as such.
2. **Reuse before re-deriving.** If a finding answers it, check the finding's verdict and pin, and re-check it if it's stale.
3. **Fix the evaluator before any experiment.** Decide the metric, the data and the script that scores a run. The agent never edits the evaluator or the data prep mid-loop.
4. **Run on a fixed budget, then keep or discard.** Give each attempt a fixed budget and log it as one line in `results.tsv`: attempt, change, score, keep/discard/crash. A tie that uses less code is a keep.
5. **Don't stop mid-loop** unless the user interrupts or the budget runs out.
6. **File what you learned.** Save each durable result as a finding with its method, noise, sources and verdict, so the next session starts from it.
