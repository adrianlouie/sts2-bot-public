"""Shape tests for the monster, encounter and act schema (step 2.3a).

Graph invariants (closed graph, initial state exists) are not schema checks; they live in the
transform and in the committed-data tests.
"""

import copy

import pytest
from pydantic import ValidationError

from bot.extract.schema import SCHEMA_FILES, Act, Encounter, Monster


def _lambda(method: str = "<GenerateMoveStateMachine>b__0", reads=None) -> dict:
    return {"method": method, "reads": reads or [], "literals": []}


def _intent(kind: str = "Attack", cls: str = "SingleAttackIntent", damage=12, repeats=1) -> dict:
    return {
        "type": kind,
        "class_name": cls,
        "damage": damage,
        "repeats": repeats,
        "card_count": None,
        "computed": [],
    }


def _monster(**overrides) -> dict:
    """Nibbit-shaped: a conditional INIT branch into a BUTT -> SLICE -> HISS cycle."""
    monster = {
        "id": "NIBBIT",
        "class_name": "Nibbit",
        "in_act_pool": True,
        "graph": {
            "initial": "INIT_MOVE",
            "states": [
                {
                    "kind": "conditional",
                    "id": "INIT_MOVE",
                    "branches": [
                        {"to": "HISS_MOVE", "condition": _lambda(reads=["Nibbit.get_IsFront"])},
                        {"to": "SLICE_MOVE", "condition": None},
                    ],
                },
                {
                    "kind": "move",
                    "id": "BUTT_MOVE",
                    "title": "Butt",
                    "follow_up": "SLICE_MOVE",
                    "must_perform_once": False,
                    "effect": None,
                },
                {
                    "kind": "move",
                    "id": "SLICE_MOVE",
                    "title": None,
                    "follow_up": "HISS_MOVE",
                    "must_perform_once": False,
                    "effect": _lambda("SliceMove"),
                },
                {
                    "kind": "move",
                    "id": "HISS_MOVE",
                    "title": "Hiss",
                    "follow_up": "BUTT_MOVE",
                    "must_perform_once": False,
                    "effect": None,
                },
            ],
        },
        "variants": [
            {
                "min_ascension": 0,
                "hp": {"min": 42, "max": 46},
                "numbers": {"ButtDamage": 12, "SliceBlock": 5},
                "intents": {"BUTT_MOVE": [_intent()]},
            },
            {
                "min_ascension": 8,
                "hp": {"min": 44, "max": 48},
                "numbers": {"ButtDamage": 12, "SliceBlock": 6},
                "intents": {"BUTT_MOVE": [_intent()]},
            },
        ],
        "overrides": ["GenerateAnimator"],
        "consts": {},
        "text": {"name": "Nibbit", "name_key": "NIBBIT.name"},
    }
    monster.update(overrides)
    return monster


def _random_node(**branch) -> dict:
    entry = {
        "to": "A_MOVE",
        "weight": 1.0,
        "weight_lambda": None,
        "repeat": "CannotRepeat",
        "max_times": None,
        "cooldown": 0,
    }
    entry.update(branch)
    return {"kind": "random", "id": "PICK", "branches": [entry]}


def _encounter(**overrides) -> dict:
    encounter = {
        "id": "BOWLBUGS_WEAK",
        "class_name": "BowlbugsWeak",
        "in_act_pool": True,
        "room_type": "Monster",
        "is_weak": True,
        "tags": [],
        "slots": [],
        "possible_monsters": ["BOWLBUG_EGG", "BOWLBUG_NECTAR"],
        "gives_rewards": True,
        "gold": [
            {"min_ascension": 0, "min": 10, "max": 20},
            {"min_ascension": 3, "min": 7, "max": 15},
        ],
        "lineups": None,
        "overrides": ["GenerateMonsters"],
        "consts": {},
        "text": {"title": "Bowlbugs", "title_key": "BOWLBUGS_WEAK.title"},
    }
    encounter.update(overrides)
    return encounter


def _act(**overrides) -> dict:
    act = {
        "id": "OVERGROWTH",
        "class_name": "Overgrowth",
        "deprecated": False,
        "number_of_weak_encounters": 3,
        "weak": ["BOWLBUGS_WEAK"],
        "regular": [],
        "elite": [],
        "boss": [],
        "boss_discovery_order": [],
    }
    act.update(overrides)
    return act


def test_a_valid_monster_parses():
    monster = Monster.model_validate(_monster())
    assert monster.variants[1].hp.max == 48
    assert [s.kind for s in monster.graph.states] == ["conditional", "move", "move", "move"]


def test_a_valid_encounter_and_act_parse():
    assert Encounter.model_validate(_encounter()).gold[1].min == 7
    assert Encounter.model_validate(_encounter(in_act_pool=False)).in_act_pool is False
    assert Act.model_validate(_act()).weak == ["BOWLBUGS_WEAK"]


def test_schema_rejects_an_unknown_intent_type_from_a_future_patch():
    data = _monster()
    data["variants"][0]["intents"]["BUTT_MOVE"][0]["type"] = "Charge"
    with pytest.raises(ValidationError, match="type"):
        Monster.model_validate(data)


def test_schema_rejects_an_unknown_repeat_type():
    data = _monster()
    data["graph"]["states"].append(_random_node(repeat="CanRepeatSometimes"))
    with pytest.raises(ValidationError, match="repeat"):
        Monster.model_validate(data)


def test_schema_rejects_an_unknown_room_type():
    with pytest.raises(ValidationError, match="room_type"):
        Encounter.model_validate(_encounter(room_type="Arena"))


def test_schema_rejects_an_unknown_encounter_tag():
    with pytest.raises(ValidationError, match="tags"):
        Encounter.model_validate(_encounter(tags=["Dragons"]))


def test_graph_state_kind_selects_the_model():
    data = _monster()
    data["graph"]["states"].append(_random_node(weight=2.5, repeat="CanRepeatXTimes", max_times=2))
    random = Monster.model_validate(data).graph.states[-1]
    assert random.kind == "random"
    assert (random.branches[0].weight, random.branches[0].max_times) == (2.5, 2)


def test_a_move_state_rejects_branches():
    data = _monster()
    data["graph"]["states"][1]["branches"] = []
    with pytest.raises(ValidationError, match="branches"):
        Monster.model_validate(data)


def test_an_unknown_state_kind_is_rejected():
    data = _monster()
    data["graph"]["states"][1]["kind"] = "loop"
    with pytest.raises(ValidationError, match="kind"):
        Monster.model_validate(data)


@pytest.mark.parametrize(
    ("model", "build"), [(Monster, _monster), (Encounter, _encounter), (Act, _act)]
)
def test_schema_rejects_an_unexpected_field(model, build):
    with pytest.raises(ValidationError, match="surprise"):
        model.model_validate({**copy.deepcopy(build()), "surprise": 1})


def test_new_schema_files_are_registered():
    assert {"monsters.schema.json", "encounters.schema.json", "acts.schema.json"} <= set(
        SCHEMA_FILES
    )


def test_an_encounter_must_say_whether_it_is_in_an_act_pool():
    data = _encounter()
    del data["in_act_pool"]
    with pytest.raises(ValidationError, match="in_act_pool"):
        Encounter.model_validate(data)
