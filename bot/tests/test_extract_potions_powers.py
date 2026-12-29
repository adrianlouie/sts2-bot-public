"""Tests for the potions / powers transform, on a small excerpt of the real dump.

``model_dump_potions_powers_sample.json`` is cut from a real ``ModelDump`` run on v0.111.1: six
potions (a plain attack potion, Fire Potion with a damage var, Fairy in a Bottle which cannot be
generated in combat, the deprecated potion, and two event potions) and six powers (Strength,
Vulnerable, and the state-dependent Monologue and Shrink, Galvanic whose vars need the loc stub, and
a power with a single stack). The expectations were written first, from the decompiled source.
"""

import copy
import json
from pathlib import Path

import jsonschema
import pytest

from bot.extract.output import to_json_text
from bot.extract.potions_powers import build_potions, build_powers, write_data
from bot.tools.record_fixture import FIXTURES_ROOT

SAMPLE = FIXTURES_ROOT / "v0.111.1" / "extract" / "model_dump_potions_powers_sample.json"
SCHEMA_DIR = Path(__file__).resolve().parents[2] / "data" / "schema"

POTION_LOC = {
    f"{i}.{field}": f"{field} of {i}"
    for i in (
        "ATTACK_POTION",
        "FIRE_POTION",
        "FAIRY_IN_A_BOTTLE",
        "DEPRECATED_POTION",
        "AMBERGRIS",
        "FOUL_POTION",
    )
    for field in ("title", "description")
}
POWER_LOC = {
    "STRENGTH_POWER.title": "Strength",
    "STRENGTH_POWER.description": "Increases attack damage by {Amount}.",
    "STRENGTH_POWER.smartDescription": "Smart {Amount}",
    "STRENGTH_POWER.remoteDescription": "Remote {Amount}",
    "VULNERABLE_POWER.title": "Vulnerable",
}


@pytest.fixture
def raw() -> dict:
    return json.loads(SAMPLE.read_text())


@pytest.fixture
def potions(raw):
    return {p.id: p for p in build_potions(raw, POTION_LOC).potions}


@pytest.fixture
def powers(raw):
    return {p.id: p for p in build_powers(raw, POWER_LOC).powers}


def test_fire_potion_has_a_damage_var_of_20(potions):
    fire = potions["FIRE_POTION"]
    assert (fire.rarity, fire.usage, fire.target) == ("Common", "CombatOnly", "AnyEnemy")
    assert {v.name: v.base for v in fire.vars} == {"Damage": 20}
    assert fire.overrides == ["OnUse"]
    assert fire.character is None


def test_a_potion_that_cannot_be_generated_in_combat_says_so(potions):
    assert potions["FAIRY_IN_A_BOTTLE"].can_be_generated_in_combat is False
    assert potions["FAIRY_IN_A_BOTTLE"].usage == "Automatic"
    assert potions["FIRE_POTION"].can_be_generated_in_combat is True


def test_the_deprecated_potion_is_flagged_and_keeps_its_text(potions):
    deprecated = potions["DEPRECATED_POTION"]
    assert deprecated.deprecated and deprecated.rarity == "None"
    assert deprecated.text.title == "title of DEPRECATED_POTION"
    assert not potions["FIRE_POTION"].deprecated


def test_a_character_pool_gives_the_potion_a_character(raw):
    raw["potions"][1]["pool"] = "IRONCLAD_POTION_POOL"
    fire = {p.id: p for p in build_potions(raw, POTION_LOC).potions}["FIRE_POTION"]
    assert fire.character == "ironclad"


def test_potion_text_keys_are_recorded_with_the_text(potions):
    text = potions["FIRE_POTION"].text
    assert (text.title_key, text.description_key) == (
        "FIRE_POTION.title",
        "FIRE_POTION.description",
    )
    assert text.description == "description of FIRE_POTION"


def test_a_potion_without_rules_text_raises_and_names_the_key(raw):
    loc = {k: v for k, v in POTION_LOC.items() if k != "FIRE_POTION.description"}
    with pytest.raises(KeyError, match="FIRE_POTION"):
        build_potions(raw, loc)


def test_strength_is_a_negatable_counting_buff(powers):
    strength = powers["STRENGTH_POWER"]
    assert (strength.type, strength.stack_type, strength.instance_type) == (
        "Buff",
        "Counter",
        "None",
    )
    assert strength.allow_negative is True


def test_vulnerable_has_the_damage_increase_var(powers):
    vulnerable = powers["VULNERABLE_POWER"]
    assert vulnerable.type == "Debuff"
    assert {v.name: v.base for v in vulnerable.vars} == {"DamageIncrease": 1.5}


def test_power_text_includes_the_smart_and_remote_descriptions(powers):
    text = powers["STRENGTH_POWER"].text
    assert (text.title, text.smart_description, text.remote_description) == (
        "Strength",
        "Smart {Amount}",
        "Remote {Amount}",
    )
    assert text.title_key == "STRENGTH_POWER.title"


def test_a_power_with_no_rules_text_is_kept_with_empty_text(powers):
    assert powers["SHRINK_POWER"].text.title is None
    assert powers["SHRINK_POWER"].text.description is None


def test_exactly_the_state_dependent_stack_types_are_named_in_overrides(powers):
    assert {i for i, p in powers.items() if "StackType" in p.overrides} == {
        "MONOLOGUE_POWER",
        "SHRINK_POWER",
    }


def test_a_string_var_carries_its_loc_stub_not_a_number(powers):
    (var,) = powers["GALVANIC_POWER"].vars
    assert var.kind == "StringVar" and var.text == "afflictions:GALVANIZED.title"


def test_duplicate_ids_raise(raw):
    raw["potions"].append(copy.deepcopy(raw["potions"][0]))
    with pytest.raises(ValueError, match="duplicate potion ids"):
        build_potions(raw, POTION_LOC)
    raw["powers"].append(copy.deepcopy(raw["powers"][0]))
    with pytest.raises(ValueError, match="duplicate power ids"):
        build_powers(raw, POWER_LOC)


def test_an_enum_value_from_a_future_patch_fails_validation(raw):
    raw["potions"][0]["usage"] = "Passive"
    with pytest.raises(ValueError, match="usage"):
        build_potions(raw, POTION_LOC)


def test_output_is_deterministic_and_matches_the_json_schema(raw):
    for name, built in {
        "potions": build_potions(raw, POTION_LOC),
        "powers": build_powers(raw, POWER_LOC),
    }.items():
        text = to_json_text(built)
        assert text == to_json_text(built)
        schema = json.loads((SCHEMA_DIR / f"{name}.schema.json").read_text())
        jsonschema.validate(json.loads(text), schema)


def test_write_data_refuses_a_dump_from_another_game_version(raw, tmp_path):
    with pytest.raises(ValueError, match="re-dump"):
        write_data(raw, POTION_LOC, POWER_LOC, tmp_path, "v0.999.0")
    assert list(tmp_path.iterdir()) == []


def test_check_mode_reports_drift_without_writing(raw, tmp_path):
    version = raw["header"]["game_version"]
    missing = write_data(raw, POTION_LOC, POWER_LOC, tmp_path, version, check=True)
    assert sorted(p.name for p in missing) == ["potions.json", "powers.json"]
    assert list(tmp_path.iterdir()) == []

    assert len(write_data(raw, POTION_LOC, POWER_LOC, tmp_path, version)) == 2
    assert write_data(raw, POTION_LOC, POWER_LOC, tmp_path, version, check=True) == []

    (tmp_path / version / "powers.json").write_text("{}")
    drift = write_data(raw, POTION_LOC, POWER_LOC, tmp_path, version, check=True)
    assert [p.name for p in drift] == ["powers.json"]
