"""The mod's combat snapshot on the Python side (step 4.5a): typed debug fields, the client call,
the run log's ``combat_start`` line and the runner logging one per fight."""

import json
import urllib.error
from pathlib import Path
from typing import Any

from bot.agents.runner import play_run
from bot.bridge.actions import EndTurn
from bot.bridge.state import CombatState, parse_state
from bot.runlog import SCHEMA, RunLogger, combat_seq_of, load_run
from bot.tests.scripted import FIXTURE_DIR, raw_fixture, scripted_client

VERSION = "v0.111.1"


def _with_debug(seq: int) -> dict[str, Any]:
    """The recorded combat state, with the debug block the mod adds in step 4.5a."""
    raw = raw_fixture("combat_monster")
    card = {"id": "STRIKE_IRONCLAD", "upgrade": 0}
    raw["player"]["debug"] = {
        "combat_seq": seq,
        "draw_order": [card, {"id": "BASH", "upgrade": 1}],
        "hand": [card],
        "discard": [],
        "exhaust": [],
        "powers": [{"id": "DEMON_FORM_POWER", "amount": 2}],
    }
    for number, enemy in enumerate(raw["battle"]["enemies"]):
        enemy["debug"] = {
            "slot_name": f"slot{number}",
            "monster_id": "NIBBIT",
            "move_id": "BUTT_MOVE",
            "powers": [],
        }
    return raw


class CombatGame:
    """One fight and then game over; ``snapshots`` answers the snapshot endpoint."""

    def __init__(self, seq: int, snapshot: dict[str, Any] | None):
        self.raw = _with_debug(seq)
        self.snapshot = snapshot
        self.done = False
        self.snapshot_calls = 0

    def get(self, path: str) -> dict[str, Any]:
        if path.endswith("/profiles"):
            return {"current_profile_id": 2}
        if path.endswith("/combat_snapshot"):
            self.snapshot_calls += 1
            if self.snapshot is None:
                raise urllib.error.HTTPError(path, 404, "Not Found", {}, None)  # type: ignore[arg-type]
            return self.snapshot
        return raw_fixture("game_over") if self.done else self.raw

    def post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        self.done = self.done or body["action"] == "end_turn"
        return {"status": "ok"}


class EndTurnAgent:
    def choose(self, state, actions):
        return EndTurn()


def _play(tmp_path: Path, game: CombatGame) -> Path:
    with RunLogger.create(
        tmp_path, game_version=VERSION, agent="end", seed=1, character="IRONCLAD"
    ) as log:
        play_run(scripted_client(game), EndTurnAgent(), log=log)
    return log.path


def test_a_state_with_the_debug_block_types_it_and_one_without_still_parses():
    state = parse_state(_with_debug(4))
    assert isinstance(state, CombatState)
    assert state.player.debug.combat_seq == 4
    assert [c.id for c in state.player.debug.draw_order] == ["STRIKE_IRONCLAD", "BASH"]
    assert state.battle.enemies[0].debug.slot_name == "slot0"
    assert state.battle.enemies[0].debug.move_id == "BUTT_MOVE"
    plain = parse_state(raw_fixture("combat_monster"))
    assert plain.player.debug is None
    assert plain.battle.enemies[0].debug is None


def test_the_client_returns_the_snapshot_and_none_when_the_mod_has_none():
    snapshot = {"combat_seq": 2, "deck": []}
    assert scripted_client(CombatGame(2, snapshot)).combat_snapshot() == snapshot
    assert scripted_client(CombatGame(2, None)).combat_snapshot() is None


def test_the_runner_logs_one_snapshot_per_fight_before_its_first_step(tmp_path):
    snapshot = {"combat_seq": 7, "deck": [{"id": "STRIKE_IRONCLAD"}]}
    game = CombatGame(7, snapshot)
    path = _play(tmp_path, game)
    kinds = [json.loads(line)["kind"] for line in path.read_text().splitlines()]
    assert kinds == ["run_start", "combat_start", "step", "run_end"]
    run = load_run(path)
    assert run.combat_starts == {7: snapshot}
    [fight] = run.fights()
    assert (fight.combat_seq, fight.snapshot, len(fight.steps)) == (7, snapshot, 1)
    assert game.snapshot_calls == 1


def test_a_snapshot_of_another_fight_or_none_at_all_is_logged_as_none(tmp_path):
    for snapshot in ({"combat_seq": 6}, None):
        run = load_run(_play(tmp_path, CombatGame(7, snapshot)))
        assert run.combat_starts == {7: None}
        assert run.fights()[0].snapshot is None


def test_a_schema_1_log_still_loads_with_no_fights(tmp_path):
    path = _play(tmp_path, CombatGame(7, None))
    lines = [json.loads(line) for line in path.read_text().splitlines()]
    lines = [line for line in lines if line["kind"] != "combat_start"]
    lines[0]["schema"] = 1
    old = tmp_path / "old.jsonl"
    old.write_text("".join(json.dumps(line) + "\n" for line in lines))
    run = load_run(old)
    assert SCHEMA == 2 and run.combat_starts == {}
    assert [f.combat_seq for f in run.fights()] == [7]


def test_combat_seq_of_is_none_outside_a_fight_or_without_the_debug_block():
    assert combat_seq_of(_with_debug(3)) == 3
    assert combat_seq_of(raw_fixture("combat_monster")) is None
    assert combat_seq_of(raw_fixture("map")) is None
    assert (FIXTURE_DIR / "combat_monster.json").exists()


def test_an_overlay_after_a_combat_step_stays_in_the_fight_but_one_after_a_map_step_does_not(
    tmp_path,
):
    overlay = raw_fixture("card_select")
    combat = _with_debug(5)
    with RunLogger.create(
        tmp_path, game_version=VERSION, agent="x", seed=1, character="IRONCLAD"
    ) as log:
        for raw in (raw_fixture("map"), overlay, combat, overlay, raw_fixture("rewards"), overlay):
            log.step(raw, [], EndTurn(), True, None, 0.0, 0.0)
    [fight] = load_run(log.path).fights()
    assert [s.raw["state_type"] for s in fight.steps] == ["monster", "card_select"]
