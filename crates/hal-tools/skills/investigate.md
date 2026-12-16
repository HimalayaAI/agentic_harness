---
name: investigate
description: Find the root cause of a failure before changing any code
when: a test fails, something errors or crashes, behaviour is unexpected, "why does X…"
functions: tools.shell
source: pstack (investigation playbook, attack the premise, fix root causes)
---
# Investigate

1. **Reproduce first.** Run the exact failing command and keep its output. No repro, no fix: if you can't reproduce it, say so and ask for what's missing.
2. **Write the hypothesis as one sentence that could be false.** For example: "the tokenizer drops nukta because NFKC folds it". Name the observation that would disprove it.
3. **Test the hypothesis with the cheapest probe.** That might be a print, a smaller input, or `git bisect`. Read the code path before editing it.
4. **Attack the premise.** If two fixes built on the same belief both fail, stop patching and test the belief itself. Re-read the error, check versions and config, and check that you are running the code you think you are.
5. **Fix the cause, not the symptom.** Make the smallest change that removes the cause. Don't silence an error, widen a timeout, or skip a test to get green.
6. **Prove it.** Re-run the original repro and the nearby tests (see the `prove-it` skill). Report the cause in one sentence, the fix, and the verdict.
