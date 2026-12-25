# Studies

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/study-dark.svg">
  <img alt="How /study works: question, sources, claims with exact quotes, a program looks up each quote, a separate request checks each claim, answer. Claims that fail are set apart or cut down to their quote and checked again." src="images/study-light.svg" width="960">
</picture>

## Studies: `/study`

`/study <question>` answers an open question from sources, in the background; the answer appears in the session. From the shell:

```sh
hal study "How does this repo handle retries, and what does https://example.com/spec say about it?" \
  --allow-tool mcp__docs__search --allow-domain docs.rs --max-usd 1 --minutes 20
```

HAL splits the question, and for each part first opens the files that hold the question's own words. Then a fresh agent that can only read collects more evidence: files, read-only shell commands in the sandbox, your saved findings, pages, and the connection tools you name with `--allow-tool` (at most `--tool-calls` calls). HAL keeps every result word for word. The model then has to quote what it claims:

- **HAL looks up each quote in the source it names.** Only white space, the kind of quote marks and a first letter's case may differ, and what you see is the source's own text. If the model named the wrong source but the quote is in another one, HAL cites the one that has it. A claim without a quote HAL found is listed under "Not backed by a source".
- **Claims that don't bear on the question are set aside** and listed as that.
- **A second request checks each claim**, seeing only the claim and the quoted passage. A refused claim gets one more chance: HAL cuts it down to what its quote shows and checks it again, so "coffee lowers mortality" becomes "large studies found lower mortality among coffee drinkers". When a question is about something named after a person ("Naismith's rule"), a passage that never mentions it doesn't count, so namesakes don't slip in; neither do siblings (the "Quillon editor" is no evidence about the "Quillon parser"), nor facts credited to authors the source doesn't name. What the passage doesn't support, or contradicts, is listed as that.
- **The answer uses supported claims only**, with numbered sources (path, line and commit, address, paper and page, command or tool). A matching file that no claim mentions is asked about on its own, because small models tend to drop what doesn't fit. Conflicts between claims are checked pair by pair and shown, and so are parts nobody answered. It says what it rests on (how many papers, from when, and whether only their abstracts were read), and when that is one source or on second-hand claims.

This proves that a quote exists, not that its source is right, and the check is itself a model's. So on the individual plan the answer is saved as an unverified finding; `hal findings verify` is yours. `ctrl+c`, or stop in the `/study` panel, keeps what is there. `hal study` lists studies, `--show ID` shows one. Limits: `--max-usd`, `--steps` (model calls; without it 80, and 40 more for each further thing you ask), `--minutes`. When a question has several parts, each gets its share of the limits, and what one doesn't use goes to the next. The short answer is compared with what you asked: if it leaves a part out, HAL says "Not answered" beside it, and if nothing it found answers the question, it says so first. A model decides that, so it can be wrong. A study started with `/study` uses the model HAL was started with, not one picked later with `/model`.

**Follow-ups.** `hal study --follow last "And downhill?"` (or a study's ID; in a session `/study --follow last …`) builds on an earlier study of the same folder. The model rewrites your question so it stands alone, from the earlier question only, and the answer shows how it was read. Papers and pages read before are used again; files that were cited are read again, as they are now. It searches online only if you say so again.

**A second model as checker.** By default the model that writes the claims also checks them. `--check-model claude-opus-5-5` (also `--check-backend`, `--check-provider`) gives the checking to another one, or set it for all studies:

```toml
[study]                       # ~/.config/hal/config.toml only; ignored in a repo's config
check_model = "claude-opus-5-5"
```

The checker is sent the claims and the passages quoted for them, nothing else. HAL says so when that means another server.

**How good is it?** `hal study --score` (with `--min 90` it fails below 90%, for automatic checks) asks questions with known answers over made-up files and grades the results by code: facts found, wrong statements that got through, disagreements shown, gaps admitted. It also tests the checker alone (`--only checks`, about 3 minutes on a small GPU) on 80 claims, most of them about [real abstracts](../crates/hal-cli/src/study/score-papers.toml); 27 are held back, so no prompt was tuned on them. Scores are kept, so you can compare models, checkers and versions; `--times 3` evens out luck. No prompt was tuned on the questions in [`score-fresh.toml`](../crates/hal-cli/src/study/score-fresh.toml), so they say more about yours. `--score FILE.toml` uses your own questions, in the form of [`score.toml`](../crates/hal-cli/src/study/score.toml).

**Web pages.** `web_read` reads one public https page as text, in sessions and studies. HAL asks once per site and shows the full address, because an address can carry data out. Unattended runs only reach sites given with `--allow-domain` (or `network.allow` in your user config); a study also reads addresses written in the question. Private, loopback, link-local and metadata addresses are refused after DNS and on every redirect, and a redirect to another site is asked for separately. It sends no cookies or keys, refuses addresses that carry what looks like a secret, and doesn't use a proxy. A page can be a PDF.

**Papers and web search.** `paper_search` looks in arXiv and OpenAlex, and `web_search` in the engine you choose. In a session HAL asks first and shows the words it would send, because they leave your machine. Studies search only when told to:

```sh
hal study --papers "How does slope change hiking speed?" --report slope.md   # also writes slope.bib
hal study --web "Who worked out Naismith's rule?"
hal study --show ID --report slope.md                                        # a report of an earlier one
```

- The model turns your question into one or two short searches, without seeing any of your files. The exact words are printed and listed with the answer.
- `--papers` reads the abstracts of the best matches and up to two full papers per part, from arXiv only. With `--full-text` it also looks for free copies elsewhere: first in Europe PMC, a public archive for the life sciences (tables included), then at the address OpenAlex gives, often a publisher's; many of those turn programs away. Papers are kept as text in `~/.cache/hal/papers` for a month. Quotes name the page. When a search finds almost nothing, HAL tries once more in other words. Studies of other animals or of machines than you asked about are left out when there are better ones. Before reading, the model says for each paper whether it can hold evidence on your question, from its title and abstract; the others are left out. Papers marked as retracted are left out, and the answer says so. HAL also looks, in OpenAlex, at what the best paper cites and what cites it; that finds original work a search by words misses.
- `--web` reads the top three pages. Without setup it searches the English Wikipedia only. For the whole web, use your own SearXNG server (its settings must allow the `json` format) or a Brave Search key:

  ```toml
  [search]                      # ~/.config/hal/config.toml only; ignored in a repo's config
  engine = "searxng"            # or "brave", with the key in BRAVE_API_KEY
  url = "http://127.0.0.1:8888"
  ```

- `--report FILE.md` writes the answer, the quotes, what wasn't established, what was searched, and references with a BibTeX file. Code puts it together from the checked record; no model writes any of it, so it can't invent a reference. `FILE.docx` makes a Word file and `FILE.html` a web page that prints well. The `/study` panel does the same, and shows how far a running study is.
- `hal study --show last --source 2` shows source 2 with its quotes in the text around them. `--compare ID ID` lists what a later study found that an earlier one didn't. `--resume ID` goes on with one that broke off or ran out: parts that were finished aren't read again.
- OpenAlex works without a key, with a small shared daily limit; set `OPENALEX_API_KEY` for your own.

**PDFs** are read with `pdftotext` (package `poppler` or `poppler-utils`) in a sandbox of its own, without network or your files. That needs bubblewrap. `read_file` opens PDFs in the workspace too, and studies search them. Scanned pages have no text and can't be read.
