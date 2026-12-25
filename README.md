# HAL

An open-source research agent for your terminal, written in Rust. Ask it a question and it finds sources, quotes them, and checks that each quote says what it claims. Point it at a repo and it works on the code. Connect your own model servers, MCP servers and data services, and it remembers what it learns about them.

HAL runs on your own machines, alone on a laptop or on-prem for a whole organization, with local models or Claude. Nothing is hosted for you and nothing phones home. [Apache-2.0](LICENSE).

## Start in five minutes

You need Linux, [Rust](https://rustup.rs), `bubblewrap` (the sandbox), `ripgrep`, and `poppler` or `poppler-utils` (to read PDFs). The five minutes don't count the first build and the model's download.

**1. Install.** This builds HAL and puts it in `~/.local/bin`:

```bash
git clone https://github.com/HimalayaAI/agentic_harness && cd agentic_harness
./install.sh
```

**2. Choose a model.** One of:

```bash
ollama pull qwen3:8b && hal --backend local --model qwen3:8b   # on your machine; about 8 GB of GPU memory
export ANTHROPIC_API_KEY=... && hal                            # Claude
```

The first start asks for a plan (*Individual* needs no account), then light or dark, then a colour. `hal doctor` says what is missing, if anything. To keep a local model as your default:

```toml
# ~/.config/hal/config.toml
backend = "local"
[local]
model = "qwen3:8b"
```

**3. Ask something.** In a session, or as commands:

```bash
hal study --papers "How does the slope of a trail change walking speed?"   # an answer with checked quotes
hal study "How does this repo handle retries?"                             # from your files only
hal -p "fix the failing test"                                              # work on the code
```

## What it does

| | |
|---|---|
| [`/study`](docs/studies.md) | Answers a question from papers, the web and your files. Code looks up every quote; a second request checks every claim; disagreements and gaps are shown. Reports as Markdown, Word or HTML with references |
| [`/research`](docs/research.md) | Runs experiments against a number you want better: propose, change, measure, keep or undo |
| [`/improve`](docs/research.md#hal-improves-itself-improve) | Tunes HAL's own instructions for your model, and keeps only what measurably helps |
| [`/batch`](docs/working.md#helper-agents-batch) | Splits a job among helper agents, and joins what they did |
| [Checks](docs/working.md) | Work counts as done when your repo's own checks pass, not when the model says so |
| [Findings](docs/findings.md) | What HAL learned, with sources, searchable, and shared by role in an organization |
| [Sandbox](docs/development.md) | Commands run without network and can't read your secrets; anything beyond the workspace asks first |

## Read on

- [Setting HAL up](docs/setup.md): plans, models, configuration, the organization server
- [Studies](docs/studies.md) · [Research runs](docs/research.md) · [Findings and roles](docs/findings.md) · [Checks and helpers](docs/working.md) · [The terminal UI and its keys](docs/ui.md)
- [Running it for an organization](docs/operations.md)
- [Working on HAL](docs/development.md): what exists, the code's layout, tests. The research behind the design is in [`findings/`](findings/README.md)

## Limits worth knowing

A checked quote proves that a source says something, not that it is true. The checker is a model too: with `qwen3:8b`, HAL's own test finds a wrong statement now and then. Answers are saved as unverified until you verify them. `hal study --score` measures your model on questions with known answers.

## License

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
