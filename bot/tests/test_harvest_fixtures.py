"""Tests for harvesting fixtures from run logs (step 2.3 re-target to v0.111.1)."""

import json

from bot.tools.harvest_fixtures import harvest
from bot.tools.record_fixture import REQUIRED_SCREENS


def _states(*types: str) -> list[dict]:
    return [{"state_type": t, "marker": i} for i, t in enumerate(types)]


def test_first_state_of_each_screen_wins_and_combat_types_map_to_combat_names(tmp_path):
    states = _states("map", "monster", "map", "elite", "boss", "monster")
    recorded = harvest(states, "v9.9.9", tmp_path)
    assert set(recorded) == {"map", "combat_monster", "combat_elite", "combat_boss"}
    assert json.loads(recorded["map"].read_text())["marker"] == 0
    assert json.loads(recorded["combat_monster"].read_text())["marker"] == 1


def test_unknown_state_types_are_ignored(tmp_path):
    assert harvest(_states("menu", "nonsense"), "v9.9.9", tmp_path) == {}


def test_every_required_screen_name_is_reachable_from_a_state_type(tmp_path):
    states = [{"state_type": next(iter(types))} for types in REQUIRED_SCREENS.values()]
    assert set(harvest(states, "v9.9.9", tmp_path)) == set(REQUIRED_SCREENS)
