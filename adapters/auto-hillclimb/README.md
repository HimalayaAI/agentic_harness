# HAL as a target for auto-hillclimb

[auto-hillclimb](https://github.com/interstellarninja/auto-hillclimb) improves agent harnesses against a benchmark. This package lets it improve HAL. For your own test cases, `hal improve` is built in and simpler; use this to run HAL on auto-hillclimb's benchmarks and proposers.

A climb may change one file, `playbook.md`: the lessons HAL adds to its instructions, one per line starting with `- `. Each case is one unattended `hal -p` run with a throwaway profile. HAL needs bubblewrap.

```bash
cd auto-hillclimb && uv sync
uv pip install -e ../agentic_harness/adapters/auto-hillclimb   # again after every plain `uv sync`
```

```yaml
target: hal
target_options:
  model: claude-opus-5-5        # required
  backend: anthropic            # or local, with base_url: http://127.0.0.1:11434/v1
  max_agent_cost_usd: 1.0       # per case
surface: {kind: hal, root: ./harness, include: [playbook.md]}
```

- `ANTHROPIC_API_KEY` and `OPENAI_API_KEY` are passed to HAL when set; nothing else in your environment is, apart from `PATH`, `HOME` and `LANG`.
- `AUTO_HILLCLIMB_HAL` names another `hal` program.
- To use a winner, copy its `playbook.md` to `~/.config/hal/playbooks/<model>.md`.
- Cases staged in a container and the `interactive` and `auto` modes aren't supported.

Test, offline, from the auto-hillclimb clone: `.venv/bin/python ../agentic_harness/adapters/auto-hillclimb/tests/test_climb.py`
