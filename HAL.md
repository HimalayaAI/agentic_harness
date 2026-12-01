# Working on HAL itself

- Rust workspace, edition 2024. Crates are in `crates/`; see README "Layout". Keep crate boundaries: `hal-proto` has no deps on the others, `hal-policy` stays pure (no IO), and `hal-core` never touches the terminal.
- Before saying you're done: `cargo fmt --all && cargo clippy --workspace --all-targets && cargo test --workspace`. Clippy must be clean.
- The transcript format is Anthropic-shaped and append-only. Never mutate earlier messages, system blocks or the tool list mid-session; it breaks the prompt cache and thinking replay.
- New tools: add a `ToolSpec` with accurate `effects` and `parallel_safe`, write actionable errors (`CODE: what happened` plus `hint:`), cap output with `cap_output`, and add tests.
- Design rationale lives in `findings/` (start at `findings/00-execution-playbook.md`). Cite the section when a change follows from it.
