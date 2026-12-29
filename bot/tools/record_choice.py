"""Save one logged decision state as a choice fixture (step 3.2).

A developer tool off the data flow (run logs -> **fixtures**): the out-of-combat rules of
``bot.agents.choices`` are tested against states the bot really met, and every such state is
already in a run log (``bot.runlog``). This copies one step's raw state, unmodified, to
``bot/tests/fixtures/<game version>/choices/<name>.json`` together with where it came from.

The fixtures live in the ``choices/`` subfolder because the bridge tests glob every ``*.json``
directly in the version folder (see ``CARRIED_OVER.md`` next to the recorded screens).

Usage: ``uv run python -m bot.tools.record_choice <log> <step> <name>``
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

from bot.runlog import load_run
from bot.tools.record_fixture import FIXTURES_ROOT

_NAME = re.compile(r"^[a-z0-9_]+$")


def record_choice(log: Path, step: int, name: str, root: Path = FIXTURES_ROOT) -> Path:
    """Write step ``step`` of run log ``log`` as ``<root>/<game version>/choices/<name>.json``.

    The file holds ``source`` (``<log file name>:<step>``), ``game_version`` (from the log, so a
    fixture can never be mistaken for another version's) and the raw ``state``.

    Raises:
        ValueError: ``name`` is not lower snake case, the log has no such step, or it has no
            game version.
    """
    if not _NAME.match(name):
        raise ValueError(f"fixture name {name!r} must be lower snake case")
    run = load_run(log)
    version = run.header.get("game_version")
    if not version:
        raise ValueError(f"{log} has no game_version in its header")
    found = next((s for s in run.steps if s.step == step), None)
    if found is None:
        raise ValueError(f"{log} has no step {step}")
    path = root / version / "choices" / f"{name}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = {"source": f"{log.name}:{step}", "game_version": version, "state": found.raw}
    path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n")
    return path


def main(argv: list[str] | None = None) -> int:
    """Command line entry: record one step as a choice fixture and print where it went."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("log", type=Path, help="a run log (.jsonl)")
    parser.add_argument("step", type=int, help="the step number inside the log")
    parser.add_argument("name", help="fixture name, lower snake case")
    args = parser.parse_args(argv)
    try:
        print(record_choice(args.log, args.step, args.name))
    except (ValueError, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
