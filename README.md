# sts2-bot

A local AI that plays Slay the Spire 2, with no external or LLM APIs at play time. Work in progress.

- **`mod/`** (C#): a fork of the [STS2MCP](https://github.com/Gennadiyev/STS2MCP) bridge mod (MIT, see
  `mod/LICENSE`). It exposes the live game state and actions over a localhost REST API.
- **`bot/`** (Python): a typed client for that API, heuristic agents, run logging, evaluation, and the
  extractors that turn an installed copy of the game into versioned, schema-validated JSON.
- **`sim/`** (Rust): a data-driven combat simulator that reproduces the game's random number generator
  bit for bit, with Python bindings through PyO3. It is checked by replaying recorded fights.
- **`tools/`** (C#): console tools that read the game's models and random number generator.

Next: tree search over the simulator, then PyTorch models for deck building and pathing.
Setup: `docs/SETUP.md`. Roadmap: `docs/PLAN.md`. Credits: `docs/CREDITS.md`.

## What is left out of this copy

This is a public copy of a private working repository, without its commit history. The game's own text
is not included, so these are missing:

- `data/<version>/`: cards, relics, monsters and events extracted from the game
- recorded game states used as test fixtures, and the tests that quote card or event text

With your own installed copy of the game, `uv run python -m bot.extract --help` lists the commands that
regenerate the data. Tests that need the data or the recordings fail without them, so CI here runs the
linters and the random number generator tests only.

This is an unofficial fan project, not affiliated with or endorsed by Mega Crit.
