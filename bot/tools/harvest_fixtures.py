"""Harvest bridge fixtures from run logs, so a patch does not need a human to reach every screen.

A developer tool at the edge of the data flow (game -> bridge -> logs -> **fixtures**). A random
agent plays runs (``uv run python -m bot.agents.random_agent --runs 5 --log-dir runs``); this tool
reads the JSONL logs (``bot.runlog``) and saves the first raw state of each screen type under
``bot/tests/fixtures/<game version>/`` with the same names ``bot.tools.record_fixture`` uses.
Screens the runs never reached are listed, so they can be recorded by hand.

Fixtures that already exist are left alone (some are hand-carried or hand-recorded, see the
``CARRIED_OVER.md`` next to them); ``--force`` overwrites them. ``--version`` must match the game
version the logs were recorded on, which every log line carries.

Usage: ``uv run python -m bot.tools.harvest_fixtures runs/<game version> --version <game version>
[--force]``
"""

from __future__ import annotations

import argparse
import sys
from collections.abc import Collection, Iterable
from pathlib import Path
from typing import Any

from bot.runlog import LoggedRun, load_run
from bot.tools.record_fixture import ALL_SCREENS, FIXTURES_ROOT, REQUIRED_SCREENS, record


def _screen_for(state_type: Any) -> str | None:
    """The fixture name for a bridge ``state_type``, or None if it has no fixture."""
    return next((name for name, types in ALL_SCREENS.items() if state_type in types), None)


def harvest(
    states: Iterable[dict[str, Any]],
    version: str,
    root: Path = FIXTURES_ROOT,
    skip: Collection[str] = (),
) -> dict[str, Path]:
    """Save the first raw state seen for each screen and return ``{screen: path}``.

    Screens named in ``skip`` are not written (the caller keeps an existing fixture for them).
    """
    recorded: dict[str, Path] = {}
    for state in states:
        screen = _screen_for(state.get("state_type"))
        if screen is not None and screen not in recorded and screen not in skip:
            recorded[screen] = record(screen, state, version, root)
    return recorded


def _states_of(run: LoggedRun) -> Iterable[dict[str, Any]]:
    """Every raw state of a run, then the game-over state that only ``run_end`` keeps."""
    yield from (step.raw for step in run.steps)
    if run.end and run.end.get("final_state"):
        yield run.end["final_state"]


def main(argv: list[str] | None = None) -> int:
    """Command line entry: harvest from every ``*.jsonl`` log in a directory."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("log_dir", type=Path, help="folder of run logs, e.g. runs/v0.111.1")
    parser.add_argument("--version", required=True, help="game version the logs were recorded on")
    parser.add_argument("--force", action="store_true", help="overwrite fixtures that exist")
    args = parser.parse_args(argv)

    paths = sorted(args.log_dir.glob("*.jsonl"))
    if not paths:
        print(f"error: no .jsonl run logs in {args.log_dir}", file=sys.stderr)
        return 1
    try:
        runs = [(path, load_run(path)) for path in paths]
    except ValueError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    for path, run in runs:
        logged = run.header.get("game_version")
        if logged != args.version:
            print(
                f"error: {path} was recorded on {logged!r} but --version says {args.version!r}",
                file=sys.stderr,
            )
            return 1
    kept = set()
    if not args.force:
        kept = {n for n in ALL_SCREENS if (FIXTURES_ROOT / args.version / f"{n}.json").is_file()}
    recorded = harvest(
        (state for _, run in runs for state in _states_of(run)), args.version, FIXTURES_ROOT, kept
    )
    for path in (recorded[name] for name in sorted(recorded)):
        print(f"saved {path}")
    for name in sorted(kept):
        print(f"kept existing {name} (use --force to overwrite)")
    missing = sorted(set(ALL_SCREENS) - set(recorded) - kept)
    for screen in missing:
        kind = "REQUIRED" if screen in REQUIRED_SCREENS else "optional"
        print(f"not reached ({kind}): {screen}", file=sys.stderr)
    return 1 if any(s in REQUIRED_SCREENS for s in missing) else 0


if __name__ == "__main__":
    sys.exit(main())
