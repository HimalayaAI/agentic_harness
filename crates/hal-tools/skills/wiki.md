---
name: wiki
description: Maintain the findings as a wiki: ingest sources, file answers back, lint for contradictions and stale claims
when: after research, when sources pile up, "what do we know about…", periodic upkeep of findings
source: astack/Karpathy (llm-wiki: immutable sources, maintained pages, ingest / query / lint, append-only log)
---
# Findings wiki

The raw sources never change. The findings are pages that you maintain, and every change is logged.

- **Ingest.** For a new source (paper, doc, run log, adapter output), pin it by URL, path or hash. Then add or update the findings it supports, each citing it. Note any finding it contradicts.
- **Query.** Answer from the findings first and cite their ids. If the answer is new and durable, file it back as a finding.
- **Lint.** List these:
  - findings that contradict each other;
  - findings whose sources changed or are gone;
  - findings never confirmed by a check (`unverified`);
  - orphans that nothing cites.

  Propose fixes. Never delete on your own: deletion needs the user.
- Each finding carries a claim, method, noise, sources, verdict and pin, plus who or what produced it (you, a teammate, or an adapter).
