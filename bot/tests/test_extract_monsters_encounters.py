"""Tests for the monsters / encounters / acts transform, on a small excerpt of the real dump.

``model_dump_monsters_sample.json`` is cut from a real ``ModelDump`` run on v0.111.1: Nibbit,
LeafSlimeS, BigDummy, NibbitsWeak and Overgrowth, with 11 Ascension levels per monster and
encounter exactly as the tool emits them. The expectations below were written first, from the
decompiled source, and the dump had to meet them. The one edit to the real data: Overgrowth's
encounter lists are trimmed to NibbitsWeak, so every reference resolves inside the excerpt.
"""

import copy
import json
from pathlib import Path

import jsonschema
import pytest

from bot.extract.monsters_encounters import (
    build_acts,
    build_encounters,
    build_monsters,
    check_references,
    write_data,
)
from bot.extract.output import to_json_text
from bot.tools.record_fixture import FIXTURES_ROOT

SAMPLE = FIXTURES_ROOT / "v0.111.1" / "extract" / "model_dump_monsters_sample.json"
SCHEMA_DIR = Path(__file__).resolve().parents[2] / "data" / "schema"

MONSTER_LOC = {
    "NIBBIT.name": "Nibbit",
    "NIBBIT.moves.BUTT.title": "Butt",
    "NIBBIT.moves.HISS.title": "Hiss",
    # The game's slice move is keyed HESITANT_SLICE, so SLICE_MOVE finds no title.
    "NIBBIT.moves.HESITANT_SLICE.title": "Hesitant Slice",
    "LEAF_SLIME_S.name": "Leaf Slime (S)",
    "LEAF_SLIME_S.moves.TACKLE.title": "Tackle",
    "LEAF_SLIME_S.moves.GOOP.title": "Goop",
    "BIG_DUMMY.name": "Big Dummy",
}
ENCOUNTER_LOC = {"NIBBITS_WEAK.title": "Nibbits"}


@pytest.fixture
def raw() -> dict:
    return json.loads(SAMPLE.read_text())


def _monsters(raw, loc=None):
    return {m.id: m for m in build_monsters(raw, loc or MONSTER_LOC).monsters}


def _level(raw, monster_id: str, ascension: int) -> dict:
    monster = next(m for m in raw["monsters"] if m["id"] == monster_id)
    return monster["levels"][ascension]


def _state(level: dict, state_id: str) -> dict:
    return next(s for s in level["graph"]["states"] if s["id"] == state_id)


def test_levels_collapse_into_variants_at_the_ascensions_that_change_numbers(raw):
    nibbit = _monsters(raw)["NIBBIT"]
    assert [v.min_ascension for v in nibbit.variants] == [0, 8, 9]
    base, tough, deadly = nibbit.variants
    assert (base.hp.min, base.hp.max) == (42, 46)
    assert (tough.hp.min, tough.hp.max) == (44, 48)
    assert (base.numbers["SliceBlock"], tough.numbers["SliceBlock"]) == (5, 6)
    assert (tough.numbers["ButtDamage"], deadly.numbers["ButtDamage"]) == (12, 13)
    assert deadly.intents["BUTT_MOVE"][0].damage == 13


def test_a_monster_whose_numbers_never_change_has_one_variant(raw):
    dummy = _monsters(raw)["BIG_DUMMY"]
    assert [v.min_ascension for v in dummy.variants] == [0]
    assert dummy.variants[0].hp.max == 9999
    assert dummy.in_act_pool is False


def test_move_graph_keeps_shape_and_moves_intents_into_variants(raw):
    nibbit = _monsters(raw)["NIBBIT"]
    assert nibbit.graph.initial == "INIT_MOVE"
    assert [s.id for s in nibbit.graph.states] == [
        "BUTT_MOVE", "HISS_MOVE", "INIT_MOVE", "SLICE_MOVE",
    ]  # fmt: skip
    cycle = {s.id: s.follow_up for s in nibbit.graph.states if s.kind == "move"}
    assert cycle == {"BUTT_MOVE": "SLICE_MOVE", "SLICE_MOVE": "HISS_MOVE", "HISS_MOVE": "BUTT_MOVE"}
    init = next(s for s in nibbit.graph.states if s.id == "INIT_MOVE")
    assert init.kind == "conditional"
    assert [b.to for b in init.branches] == ["HISS_MOVE", "SLICE_MOVE"]
    assert "Nibbit.get_IsFront" in init.branches[0].condition.reads
    slice_intents = nibbit.variants[0].intents["SLICE_MOVE"]
    assert [i.type for i in slice_intents] == ["Attack", "Defend"]


def test_random_branches_are_kept_in_order_with_their_rules(raw):
    slime = _monsters(raw)["LEAF_SLIME_S"]
    assert slime.graph.initial == "RAND"
    rand = next(s for s in slime.graph.states if s.id == "RAND")
    assert rand.kind == "random"
    assert [(b.to, b.weight, b.repeat, b.max_times, b.cooldown) for b in rand.branches] == [
        ("TACKLE_MOVE", 1.0, "CannotRepeat", None, 0),
        ("GOOP_MOVE", 1.0, "CannotRepeat", None, 0),
    ]
    goop = slime.variants[0].intents["GOOP_MOVE"][0]
    assert (goop.type, goop.card_count) == ("StatusCard", 1)
    assert [v.min_ascension for v in slime.variants] == [0, 8, 9]
    assert slime.variants[1].hp.max == 16
    assert slime.variants[2].intents["TACKLE_MOVE"][0].damage == 4


def test_move_titles_are_best_effort(raw):
    states = {s.id: s for s in _monsters(raw)["NIBBIT"].graph.states}
    assert states["BUTT_MOVE"].title == "Butt"
    assert states["SLICE_MOVE"].title is None


def test_a_graph_that_changes_shape_between_ascensions_raises(raw):
    _state(_level(raw, "NIBBIT", 5), "HISS_MOVE")["follow_up"] = "SLICE_MOVE"
    with pytest.raises(ValueError, match=r"NIBBIT.*Ascension 5"):
        build_monsters(raw, MONSTER_LOC)


@pytest.mark.parametrize("damage", ["drop_last", "repeat_nine"])
def test_missing_or_repeated_levels_raise(raw, damage):
    levels = next(m for m in raw["monsters"] if m["id"] == "NIBBIT")["levels"]
    if damage == "drop_last":
        levels.pop()
    else:
        levels[10] = copy.deepcopy(levels[9])
    with pytest.raises(ValueError, match=r"NIBBIT.*levels"):
        build_monsters(raw, MONSTER_LOC)


def test_an_open_graph_raises(raw):
    for level in next(m for m in raw["monsters"] if m["id"] == "NIBBIT")["levels"]:
        _state(level, "BUTT_MOVE")["follow_up"] = "NOWHERE_MOVE"
    with pytest.raises(ValueError, match="NOWHERE_MOVE"):
        build_monsters(raw, MONSTER_LOC)


def test_a_graph_without_its_initial_state_raises(raw):
    for level in next(m for m in raw["monsters"] if m["id"] == "NIBBIT")["levels"]:
        level["graph"]["initial"] = "GONE"
    with pytest.raises(ValueError, match="GONE"):
        build_monsters(raw, MONSTER_LOC)


def test_a_null_follow_up_is_legal_and_means_back_to_the_start(raw):
    for level in next(m for m in raw["monsters"] if m["id"] == "NIBBIT")["levels"]:
        _state(level, "BUTT_MOVE")["follow_up"] = None
    butt = next(s for s in _monsters(raw)["NIBBIT"].graph.states if s.id == "BUTT_MOVE")
    assert butt.follow_up is None


@pytest.mark.parametrize(
    ("kind", "build"),
    [
        ("monsters", lambda r: build_monsters(r, MONSTER_LOC)),
        ("encounters", lambda r: build_encounters(r, ENCOUNTER_LOC)),
        ("acts", build_acts),
    ],
)
def test_duplicate_ids_raise(raw, kind, build):
    raw[kind].append(copy.deepcopy(raw[kind][0]))
    with pytest.raises(ValueError, match="duplicate"):
        build(raw)


def test_an_act_pool_monster_without_a_name_raises_but_others_may_lack_one(raw):
    loc = {k: v for k, v in MONSTER_LOC.items() if k != "NIBBIT.name"}
    with pytest.raises(KeyError, match="NIBBIT"):
        build_monsters(raw, loc)
    loc = {k: v for k, v in MONSTER_LOC.items() if k != "BIG_DUMMY.name"}
    assert _monsters(raw, loc)["BIG_DUMMY"].text.name is None


def test_a_monster_may_use_another_monsters_name_key(raw):
    """The Decimillipede segments share one base key, and four test monsters share BIG_DUMMY's."""
    next(m for m in raw["monsters"] if m["id"] == "BIG_DUMMY")["name_key"] = "NIBBIT.name"
    dummy = _monsters(raw)["BIG_DUMMY"]
    assert (dummy.text.name, dummy.text.name_key) == ("Nibbit", "NIBBIT.name")


def test_move_titles_fall_back_to_the_name_keys_prefix(raw):
    next(m for m in raw["monsters"] if m["id"] == "LEAF_SLIME_S")["name_key"] = "SHARED.name"
    loc = {
        **{k: v for k, v in MONSTER_LOC.items() if not k.startswith("LEAF_SLIME_S")},
        "SHARED.name": "Shared",
        "SHARED.moves.TACKLE.title": "Shared Tackle",
    }
    states = {s.id: s for s in _monsters(raw, loc)["LEAF_SLIME_S"].graph.states}
    assert states["TACKLE_MOVE"].title == "Shared Tackle"
    assert states["GOOP_MOVE"].title is None


def test_the_error_for_a_missing_name_names_the_key_that_was_looked_up(raw):
    next(m for m in raw["monsters"] if m["id"] == "NIBBIT")["name_key"] = "GONE.name"
    with pytest.raises(KeyError, match=r"NIBBIT.*GONE\.name"):
        build_monsters(raw, MONSTER_LOC)


def test_an_encounter_without_a_title_raises(raw):
    with pytest.raises(KeyError, match="NIBBITS_WEAK"):
        build_encounters(raw, {})


def test_encounter_fields_and_gold_collapse_like_monster_variants(raw):
    encounter = build_encounters(raw, ENCOUNTER_LOC).encounters[0]
    assert (encounter.room_type, encounter.is_weak, encounter.tags) == ("Monster", True, ["Nibbit"])
    assert encounter.possible_monsters == ["NIBBIT"]
    assert encounter.lineups is not None
    assert encounter.lineups[0].monsters == [("NIBBIT", None)]
    assert [(g.min_ascension, g.min, g.max) for g in encounter.gold] == [(0, 10, 20), (3, 7, 15)]


def test_act_deprecation_comes_from_the_class_name(raw):
    raw["acts"].append(
        {**copy.deepcopy(raw["acts"][0]), "id": "DEPRECATED_ACT", "class": "DeprecatedAct",
         "weak": []}
    )  # fmt: skip
    acts = {a.id: a for a in build_acts(raw).acts}
    assert (acts["OVERGROWTH"].deprecated, acts["DEPRECATED_ACT"].deprecated) == (False, True)


def test_references_must_resolve(raw):
    monsters = build_monsters(raw, MONSTER_LOC)
    encounters = build_encounters(raw, ENCOUNTER_LOC)
    acts = build_acts(raw)
    check_references(monsters, encounters, acts)  # the sample is self-consistent

    raw["encounters"][0]["possible_monsters"].append("GHOST")
    with pytest.raises(ValueError, match="GHOST"):
        check_references(monsters, build_encounters(raw, ENCOUNTER_LOC), acts)

    raw["acts"][0]["weak"].append("NO_ENCOUNTER")
    raw["acts"][0]["boss_discovery_order"].append("NO_BOSS")
    with pytest.raises(ValueError, match=r"NO_ENCOUNTER.*NO_BOSS|NO_BOSS.*NO_ENCOUNTER"):
        check_references(monsters, encounters, build_acts(raw))


def test_output_is_deterministic_and_matches_the_json_schema(raw):
    for name, built in {
        "monsters": build_monsters(raw, MONSTER_LOC),
        "encounters": build_encounters(raw, ENCOUNTER_LOC),
        "acts": build_acts(raw),
    }.items():
        text = to_json_text(built)
        assert text == to_json_text(built)
        schema = json.loads((SCHEMA_DIR / f"{name}.schema.json").read_text())
        jsonschema.validate(json.loads(text), schema)


def test_write_data_refuses_a_dump_from_another_game_version(raw, tmp_path):
    with pytest.raises(ValueError, match="re-dump"):
        write_data(raw, MONSTER_LOC, ENCOUNTER_LOC, tmp_path, "v0.999.0")
    assert list(tmp_path.iterdir()) == []


def test_write_data_refuses_dangling_references(raw, tmp_path):
    raw["acts"][0]["weak"].append("NO_ENCOUNTER")
    with pytest.raises(ValueError, match="NO_ENCOUNTER"):
        write_data(raw, MONSTER_LOC, ENCOUNTER_LOC, tmp_path, "v0.111.1")
    assert list(tmp_path.iterdir()) == []


def test_check_mode_reports_drift_without_writing(raw, tmp_path):
    missing = write_data(raw, MONSTER_LOC, ENCOUNTER_LOC, tmp_path, "v0.111.1", check=True)
    assert sorted(p.name for p in missing) == ["acts.json", "encounters.json", "monsters.json"]
    assert list(tmp_path.iterdir()) == []

    written = write_data(raw, MONSTER_LOC, ENCOUNTER_LOC, tmp_path, "v0.111.1")
    assert len(written) == 3
    assert write_data(raw, MONSTER_LOC, ENCOUNTER_LOC, tmp_path, "v0.111.1", check=True) == []

    (tmp_path / "v0.111.1" / "acts.json").write_text("{}")
    drift = write_data(raw, MONSTER_LOC, ENCOUNTER_LOC, tmp_path, "v0.111.1", check=True)
    assert [p.name for p in drift] == ["acts.json"]
