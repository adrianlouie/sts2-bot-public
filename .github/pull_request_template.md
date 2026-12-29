## Step
<!-- Plan step ID and title, e.g. 1.2 Bridge client -->

## What changed
-

## Test evidence
<!-- Acceptance test from docs/PLAN.md and its result. Paste output or name the tests. -->
- [ ] `cargo test` / `cargo clippy -- -D warnings` / `cargo fmt --check` (if `sim/` changed)
- [ ] `uv run pytest` / `uv run ruff check` / `uv run ruff format --check`
- [ ] Live check against the game (if the bridge or an agent changed)

## Game version
<!-- From release_info.json, e.g. v0.113.1. Results and fixtures in this PR were made on it. -->

## Eval
<!-- For agent changes: win rate, 95% Wilson interval, runs, character, Ascension, seeds. Delete if not applicable. -->

## Docs
- [ ] `docs/PLAN.md` checkbox ticked for this step
