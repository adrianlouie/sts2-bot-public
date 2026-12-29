"""The random baseline: picks a uniformly random legal action, with a seeded generator.

Sits in the agent layer of the data flow (state -> legal actions -> ``RandomAgent.choose`` ->
action). It exists to prove the bridge can carry a whole run (step 1.3) and as the floor every
later agent must beat (step 3.1). Run it live with
``uv run python -m bot.agents.random_agent --runs 10 --seed 0``.
"""

from __future__ import annotations

import argparse
import json
import random
import sys
from dataclasses import asdict
from pathlib import Path

from bot.agents.runner import RunResult, play_run
from bot.agents.selection import SelectionDriver, is_selection
from bot.bridge.actions import Action
from bot.bridge.client import BridgeClient
from bot.bridge.menu import start_run
from bot.bridge.state import GameState
from bot.runlog import RunLogger


class RandomAgent:
    """Chooses uniformly among the legal actions. The seed makes a run's choices repeatable.

    Card-selection screens are the exception: ``SelectionDriver`` (``bot.agents.selection``) runs
    their pick-until-confirm sequence, because clicking at random wedged an enchant screen live
    (step 1.3, docs/BRIDGE.md). Only which card to pick is random here.
    """

    def __init__(self, seed: int):
        """Create an agent whose choices are determined by ``seed``."""
        self._rng = random.Random(seed)
        self._selection = SelectionDriver()

    def choose(self, state: GameState, actions: list[Action]) -> Action:
        """Pick one of ``actions`` (never empty): at random, except on selection screens."""
        if not is_selection(actions):
            self._selection.reset()
            return self._rng.choice(actions)
        return self._selection.choose(state, actions, lambda _state, fresh: self._rng.choice(fresh))


def run_many(
    client: BridgeClient,
    runs: int,
    seed: int,
    character: str = "IRONCLAD",
    log_dir: Path | None = Path("runs"),
) -> list[RunResult]:
    """Play ``runs`` live runs from the menus to game over, with agent seed ``seed + i``.

    With ``log_dir`` each run writes a JSONL log under ``log_dir/<game version>/`` (step 1.4); a
    run that raises still leaves its log, ending in the error. ``None`` turns logging off.
    """
    results = []
    version = client.game_version() if log_dir is not None else ""
    for i in range(runs):
        start_run(client, character=character)
        agent = RandomAgent(seed + i)
        if log_dir is None:
            results.append(play_run(client, agent))
            continue
        with RunLogger.create(
            log_dir, game_version=version, agent="random", seed=seed + i, character=character
        ) as log:
            results.append(play_run(client, agent, log=log))
    return results


def main(argv: list[str] | None = None) -> int:
    """Command line entry: play live runs and print one JSON line per run."""
    parser = argparse.ArgumentParser(description="Random legal-action agent on the live game.")
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--character", default="IRONCLAD")
    parser.add_argument("--log-dir", type=Path, default=Path("runs"), help="where run logs go")
    parser.add_argument("--no-log", action="store_true", help="do not write run logs")
    args = parser.parse_args(argv)
    client = BridgeClient()
    for result in run_many(
        client, args.runs, args.seed, args.character, None if args.no_log else args.log_dir
    ):
        print(json.dumps(asdict(result)), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
