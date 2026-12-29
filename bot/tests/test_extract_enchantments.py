"""Tests for the enchantments transform, on a small excerpt of the real dump.

``model_dump_enchantments_sample.json`` is cut from a real ``ModelDump`` run on v0.111.1: Sharp (a
plain additive damage hook), Glam (a var and a play-count hook), Corrupted (an on-play cost),
Tezcatara's Ember (a damage var), Clone (no hooks at all) and the deprecated enchantment. The
expectations were written first, from the decompiled source (``Models/Enchantments``).
"""

import copy
import json
from pathlib import Path

import jsonschema
import pytest

from bot.extract.enchantments import build_enchantments, write_data
from bot.extract.output import to_json_text
from bot.tools.record_fixture import FIXTURES_ROOT

SAMPLE = FIXTURES_ROOT / "v0.111.1" / "extract" / "model_dump_enchantments_sample.json"
SCHEMA_DIR = Path(__file__).resolve().parents[2] / "data" / "schema"

LOC = {
    "SHARP.title": "Sharp",
    "SHARP.description": "Attacks deal {Amount} additional damage.",
    "CORRUPTED.title": "Corrupted",
    "CORRUPTED.extraCardText": "Lose 2 HP.",
    "CLONE.title": "Clone",
}


@pytest.fixture
def raw() -> dict:
    return json.loads(SAMPLE.read_text())


@pytest.fixture
def enchantments(raw):
    return {e.id: e for e in build_enchantments(raw, LOC).enchantments}


def test_sharp_adds_damage_through_the_enchant_damage_hook(enchantments):
    assert "EnchantDamageAdditive" in enchantments["SHARP"].overrides
    assert enchantments["SHARP"].vars == []


def test_glam_has_a_times_var_and_a_play_count_hook(enchantments):
    glam = enchantments["GLAM"]
    assert {v.name: v.base for v in glam.vars} == {"Times": 1}
    assert {"EnchantPlayCount", "AfterCardPlayed"} <= set(glam.overrides)


def test_tezcataras_ember_has_a_damage_var_of_3(enchantments):
    assert {v.name: v.base for v in enchantments["TEZCATARAS_EMBER"].vars} == {"Damage": 3}


def test_corrupted_has_extra_card_text_and_sharp_has_none(enchantments):
    assert enchantments["CORRUPTED"].text.extra_card_text == "Lose 2 HP."
    assert enchantments["SHARP"].text.extra_card_text is None


def test_the_presentation_overrides_are_not_recorded(enchantments):
    # HasExtraCardText and ShowAmount only say what the card shows.
    for e in enchantments.values():
        assert "HasExtraCardText" not in e.overrides and "ShowAmount" not in e.overrides


def test_clone_has_no_hooks(enchantments):
    assert enchantments["CLONE"].overrides == []


def test_the_deprecated_enchantment_is_flagged_and_keeps_empty_text(enchantments):
    deprecated = enchantments["DEPRECATED_ENCHANTMENT"]
    assert deprecated.deprecated and deprecated.text.title is None
    assert not enchantments["SHARP"].deprecated


def test_text_keys_are_recorded_with_the_text(enchantments):
    text = enchantments["SHARP"].text
    assert (text.title_key, text.description_key) == ("SHARP.title", "SHARP.description")
    assert text.title == "Sharp"


def test_a_table_with_no_title_at_all_raises(raw):
    with pytest.raises(ValueError, match="no enchantment has a title"):
        build_enchantments(raw, {})


def test_duplicate_ids_raise(raw):
    raw["enchantments"].append(copy.deepcopy(raw["enchantments"][0]))
    with pytest.raises(ValueError, match="duplicate enchantment ids"):
        build_enchantments(raw, LOC)


def test_a_dump_entry_without_vars_raises_a_key_error(raw):
    del raw["enchantments"][0]["vars"]
    with pytest.raises(KeyError):
        build_enchantments(raw, LOC)


def test_output_is_deterministic_and_matches_the_json_schema(raw):
    built = build_enchantments(raw, LOC)
    text = to_json_text(built)
    assert text == to_json_text(built)
    schema = json.loads((SCHEMA_DIR / "enchantments.schema.json").read_text())
    jsonschema.validate(json.loads(text), schema)


def test_write_data_refuses_a_dump_from_another_game_version(raw, tmp_path):
    with pytest.raises(ValueError, match="re-dump"):
        write_data(raw, LOC, tmp_path, "v0.999.0")
    assert list(tmp_path.iterdir()) == []


def test_check_mode_reports_drift_without_writing(raw, tmp_path):
    version = raw["header"]["game_version"]
    missing = write_data(raw, LOC, tmp_path, version, check=True)
    assert [p.name for p in missing] == ["enchantments.json"]
    assert list(tmp_path.iterdir()) == []

    assert len(write_data(raw, LOC, tmp_path, version)) == 1
    assert write_data(raw, LOC, tmp_path, version, check=True) == []

    (tmp_path / version / "enchantments.json").write_text("{}")
    drift = write_data(raw, LOC, tmp_path, version, check=True)
    assert [p.name for p in drift] == ["enchantments.json"]
