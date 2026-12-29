"""The extracted monsters must agree with fights recorded from the real game.

The three combat fixtures (``combat_monster``, ``combat_elite``, ``combat_boss``) were captured
from the live game over the bridge, so they are independent of the extractor: HP and the displayed
intent damage come straight from the running game. Each was recorded at Ascension 0 on round 1,
before the player had played a card, so the intent label is a monster's base damage.

Pinned to v0.111.1 like the other data tests: a patch means re-record the fixtures, re-extract,
and update this test's target version.
"""

import json
import re
from pathlib import Path

import pytest

from bot.tools.record_fixture import FIXTURES_ROOT

FIGHTS = FIXTURES_ROOT / "v0.111.1"
DATA = Path(__file__).resolve().parents[2] / "data" / "v0.111.1" / "monsters.json"
FIXTURES = ["combat_monster", "combat_elite", "combat_boss"]


@pytest.fixture(scope="module")
def monsters() -> dict:
    return {m["id"]: m for m in json.loads(DATA.read_text())["monsters"]}


def _fight(name: str) -> dict:
    return json.loads((FIGHTS / f"{name}.json").read_text())


def _monster_id(entity_id: str) -> str:
    """``NIBBIT_0`` -> ``NIBBIT``: the bridge numbers each enemy of a kind in a fight."""
    return re.sub(r"_\d+$", "", entity_id)


@pytest.mark.parametrize("name", FIXTURES)
def test_the_fixtures_are_at_ascension_zero_with_no_player_debuffs(name):
    """Guards the assumption behind the comparison: a re-recorded fixture must still fit it."""
    fight = _fight(name)
    assert fight["run"]["ascension"] == 0, f"{name} is not Ascension 0: compare another variant"
    assert fight["battle"]["round"] == 1, f"{name} is past round 1: intents may have changed"
    assert fight["player"]["status"] == [], f"{name}: a player debuff changes displayed damage"


@pytest.mark.parametrize("name", FIXTURES)
def test_recorded_live_fights_agree_with_the_extracted_monsters(name, monsters):
    enemies = _fight(name)["battle"]["enemies"]
    assert enemies, f"{name} has no enemies"
    for enemy in enemies:
        monster = monsters[_monster_id(enemy["entity_id"])]
        base = next(v for v in monster["variants"] if v["min_ascension"] == 0)
        assert base["hp"]["min"] <= enemy["max_hp"] <= base["hp"]["max"], (
            f"{enemy['entity_id']}: live HP {enemy['max_hp']} is outside the extracted "
            f"{base['hp']['min']}-{base['hp']['max']}"
        )
        # The bridge reports one intent per attack as the damage text: "12" for one hit and "1x3"
        # for three hits of 1 (seen live on a Phantasmal Gardener, step 2.5; docs/BRIDGE.md).
        labels = {
            str(intent["damage"])
            if intent["repeats"] == 1
            else f"{intent['damage']}x{intent['repeats']}"
            for intents in base["intents"].values()
            for intent in intents
            if intent["type"] == "Attack"
        }
        for intent in enemy["intents"]:
            if intent["type"] == "Attack":
                assert intent["label"] in labels, (
                    f"{enemy['entity_id']}: live attack {intent['label']} is not one of the "
                    f"extracted A0 attacks {sorted(labels)}"
                )
