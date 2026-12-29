# Slay the Spire 2 bot

A local AI that plays Slay the Spire 2 (STS2) through a game mod and aims to win runs at the
highest Ascension with every character. Everything runs on this Mac: no external or LLM APIs at
any stage, including play, training and data extraction.

Status and next steps live in `docs/PLAN.md`, not here. Where to get the
game mods and tools: `docs/SETUP.md`. Terms: `docs/GLOSSARY.md`.

## Stack
- **C# (.NET 9)** for anything inside the game: the bridge mod, built against the game's
  `sts2.dll`, `GodotSharp.dll` and `0Harmony.dll`. Harmony patches only, never edits to game files.
- **Rust** for the simulator and search (`sim/`), exposed to Python through PyO3/maturin.
- **Python 3.13 + uv** for the bridge client, extraction, the agents, training and evaluation
  (`bot/`). PyTorch on MPS for models. Ruff and pytest.

## Architecture
- `mod/`: our fork of the community STS2MCP bridge mod (MIT, `mod/README.md`): its localhost REST
  API is what the bot uses. We forked it when game v0.111.1 broke it, and extend it only if it
  lacks something (speed, hidden state such as draw order
  or RNG).
- `bot/bridge/`: typed client for the live game: read state, send one action, wait for the next
  stable state. The only code that talks to the game.
- `tools/ModelDump/`: C# console tool that loads `sts2.dll` by reflection, with no game running,
  and dumps the models to raw JSON. The only extraction code that touches the DLL.
- `tools/RngVectors/`: C# tool that calls the game's own RNG, hash and shuffle code and writes
  `sim/tests/fixtures/<version>/rng_vectors.json`, which the sim's tests must match bit for bit.
- `bot/extract/`: turns that dump and the `.pck` rules text into `data/<game-version>/*.json`
  (cards, relics, monsters, encounters, acts, potions, powers, events and enchantments), validated
  against `data/schema/`. It also diffs two versions.
- `sim/`: Rust simulator of combat, then of the whole run. It is **data-driven**: content comes
  from `data/<game-version>/`, and only new mechanics need code.
- `bot/agents/`: decision layers. Combat is search over the simulator (beam search, then MCTS
  over draws). Out-of-combat choices (card rewards, map, shop, events, rest, relics) use a learned
  value model with a heuristic fallback.
- `bot/learn/`: featurizers, models, self-play and training.
- `bot/eval/`: win rate by character and Ascension on fixed seeds, in the simulator and live.
- Data flow: game → bridge → state → agent → action → bridge → game. Offline: decompiled game →
  extract → data → sim → self-play → model → agent.

## Patch resilience (applies to every phase)
- Every data file, log line, model checkpoint and eval result is tagged with the game version
  from `release_info.json` (for example `v0.107.1`).
- Cards and relics enter models as **features** (cost, damage, block, hits, keywords, effect
  tokens, a local text embedding of the rules text), never as a bare ID embedding. A buffed or new
  card then needs no retraining from scratch.
- A patch is handled by the pipeline in `docs/PLAN.md` Phase 7: extract, diff, update the sim,
  differential-test against live logs, fine-tune, then promote the model only if it beats the old
  one.
- Keep a copy of the game folder for the version we train on. Steam auto-updates, so after an
  update, check `release_info.json` before trusting any sim result.

## Conventions
- The simulator must agree with the real game. Every mechanic gets a test, and differential
  tests replay recorded live fights in the sim and fail on the first divergent step.
- RNG is explicit and seeded everywhere (sim, self-play, evals) so any result can be reproduced.
- Evals report win rate with a 95% Wilson interval and the number of runs. Never claim an
  improvement whose interval overlaps the baseline's.
- Decompiled game code and extracted raw assets stay out of git (`decompiled/` is ignored).
  `data/` holds only the structured JSON we derive. The repo stays private.
- Credit what we build on: mods, papers, other bots. `docs/CREDITS.md` lists them, with licence.
  Never copy code without its licence notice.
- Live-game actions go only through `bot/bridge/`. A bot run uses a disposable profile, never the
  user's main save.

## Comments and documentation
- Every module opens with a header comment: its purpose and where it sits in the data flow.
- Every public function, struct and class gets a doc comment (Rust `///`, Python docstrings,
  C# `///`). Cite the source for any game rule taken from decompiled code, by class and method.
- Comment the why, not the what. No commented-out code. A `TODO` names its plan step, for
  example `TODO(4.3)`.
- Tests are named for the behaviour they check.

## Commands
- `cargo test` · `cargo clippy -- -D warnings` · `cargo fmt --check` (in `sim/`)
- `cargo clippy --all-targets -- -D warnings` · `cargo fmt --check` (in `sim/py/`, the PyO3 bindings;
  `uv sync` builds them, and after a Rust change `uv sync --reinstall-package sts2-sim` if uv serves a stale build)
- `uv run pytest` · `uv run ruff check` · `uv run ruff format --check` (in the repo root)
- Extract cards and relics: `uv run python -m bot.extract cards-relics` (`--check` to detect drift)
- Extract monsters, encounters and acts: `uv run python -m bot.extract monsters-encounters` (`--check` too)
- Extract potions and powers: `uv run python -m bot.extract potions-powers` (`--check` too)
- Extract events, ancients and act event pools: `uv run python -m bot.extract events` (`--check` too)
- Extract enchantments: `uv run python -m bot.extract enchantments` (`--check` too)
- Report what a patch changed: `uv run python -m bot.extract diff <old-version> <new-version>`
- Bridge smoke test with the game running: `curl -s http://localhost:15526/api/v1/singleplayer`

## Phase audits
- After the last step of every phase is merged, run a debug and test audit before the next
  phase. It covers the finished phase and every phase before it.
- Run all the commands above and fix every failure and warning.
- Review each module in scope for bugs: edge cases (empty hand, zero energy, dead enemies,
  full potion slots), sim-versus-game divergence, and stale data from an older game version.
- Strengthen thin tests, check that the interfaces between phases still hold, and check that
  comments and docs are still true.
- Land fixes as their own PR, `audit/phase-N`.

## Git
- One plan step per branch and per PR; squash merge; CI must pass.
- **Finishing a step is automatic.** When a step's acceptance test and every command in
  "Commands" pass and the docs (`docs/PLAN.md` tick) are
  updated and committed, push the branch and open the PR without asking (the user's standing
  approval). Use a short title and a body with a summary and the checks run, with no Claude
  footer. Do not merge before CI is green.
- Never add a `Co-Authored-By: Claude` trailer to commits, and no "Generated with Claude Code"
  footer on PR descriptions.
