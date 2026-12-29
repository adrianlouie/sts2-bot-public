"""Tests for the data schemas: enums, var kinds, and the generated JSON Schema files."""

from pathlib import Path

import pytest
from pydantic import ValidationError

from bot.extract.schema import (
    KNOWN_VAR_KINDS,
    SCHEMA_FILES,
    SCHEMA_VERSION,
    Card,
    Event,
    EventsFile,
    Potion,
    Power,
    json_schema_text,
)

SCHEMA_DIR = Path(__file__).resolve().parents[2] / "data" / "schema"


def _card(**overrides) -> dict:
    card = {
        "id": "BASH",
        "class_name": "Bash",
        "pool": "IRONCLAD_CARD_POOL",
        "character": "ironclad",
        "type": "Attack",
        "rarity": "Basic",
        "target": "AnyEnemy",
        "cost": {"energy": 2, "x": False},
        "star_cost": None,
        "keywords": [],
        "tags": [],
        "vars": [{"name": "Damage", "kind": "DamageVar", "base": 8}],
        "upgrades": [],
        "upgrade_in_effect_code": False,
        "overrides": ["OnPlay"],
        "consts": {},
        "multiplayer": "any",
        "generated_in_combat": True,
        "generated_by_modifiers": True,
        "gains_block": False,
        "orb_evoke_type": "None",
        "deprecated": False,
        "text": {"title": "Bash", "description": "x", "title_key": "a", "description_key": "b"},
    }
    card.update(overrides)
    return card


def test_a_valid_card_parses():
    assert Card.model_validate(_card()).id == "BASH"


def test_schema_rejects_unknown_card_type():
    with pytest.raises(ValidationError, match="type"):
        Card.model_validate(_card(type="Spell"))


def test_schema_rejects_an_unknown_keyword_from_a_future_patch():
    with pytest.raises(ValidationError, match="keywords"):
        Card.model_validate(_card(keywords=["Phasing"]))


def test_schema_rejects_an_unexpected_field():
    with pytest.raises(ValidationError, match="surprise"):
        Card.model_validate(_card(surprise=1))


def _potion(**overrides) -> dict:
    potion = {
        "id": "FIRE_POTION",
        "class_name": "FirePotion",
        "pool": "SHARED_POTION_POOL",
        "character": None,
        "rarity": "Common",
        "usage": "CombatOnly",
        "target": "AnyEnemy",
        "can_be_generated_in_combat": True,
        "vars": [{"name": "Damage", "kind": "DamageVar", "base": 20}],
        "overrides": ["OnUse"],
        "consts": {},
        "deprecated": False,
        "text": {"title": "Fire", "description": "x", "title_key": "a", "description_key": "b"},
    }
    potion.update(overrides)
    return potion


def _power(**overrides) -> dict:
    power = {
        "id": "STRENGTH_POWER",
        "class_name": "StrengthPower",
        "type": "Buff",
        "stack_type": "Counter",
        "instance_type": "None",
        "allow_negative": True,
        "scale_in_multiplayer": False,
        "vars": [],
        "overrides": [],
        "consts": {},
        "text": {
            "title": "Strength",
            "description": "x",
            "smart_description": None,
            "remote_description": None,
            "title_key": "a",
            "description_key": "b",
        },
    }
    power.update(overrides)
    return power


def test_valid_potion_and_power_parse():
    assert Potion.model_validate(_potion()).rarity == "Common"
    assert Power.model_validate(_power()).stack_type == "Counter"


@pytest.mark.parametrize(
    ("model", "build", "field", "value"),
    [
        (Potion, _potion, "rarity", "Legendary"),
        (Potion, _potion, "usage", "Passive"),
        (Power, _power, "type", "Neutral"),
        (Power, _power, "stack_type", "Duration"),
        (Power, _power, "instance_type", "PerTurn"),
    ],
)
def test_schema_rejects_an_enum_value_from_a_future_patch(model, build, field, value):
    with pytest.raises(ValidationError, match=field):
        model.model_validate(build(**{field: value}))


def _refs(**overrides) -> dict:
    refs = {
        k: []
        for k in (
            "relics",
            "cards",
            "potions",
            "powers",
            "encounters",
            "enchantments",
            "afflictions",
        )
    }
    refs.update(overrides)
    return refs


def _event(**overrides) -> dict:
    event = {
        "id": "AROMA_OF_CHAOS",
        "class_name": "AromaOfChaos",
        "kind": "event",
        "loc_table": "events",
        "is_shared": False,
        "layout_type": "Default",
        "deprecated": False,
        "in_pool": True,
        "canonical_encounter": None,
        "vars": [],
        "overrides": [],
        "consts": {},
        "is_allowed": None,
        "pages": [
            {
                "id": "INITIAL",
                "description_key": "AROMA_OF_CHAOS.pages.INITIAL.description",
                "description": "x",
                "options": [
                    {
                        "id": "LET_GO",
                        "key": "AROMA_OF_CHAOS.pages.INITIAL.options.LET_GO",
                        "title": "Let go",
                        "description": None,
                        "locked": False,
                        "handler": "LetGo",
                    }
                ],
            }
        ],
        "commands": ["CardCmd.TransformToRandom"],
        "references": _refs(),
        "handlers": [
            {
                "name": "LetGo",
                "commands": ["CardCmd.TransformToRandom"],
                "references": _refs(),
            }
        ],
        "offers": [],
        "text": {"title": "Aroma", "title_key": "AROMA_OF_CHAOS.title", "epithet": None},
    }
    event.update(overrides)
    return event


def test_a_valid_event_parses():
    assert Event.model_validate(_event()).pages[0].options[0].handler == "LetGo"


@pytest.mark.parametrize(
    ("field", "value"),
    [("layout_type", "Cinematic"), ("kind", "boss")],
)
def test_schema_rejects_an_enum_value_from_a_future_patch_for_events(field, value):
    with pytest.raises(ValidationError, match=field):
        Event.model_validate(_event(**{field: value}))


def test_an_events_file_needs_its_pools():
    body = {
        "schema_version": 1,
        "game_version": "v0.111.1",
        "source": {"sts2_sha256": "x", "extractor": "y"},
        "events": [_event()],
    }
    with pytest.raises(ValidationError, match="pools"):
        EventsFile.model_validate(body)
    body["pools"] = {"acts": [], "shared_events": [], "shared_ancients": []}
    assert EventsFile.model_validate(body).events[0].id == "AROMA_OF_CHAOS"


def test_known_var_kinds_are_the_23_seen_in_both_versions():
    assert len(KNOWN_VAR_KINDS) == 23
    assert {"DamageVar", "PowerVar", "StringVar"} <= KNOWN_VAR_KINDS


def test_schema_version_is_one():
    assert SCHEMA_VERSION == 1


@pytest.mark.parametrize("name", sorted(SCHEMA_FILES))
def test_committed_schema_files_match_models(name):
    path = SCHEMA_DIR / name
    assert path.is_file(), "run: uv run python -m bot.extract schema"
    assert path.read_text() == json_schema_text(SCHEMA_FILES[name]), (
        f"{name} is stale: run uv run python -m bot.extract schema"
    )
