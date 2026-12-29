"""Shared test doubles: a fake clock and a tiny scripted game behind the bridge's transport.

Used by the runner, random-agent and run-log tests so none of them needs the live game.
"""

import json
from typing import Any

from bot.bridge.client import BridgeClient
from bot.tools.record_fixture import FIXTURES_ROOT

FIXTURE_DIR = FIXTURES_ROOT / "v0.111.1"


def raw_fixture(name: str) -> dict:
    """Load a recorded raw state of game v0.111.1 by file name, without the extension."""
    return json.loads((FIXTURE_DIR / f"{name}.json").read_text())


class FakeClock:
    """A clock whose ``sleep`` advances it, so polling loops finish without real waiting."""

    def __init__(self):
        self.now = 0.0

    def time(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.now += seconds


class ScriptedGame:
    """A tiny game: map -> rewards (claim the gold, proceed) -> game over.

    ``rewards`` can be told to ignore claims (like a full-potion claim) or the map to reject a
    node, to exercise the runner's stuck and invalid-action handling.
    """

    def __init__(self, ignore_claims: bool = False, reject_first_move: bool = False):
        self.screen = "map"
        self.ignore_claims = ignore_claims
        self.reject_first_move = reject_first_move
        self.claimed = False
        self.posts: list[dict] = []

    def get(self, path: str) -> dict[str, Any]:
        if path.endswith("/profiles"):
            return {"current_profile_id": 2}
        if self.screen == "map":
            return raw_fixture("map")
        if self.screen == "rewards":
            raw = raw_fixture("rewards")
            if self.claimed:
                raw["rewards"]["items"] = raw["rewards"]["items"][1:]
            return raw
        return raw_fixture("game_over")

    def post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        self.posts.append(body)
        action = body["action"]
        if action == "choose_map_node":
            if self.reject_first_move:
                self.reject_first_move = False
                return {"status": "error", "error": "Invalid node"}
            self.screen = "rewards"
        elif action == "claim_reward":
            if not self.ignore_claims:
                self.claimed = True
        elif action == "proceed":
            self.screen = "game_over"
        return {"status": "ok"}


def scripted_client(game: ScriptedGame, timeout: float = 1.0) -> BridgeClient:
    """A bridge client over ``game`` with a fake clock."""
    clock = FakeClock()
    return BridgeClient(
        transport=game, poll_interval=0.1, timeout=timeout, clock=clock.time, sleep=clock.sleep
    )
