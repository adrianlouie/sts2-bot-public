"""Tests for the version diff tool (step 2.4): what a patch changed between two data folders.

Built up in layers: the generic comparer on hand-made views, then per-kind views, the integrity
guards, the new-mechanic vocabularies, the text and JSON report, and last the real v0.107.1 to
v0.111.1 patch against facts checked by hand.
"""

import copy
import json
from pathlib import Path

import pytest

from bot.extract.__main__ import main
from bot.extract.diff import (
    Change,
    PatchReport,
    collapse_ascensions,
    compare_views,
    diff_versions,
    load_version,
    render_text,
)
from bot.extract.output import to_json_text


def _view(**entries):
    """A view from ``key=(category, value)`` pairs, with ``__`` standing for ``.`` in keys."""
    return {key.replace("__", "."): entry for key, entry in entries.items()}


def test_a_changed_number_is_reported_under_its_category():
    old = _view(vars__Damage=("numbers", 8))
    new = _view(vars__Damage=("numbers", 9))
    assert compare_views(old, new) == {"numbers": [Change(field="vars.Damage", old=8, new=9)]}


def test_identical_views_have_no_changes():
    view = _view(vars__Damage=("numbers", 8), rarity=("properties", "Common"))
    assert compare_views(view, dict(view)) == {}


def test_a_value_present_on_one_side_only_is_a_change_from_or_to_none():
    old = _view(vars__Damage=("numbers", 8))
    new = _view(vars__Damage=("numbers", 8), vars__Block=("numbers", 5))
    assert compare_views(old, new) == {"numbers": [Change(field="vars.Block", old=None, new=5)]}
    assert compare_views(new, old) == {"numbers": [Change(field="vars.Block", old=5, new=None)]}


def test_int_and_float_that_are_equal_are_not_a_change():
    assert compare_views(_view(x=("numbers", 8)), _view(x=("numbers", 8.0))) == {}


def test_a_bool_is_not_equal_to_the_int_it_compares_equal_to():
    changes = compare_views(_view(flag=("properties", True)), _view(flag=("properties", 1)))
    assert changes == {"properties": [Change(field="flag", old=True, new=1)]}


def test_sets_compare_as_sets_whatever_the_order_and_report_sorted_lists():
    old = _view(keywords=("properties", frozenset({"Exhaust", "Retain"})))
    same = _view(keywords=("properties", frozenset({"Retain", "Exhaust"})))
    new = _view(keywords=("properties", frozenset({"Exhaust", "Innate", "Retain"})))
    assert compare_views(old, same) == {}
    assert compare_views(old, new) == {
        "properties": [
            Change(field="keywords", old=["Exhaust", "Retain"], new=["Exhaust", "Innate", "Retain"])
        ]
    }


def test_an_ordered_list_is_a_change_when_its_order_changes():
    old = _view(order=("properties", ["A", "B"]))
    new = _view(order=("properties", ["B", "A"]))
    assert compare_views(old, new) == {
        "properties": [Change(field="order", old=["A", "B"], new=["B", "A"])]
    }


def test_changes_are_grouped_by_category_and_sorted_by_field():
    old = _view(
        b=("numbers", 1), a=("numbers", 1), text__title=("text", "x"), hook=("hooks", frozenset())
    )
    new = _view(
        b=("numbers", 2),
        a=("numbers", 2),
        text__title=("text", "y"),
        hook=("hooks", frozenset({"OnPlay"})),
    )
    changes = compare_views(old, new)
    assert list(changes) == [
        "numbers",
        "hooks",
        "text",
    ]  # the fixed category order, empty ones left out
    assert [c.field for c in changes["numbers"]] == ["a", "b"]


def test_the_same_change_at_consecutive_ascensions_collapses_into_a_range():
    changes = [Change(field=f"A{a}.hp.max", old=155, new=165) for a in (0, 1, 2, 3)]
    changes += [Change(field="A5.hp.max", old=160, new=170)]
    changes += [Change(field="vars.Damage", old=8, new=9)]
    assert collapse_ascensions(changes) == [
        Change(field="hp.max@A0-A3", old=155, new=165),
        Change(field="hp.max@A5", old=160, new=170),
        Change(field="vars.Damage", old=8, new=9),
    ]


def test_a_change_that_covers_every_ascension_says_so():
    changes = [Change(field=f"A{a}.hp.min", old=40, new=44) for a in range(11)]
    assert collapse_ascensions(changes) == [Change(field="hp.min@A0-A10", old=40, new=44)]


# ---- per-kind views, loading and the new / removed lists ---------------------------

REAL = Path(__file__).resolve().parents[2] / "data" / "v0.111.1"


def _real(kind: str, item_id: str) -> dict:
    """A deep copy of one real v0.111.1 item, so hand-made mutations start from the true shape."""
    data = json.loads((REAL / f"{kind}.json").read_text())
    return copy.deepcopy(next(x for x in data[kind] if x["id"] == item_id))


NO_POOLS = {"acts": [], "shared_events": [], "shared_ancients": []}


def _write(root: Path, version: str, kinds: dict[str, list[dict]], **header) -> Path:
    """Write ``root/<version>/<kind>.json`` for each kind, with a valid header."""
    folder = root / version
    folder.mkdir(parents=True)
    for kind, items in kinds.items():
        body = {"schema_version": 1, "game_version": version, "source": {}, kind: items}
        if kind == "events":
            body["pools"] = header.get("pools", NO_POOLS)
        body |= {k: v for k, v in header.items() if k != "pools"}
        (folder / f"{kind}.json").write_text(json.dumps(body))
    return folder


def _diff(tmp_path: Path, old: dict[str, list[dict]], new: dict[str, list[dict]]):
    _write(tmp_path, "v1", old)
    _write(tmp_path, "v2", new)
    return diff_versions(load_version(tmp_path, "v1"), load_version(tmp_path, "v2"))


def _kind(report, name: str):
    return next(k for k in report.kinds if k.kind == name)


def _changed(report, kind: str, item_id: str):
    return next(c for c in _kind(report, kind).changed if c.id == item_id)


def test_new_and_removed_items_are_listed_per_kind(tmp_path):
    bash, defend, strike = (
        _real("cards", i) for i in ("BASH", "DEFEND_IRONCLAD", "STRIKE_IRONCLAD")
    )
    report = _diff(tmp_path, {"cards": [bash, defend]}, {"cards": [defend, strike]})
    cards = _kind(report, "cards")
    assert (cards.new, cards.removed, cards.changed) == (["STRIKE_IRONCLAD"], ["BASH"], [])


def test_identical_folders_have_an_empty_report(tmp_path):
    cards = [_real("cards", "BASH"), _real("cards", "DEFEND_IRONCLAD")]
    relics = [_real("relics", "BURNING_BLOOD")]
    report = _diff(tmp_path, {"cards": cards, "relics": relics}, {"cards": cards, "relics": relics})
    assert all(not (k.new or k.removed or k.changed) for k in report.kinds)
    assert report.new_mechanics == []


def test_card_vars_are_keyed_by_name_so_reordering_is_not_a_change(tmp_path):
    old = _real("cards", "BASH")
    new = copy.deepcopy(old)
    new["vars"].reverse()
    new["upgrades"][0]["vars"].reverse()
    assert _kind(_diff(tmp_path, {"cards": [old]}, {"cards": [new]}), "cards").changed == []


def test_a_changed_card_var_and_a_changed_upgraded_var_are_numbers(tmp_path):
    old = _real("cards", "BASH")
    new = copy.deepcopy(old)
    new["vars"][0]["base"] += 1
    new["upgrades"][0]["vars"][0]["base"] += 2
    changed = _changed(_diff(tmp_path, {"cards": [old]}, {"cards": [new]}), "cards", "BASH")
    names = {v["name"]: v["base"] for v in old["vars"]}
    first = old["vars"][0]["name"]
    assert {c.field: (c.old, c.new) for c in changed.numbers} == {
        f"vars.{first}": (names[first], names[first] + 1),
        f"upgrade1.vars.{first}": (
            old["upgrades"][0]["vars"][0]["base"],
            old["upgrades"][0]["vars"][0]["base"] + 2,
        ),
    }
    assert not (changed.properties or changed.hooks or changed.text or changed.code_hints)


def test_cost_rarity_keywords_and_overrides_land_in_their_own_categories(tmp_path):
    old = _real("cards", "BASH")
    new = copy.deepcopy(old)
    new["cost"]["energy"] = 3
    new["rarity"] = "Rare"
    new["keywords"] = sorted([*new["keywords"], "Retain"])
    new["overrides"] = sorted([*new["overrides"], "AfterCardDrawn"])
    changed = _changed(_diff(tmp_path, {"cards": [old]}, {"cards": [new]}), "cards", "BASH")
    assert [(c.field, c.old, c.new) for c in changed.numbers] == [("cost.energy", 2, 3)]
    props = {c.field: (c.old, c.new) for c in changed.properties}
    assert props["rarity"] == ("Basic", "Rare") and props["keywords"][1] == ["Retain"]
    assert [c.field for c in changed.hooks] == ["overrides"]
    assert changed.hooks[0].new == sorted([*old["overrides"], "AfterCardDrawn"])


def test_a_rules_text_only_change_is_text(tmp_path):
    old = _real("cards", "BASH")
    new = copy.deepcopy(old)
    new["text"]["description"] = "Different words."
    changed = _changed(_diff(tmp_path, {"cards": [old]}, {"cards": [new]}), "cards", "BASH")
    assert [c.field for c in changed.text] == ["text.description"]
    assert not (changed.numbers or changed.properties or changed.hooks)


def test_relic_numbers_properties_and_hooks_are_compared(tmp_path):
    old = _real("relics", "AKABEKO")
    new = copy.deepcopy(old)
    new["vars"][0]["base"] += 1
    new["merchant_cost"] = 200
    new["rarity"] = "Rare"
    new["overrides"] = [*new["overrides"], "AfterCardPlayed"]
    changed = _changed(_diff(tmp_path, {"relics": [old]}, {"relics": [new]}), "relics", "AKABEKO")
    assert {c.field for c in changed.numbers} == {f"vars.{old['vars'][0]['name']}", "merchant_cost"}
    assert [c.field for c in changed.properties] == ["rarity"]
    assert [c.field for c in changed.hooks] == ["overrides"]


def test_a_kind_in_only_one_folder_is_reported_not_an_error(tmp_path):
    cards = [_real("cards", "BASH")]
    report = _diff(
        tmp_path, {"cards": cards}, {"cards": cards, "relics": [_real("relics", "AKABEKO")]}
    )
    assert report.kinds_compared == ["cards"]
    assert (report.only_in_old, report.only_in_new) == ([], ["relics"])


def test_a_folder_whose_game_version_disagrees_with_its_name_raises(tmp_path):
    _write(tmp_path, "v1", {"cards": []}, game_version="v9")
    with pytest.raises(ValueError, match="v9.*v1|v1.*v9"):
        load_version(tmp_path, "v1")


def test_two_different_schema_versions_cannot_be_compared(tmp_path):
    _write(tmp_path, "v1", {"cards": []})
    _write(tmp_path, "v2", {"cards": []}, schema_version=2)
    with pytest.raises(ValueError, match="schema"):
        diff_versions(load_version(tmp_path, "v1"), load_version(tmp_path, "v2"))


def test_a_missing_version_folder_is_a_clear_error(tmp_path):
    with pytest.raises(FileNotFoundError, match="v404"):
        load_version(tmp_path, "v404")


# ---- monsters, encounters and acts ---------------------------------------------------------------


def _fields(changes) -> dict:
    return {c.field: (c.old, c.new) for c in changes}


def test_a_monster_hp_change_is_reported_as_an_ascension_range(tmp_path):
    old = _real("monsters", "NIBBIT")  # variants start at A0, A8 and A9: hp 42-46, 44-48, 44-48
    new = copy.deepcopy(old)
    new["variants"][0]["hp"]["max"] = 51
    new["variants"][1]["hp"]["min"] = 40
    changed = _changed(
        _diff(tmp_path, {"monsters": [old]}, {"monsters": [new]}), "monsters", "NIBBIT"
    )
    assert _fields(changed.numbers) == {"hp.max@A0-A7": (46, 51), "hp.min@A8": (44, 40)}
    assert not (changed.properties or changed.hooks or changed.code_hints)


def test_splitting_a_variant_without_changing_its_values_is_not_a_change(tmp_path):
    old = _real("monsters", "NIBBIT")
    new = copy.deepcopy(old)
    extra = copy.deepcopy(new["variants"][0])
    extra["min_ascension"] = 4  # the same values from A4: only the boundaries differ
    new["variants"].insert(1, extra)
    assert (
        _kind(_diff(tmp_path, {"monsters": [old]}, {"monsters": [new]}), "monsters").changed == []
    )


def test_monster_intent_damage_and_numbers_are_numbers_per_ascension(tmp_path):
    old = _real("monsters", "NIBBIT")
    new = copy.deepcopy(old)
    new["variants"][0]["intents"]["BUTT_MOVE"][0]["damage"] = 13
    new["variants"][0]["numbers"]["HissStrengthGain"] = 3
    changed = _changed(
        _diff(tmp_path, {"monsters": [old]}, {"monsters": [new]}), "monsters", "NIBBIT"
    )
    assert _fields(changed.numbers) == {
        "intent.BUTT_MOVE.0.damage@A0-A7": (12, 13),
        "numbers.HissStrengthGain@A0-A7": (2, 3),
    }


def test_a_move_whose_code_hints_change_is_code_hints_not_numbers(tmp_path):
    old = _real("monsters", "NIBBIT")
    new = copy.deepcopy(old)
    move = next(s for s in new["graph"]["states"] if s["id"] == "BUTT_MOVE")
    move["effect"]["reads"] = [*move["effect"]["reads"], "Player.get_Deck"]
    changed = _changed(
        _diff(tmp_path, {"monsters": [old]}, {"monsters": [new]}), "monsters", "NIBBIT"
    )
    assert [c.field for c in changed.code_hints] == ["effect.BUTT_MOVE.reads"]
    assert not (changed.numbers or changed.properties or changed.hooks)


def test_a_conditional_branch_condition_hint_is_code_hints(tmp_path):
    old = _real("monsters", "NIBBIT")
    new = copy.deepcopy(old)
    node = next(s for s in new["graph"]["states"] if s["id"] == "INIT_MOVE")
    node["branches"][0]["condition"]["reads"] = ["Creature.get_IsAlone"]
    changed = _changed(
        _diff(tmp_path, {"monsters": [old]}, {"monsters": [new]}), "monsters", "NIBBIT"
    )
    assert [c.field for c in changed.code_hints] == ["condition.INIT_MOVE.0.reads"]


def test_the_shape_of_a_move_graph_is_hooks_and_properties(tmp_path):
    old = _real("monsters", "NIBBIT")
    new = copy.deepcopy(old)
    new["graph"]["states"] = [s for s in new["graph"]["states"] if s["id"] != "HISS_MOVE"]
    next(s for s in new["graph"]["states"] if s["id"] == "BUTT_MOVE")["follow_up"] = "BUTT_MOVE"
    changed = _changed(
        _diff(tmp_path, {"monsters": [old]}, {"monsters": [new]}), "monsters", "NIBBIT"
    )
    states = next(c for c in changed.hooks if c.field == "graph.states")
    assert "HISS_MOVE" in states.old and "HISS_MOVE" not in states.new
    assert _fields(changed.properties)["follow_up.BUTT_MOVE"] == ("SLICE_MOVE", "BUTT_MOVE")


def test_a_random_branch_weight_is_a_number(tmp_path):
    old = _real("monsters", "DECIMILLIPEDE_SEGMENT_BACK")
    new = copy.deepcopy(old)
    node = next(s for s in new["graph"]["states"] if s["kind"] == "random")
    node["branches"][0]["weight"] = 2.0
    changed = _changed(
        _diff(tmp_path, {"monsters": [old]}, {"monsters": [new]}),
        "monsters",
        "DECIMILLIPEDE_SEGMENT_BACK",
    )
    assert [(c.old, c.new) for c in changed.numbers] == [(1.0, 2.0)]
    assert changed.numbers[0].field.endswith(".weight")


def test_encounter_gold_tags_and_lineups(tmp_path):
    old = _real("encounters", "NIBBITS_WEAK")  # gold 10-20, then 7-15 from A3
    new = copy.deepcopy(old)
    new["gold"][1]["min"] = 6
    new["tags"] = ["Nibbit", "Slimes"]
    new["lineups"] = [{"monsters": [["NIBBIT", None], ["NIBBIT", None]]}]
    changed = _changed(
        _diff(tmp_path, {"encounters": [old]}, {"encounters": [new]}), "encounters", "NIBBITS_WEAK"
    )
    assert _fields(changed.numbers) == {"gold.min@A3-A10": (7, 6)}
    assert {c.field for c in changed.properties} == {"tags", "lineups"}


def test_an_acts_encounter_lists_are_compared_as_sets_and_its_weak_count_as_a_number(tmp_path):
    old = _real("acts", "GLORY")
    new = copy.deepcopy(old)
    new["weak"] = [*old["weak"][1:], "A_NEW_ENCOUNTER"]
    new["number_of_weak_encounters"] = 3
    changed = _changed(_diff(tmp_path, {"acts": [old]}, {"acts": [new]}), "acts", "GLORY")
    assert _fields(changed.numbers) == {"number_of_weak_encounters": (2, 3)}
    props = _fields(changed.properties)
    assert props["weak"][1] == sorted([*old["weak"][1:], "A_NEW_ENCOUNTER"])


# ---- potions, powers and events ------------------------------------------------------------------


def test_potion_numbers_and_flags(tmp_path):
    old = _real("potions", "FIRE_POTION")
    new = copy.deepcopy(old)
    new["vars"][0]["base"] = 25
    new["usage"] = "AnyTime"
    changed = _changed(
        _diff(tmp_path, {"potions": [old]}, {"potions": [new]}), "potions", "FIRE_POTION"
    )
    assert _fields(changed.numbers) == {"vars.Damage": (20, 25)}
    assert _fields(changed.properties) == {"usage": ("CombatOnly", "AnyTime")}


def test_power_numbers_flags_and_hooks(tmp_path):
    old = _real("powers", "VULNERABLE_POWER")
    new = copy.deepcopy(old)
    new["vars"][0]["base"] = 1.75
    new["stack_type"] = "Single"
    new["overrides"] = [*new["overrides"], "AfterApplied"]
    changed = _changed(
        _diff(tmp_path, {"powers": [old]}, {"powers": [new]}), "powers", "VULNERABLE_POWER"
    )
    assert _fields(changed.numbers) == {"vars.DamageIncrease": (1.5, 1.75)}
    assert _fields(changed.properties) == {"stack_type": ("Counter", "Single")}
    assert [c.field for c in changed.hooks] == ["overrides"]


def test_event_options_commands_and_hints(tmp_path):
    old = _real("events", "AMALGAMATOR")
    new = copy.deepcopy(old)
    new["handlers"][0]["name"] = "Renamed"
    new["commands"] = [*new["commands"], "PlayerCmd.GainGold"]
    new["is_allowed"]["literals"] = [*new["is_allowed"]["literals"], 3]
    new["layout_type"] = "Custom"
    changed = _changed(
        _diff(tmp_path, {"events": [old]}, {"events": [new]}), "events", "AMALGAMATOR"
    )
    assert {"commands", "handlers"} <= {c.field for c in changed.hooks}
    assert [c.field for c in changed.code_hints] == ["is_allowed.literals"]
    assert _fields(changed.properties) == {"layout_type": ("Default", "Custom")}


def test_an_event_option_text_and_wiring_change(tmp_path):
    old = _real("events", "AROMA_OF_CHAOS")
    new = copy.deepcopy(old)
    option = new["pages"][0]["options"][0]
    option["title"] = "A new title"
    option["handler"] = "SomethingElse"
    changed = _changed(
        _diff(tmp_path, {"events": [old]}, {"events": [new]}), "events", "AROMA_OF_CHAOS"
    )
    assert any(c.field.endswith(".title") for c in changed.text)
    assert any(c.field.endswith(".handler") for c in changed.hooks)


def test_the_act_event_pools_are_compared_as_one_pseudo_item(tmp_path):
    event = [_real("events", "AROMA_OF_CHAOS")]
    old_pools = {
        "acts": [{"act": "OVERGROWTH", "events": ["AROMA_OF_CHAOS"], "ancients": ["NEOW"]}],
        "shared_events": ["SELF_HELP_BOOK"],
        "shared_ancients": [],
    }
    new_pools = {
        "acts": [
            {"act": "OVERGROWTH", "events": ["AROMA_OF_CHAOS", "NEW_ONE"], "ancients": ["NEOW"]}
        ],
        "shared_events": [],
        "shared_ancients": [],
    }
    _write(tmp_path, "v1", {"events": event}, pools=old_pools)
    _write(tmp_path, "v2", {"events": event}, pools=new_pools)
    report = diff_versions(load_version(tmp_path, "v1"), load_version(tmp_path, "v2"))
    changed = _changed(report, "events", "(pools)")
    assert set(_fields(changed.properties)) == {"acts.OVERGROWTH.events", "shared_events"}
    assert _fields(changed.properties)["acts.OVERGROWTH.events"][1] == ["AROMA_OF_CHAOS", "NEW_ONE"]


# ---- new mechanics -----------------------------------------------------------------------------


def _mechanics(report) -> dict:
    return {(m.vocabulary, m.value): m.introduced_by for m in report.new_mechanics}


def test_a_hook_no_item_used_before_is_a_new_mechanic(tmp_path):
    old = [_real("cards", "BASH"), _real("cards", "DEFEND_IRONCLAD")]
    new = copy.deepcopy(old)
    new[0]["overrides"] = [*new[0]["overrides"], "AfterCardDrawn"]
    assert _mechanics(_diff(tmp_path, {"cards": old}, {"cards": new})) == {
        ("cards.override", "AfterCardDrawn"): ["cards:BASH"]
    }


def test_a_hook_that_moves_to_another_item_is_not_new(tmp_path):
    old = [_real("cards", "BASH"), _real("cards", "DEFEND_IRONCLAD")]
    old[1]["overrides"] = [*old[1]["overrides"], "AfterCardDrawn"]  # already in the old data
    new = copy.deepcopy(old)
    new[0]["overrides"] = [*new[0]["overrides"], "AfterCardDrawn"]
    assert _mechanics(_diff(tmp_path, {"cards": old}, {"cards": new})) == {}


def test_a_new_keyword_tag_var_kind_power_and_enum_value_are_each_reported(tmp_path):
    old = [_real("cards", "BASH")]
    new = copy.deepcopy(old)
    card = new[0]
    card["keywords"] = [*card["keywords"], "Phasing"]
    card["tags"] = [*card["tags"], "Spell"]
    card["rarity"] = "Mythic"
    card["vars"].append(
        {"name": "FooPower", "kind": "FooVar", "base": 1, "power": "FooPower", "text": None}
    )
    mechanics = _mechanics(_diff(tmp_path, {"cards": old}, {"cards": new}))
    assert mechanics == {
        ("keyword", "Phasing"): ["cards:BASH"],
        ("tag", "Spell"): ["cards:BASH"],
        ("cards.rarity", "Mythic"): ["cards:BASH"],
        ("var_kind", "FooVar"): ["cards:BASH"],
        ("var_power", "FooPower"): ["cards:BASH"],
    }


def test_a_new_encounter_tag_intent_type_and_event_command_are_reported(tmp_path):
    enc_old, enc_new = _real("encounters", "NIBBITS_WEAK"), _real("encounters", "NIBBITS_WEAK")
    enc_new["tags"] = [*enc_new["tags"], "Jaxfruit"]
    mon_old, mon_new = _real("monsters", "NIBBIT"), _real("monsters", "NIBBIT")
    mon_new["variants"][0]["intents"]["BUTT_MOVE"][0]["type"] = "Teleport"
    ev_old, ev_new = _real("events", "AROMA_OF_CHAOS"), _real("events", "AROMA_OF_CHAOS")
    ev_new["commands"] = [*ev_new["commands"], "TimeCmd.Rewind"]
    mechanics = _mechanics(
        _diff(
            tmp_path,
            {"encounters": [enc_old], "monsters": [mon_old], "events": [ev_old]},
            {"encounters": [enc_new], "monsters": [mon_new], "events": [ev_new]},
        )
    )
    assert mechanics == {
        ("encounters.tag", "Jaxfruit"): ["encounters:NIBBITS_WEAK"],
        ("intent_type", "Teleport"): ["monsters:NIBBIT"],
        ("event.command", "TimeCmd.Rewind"): ["events:AROMA_OF_CHAOS"],
    }


def test_a_kind_that_exists_only_in_the_new_data_adds_no_new_mechanics(tmp_path):
    cards = [_real("cards", "BASH")]
    report = _diff(
        tmp_path, {"cards": cards}, {"cards": cards, "potions": [_real("potions", "FIRE_POTION")]}
    )
    assert report.new_mechanics == []  # its hooks would all look new: it is "only in new" instead


def test_a_mechanic_that_only_disappeared_is_not_reported_and_users_are_listed_in_full(tmp_path):
    old = [
        _real("cards", "BASH"),
        _real("cards", "DEFEND_IRONCLAD"),
        _real("cards", "STRIKE_IRONCLAD"),
    ]
    old[0]["overrides"] = [*old[0]["overrides"], "GoneHook"]
    new = copy.deepcopy(old)
    new[0]["overrides"] = [o for o in new[0]["overrides"] if o != "GoneHook"]
    new[1]["overrides"] = [*new[1]["overrides"], "NewHook"]
    new[2]["overrides"] = [*new[2]["overrides"], "NewHook"]
    assert _mechanics(_diff(tmp_path, {"cards": old}, {"cards": new})) == {
        ("cards.override", "NewHook"): ["cards:DEFEND_IRONCLAD", "cards:STRIKE_IRONCLAD"]
    }


# ---- the acceptance test, the report and the command line ----------------------------------------


def _hand_made_pair(tmp_path: Path) -> Path:
    """Two small data folders, built from real items with the mutations the report must find."""
    bash, defend, strike = (
        _real("cards", i) for i in ("BASH", "DEFEND_IRONCLAD", "STRIKE_IRONCLAD")
    )
    old_cards = [bash, defend]

    new_bash = copy.deepcopy(bash)
    new_bash["vars"][0]["base"] += 1  # damage 8 -> 9
    new_bash["upgrades"][0]["vars"][0]["base"] += 2  # upgraded damage 10 -> 12
    new_bash["cost"]["energy"] = 3
    new_bash["rarity"] = "Rare"
    new_bash["keywords"] = ["Retain"]
    new_bash["overrides"] = [*new_bash["overrides"], "AfterCardDrawn"]
    new_cards = [new_bash, strike]  # DEFEND_IRONCLAD removed, STRIKE_IRONCLAD new

    relic = _real("relics", "AKABEKO")
    new_relic = copy.deepcopy(relic)
    new_relic["vars"][0]["base"] += 1

    monster = _real("monsters", "NIBBIT")
    new_monster = copy.deepcopy(monster)
    new_monster["variants"][0]["hp"]["max"] = 51

    encounter = _real("encounters", "NIBBITS_WEAK")
    new_encounter = copy.deepcopy(encounter)
    new_encounter["tags"] = [*encounter["tags"], "Jaxfruit"]

    act = _real("acts", "GLORY")
    new_act = copy.deepcopy(act)
    new_act["weak"] = act["weak"][:-1]

    old = {
        "cards": old_cards,
        "relics": [relic],
        "monsters": [monster],
        "encounters": [encounter],
        "acts": [act],
    }
    new = {
        "cards": new_cards,
        "relics": [new_relic],
        "monsters": [new_monster],
        "encounters": [new_encounter],
        "acts": [new_act],
        "potions": [_real("potions", "FIRE_POTION")],  # a kind only the new folder has
    }
    _write(tmp_path, "v1", old)
    _write(tmp_path, "v2", new)
    return tmp_path


def test_a_hand_made_pair_produces_the_expected_report(tmp_path):
    root = _hand_made_pair(tmp_path)
    report = diff_versions(load_version(root, "v1"), load_version(root, "v2"))

    assert (report.old_version, report.new_version) == ("v1", "v2")
    assert report.kinds_compared == ["cards", "relics", "monsters", "encounters", "acts"]
    assert (report.only_in_old, report.only_in_new) == ([], ["potions"])

    cards = _kind(report, "cards")
    assert (cards.new, cards.removed) == (["STRIKE_IRONCLAD"], ["DEFEND_IRONCLAD"])
    (bash,) = cards.changed
    first = _real("cards", "BASH")["vars"][0]["name"]
    assert _fields(bash.numbers) == {
        "cost.energy": (2, 3),
        f"vars.{first}": (8, 9),
        f"upgrade1.vars.{first}": (10, 12),
    }
    props = _fields(bash.properties)
    assert props["rarity"] == ("Basic", "Rare") and props["keywords"] == ([], ["Retain"])
    assert [c.field for c in bash.hooks] == ["overrides"]
    assert not (bash.text or bash.code_hints)

    (akabeko,) = _kind(report, "relics").changed
    assert [c.field for c in akabeko.numbers] == [
        f"vars.{_real('relics', 'AKABEKO')['vars'][0]['name']}"
    ]

    (nibbit,) = _kind(report, "monsters").changed
    assert _fields(nibbit.numbers) == {"hp.max@A0-A7": (46, 51)}
    (nibbits,) = _kind(report, "encounters").changed
    assert _fields(nibbits.properties)["tags"][1] == ["Jaxfruit", "Nibbit"]
    (glory,) = _kind(report, "acts").changed
    assert [c.field for c in glory.properties] == ["weak"]

    assert _mechanics(report) == {
        ("cards.override", "AfterCardDrawn"): ["cards:BASH"],
        ("cards.rarity", "Rare"): ["cards:BASH"],
        ("encounters.tag", "Jaxfruit"): ["encounters:NIBBITS_WEAK"],
        ("keyword", "Retain"): ["cards:BASH"],
        # the new STRIKE_IRONCLAD carries a tag that neither old card had
        ("tag", "Strike"): ["cards:STRIKE_IRONCLAD"],
    }


def test_the_report_round_trips_through_json_and_renders_deterministically(tmp_path):
    root = _hand_made_pair(tmp_path)
    report = diff_versions(load_version(root, "v1"), load_version(root, "v2"))
    assert PatchReport.model_validate_json(to_json_text(report)) == report
    assert to_json_text(report) == to_json_text(report)
    assert render_text(report) == render_text(report)


def test_the_text_report_names_each_section(tmp_path):
    root = _hand_made_pair(tmp_path)
    text = render_text(diff_versions(load_version(root, "v1"), load_version(root, "v2")))
    for expected in (
        "Patch report: v1 -> v2",
        "Only in v2 (not compared): potions",
        "NEW MECHANICS (5)",
        "cards.override: AfterCardDrawn  (cards:BASH)",
        "CARDS: 1 new, 1 removed, 1 changed",
        "new: STRIKE_IRONCLAD",
        "removed: DEFEND_IRONCLAD",
        "numbers: cost.energy 2 -> 3",
        "hp.max@A0-A7 46 -> 51",
        "properties: keywords +[Retain]",
    ):
        assert expected in text, expected


def test_a_text_only_change_prints_the_field_name_not_the_whole_text(tmp_path):
    old = _real("cards", "BASH")
    new = copy.deepcopy(old)
    new["text"]["description"] = "A very different and long description of what the card does."
    _write(tmp_path, "v1", {"cards": [old]})
    _write(tmp_path, "v2", {"cards": [new]})
    text = render_text(diff_versions(load_version(tmp_path, "v1"), load_version(tmp_path, "v2")))
    assert "text: text.description changed" in text and "very different" not in text


def test_the_diff_command_prints_json(tmp_path, capsys):
    root = _hand_made_pair(tmp_path)
    assert main(["diff", "v1", "v2", "--data-root", str(root), "--format", "json"]) == 0
    body = json.loads(capsys.readouterr().out)
    assert (body["old_version"], body["only_in_new"]) == ("v1", ["potions"])


def test_the_diff_command_prints_text_by_default(tmp_path, capsys):
    root = _hand_made_pair(tmp_path)
    assert main(["diff", "v1", "v2", "--data-root", str(root)]) == 0
    assert capsys.readouterr().out.startswith("Patch report: v1 -> v2")


def test_the_diff_command_can_write_a_file_instead_of_printing(tmp_path, capsys):
    root = _hand_made_pair(tmp_path)
    out = tmp_path / "report.json"
    args = ["diff", "v1", "v2", "--data-root", str(root), "--format", "json", "--out", str(out)]
    assert main(args) == 0
    assert capsys.readouterr().out == ""
    assert json.loads(out.read_text())["new_version"] == "v2"


def test_the_diff_command_fails_clearly_for_an_unknown_version(tmp_path, capsys):
    root = _hand_made_pair(tmp_path)
    assert main(["diff", "v1", "v404", "--data-root", str(root)]) == 1
    assert "v404" in capsys.readouterr().err


# ---- the real patch ------------------------------------------------------------------------------

DATA = Path(__file__).resolve().parents[2] / "data"


@pytest.fixture(scope="module")
def real_report() -> PatchReport:
    """The v0.107.1 to v0.111.1 patch, from the committed data (both versions are pinned here)."""
    return diff_versions(load_version(DATA, "v0.107.1"), load_version(DATA, "v0.111.1"))


def test_the_real_patch_compares_five_kinds_and_leaves_three_that_are_new(real_report):
    assert real_report.kinds_compared == ["cards", "relics", "monsters", "encounters", "acts"]
    assert (real_report.only_in_old, real_report.only_in_new) == (
        [],
        ["potions", "powers", "events"],
    )


def test_the_real_patch_cards_match_the_notes_in_game_data(real_report):
    # Patch v0.107.1 to v0.111.1: 19 new cards and SCARE removed.
    cards = _kind(real_report, "cards")
    assert cards.new == sorted(
        "ABUNDANCE BLADE_SYMPHONY BLAZE CACOPHONY CONCOCT CONSTELLATION DOWSING FADE HIBERNATE "
        "IMITATION_LEARNING MIDNIGHT ONE_FOR_ALL OUTRAGE PLOT SIDESTEP SOULBOUND THE_BALL TUTOR "
        "UNDERWORLD".split()
    )
    assert cards.removed == ["SCARE"]
    assert len(cards.changed) == 74
    rarity = [(i.id, c) for i in cards.changed for c in i.properties if c.field == "rarity"]
    assert len(rarity) == 12  # 5 Rare to Uncommon, 5 Uncommon to Rare, one each way for Common
    # Verified in the decompiled source of both versions: Accelerant Rare to Uncommon, Beacon of
    # Hope costs 2 instead of 1, Colossus gains 4 Block instead of 5.
    assert ("ACCELERANT", ("Rare", "Uncommon")) in [(i, (c.old, c.new)) for i, c in rarity]
    assert _fields(_changed(real_report, "cards", "BEACON_OF_HOPE").numbers)["cost.energy"] == (
        1,
        2,
    )
    assert _fields(_changed(real_report, "cards", "COLOSSUS").numbers)["vars.Block"] == (5, 4)


def test_the_real_patch_relics_match_the_notes_in_game_data(real_report):
    relics = _kind(real_report, "relics")
    assert relics.new == ["DOWSING_ROD", "NEOWS_SACRIFICE"] and relics.removed == []
    assert len(relics.changed) == 27
    # BeautifulBracelet: CardsVar(3) in v0.107.1, CardsVar(4) in v0.111.1.
    assert _fields(_changed(real_report, "relics", "BEAUTIFUL_BRACELET").numbers)["vars.Cards"] == (
        3,
        4,
    )


def test_the_real_patch_changed_the_numbers_of_nine_monsters(real_report):
    # The diff found what the id-level notes had missed: no monster was added or removed, but nine
    # changed numbers.
    monsters = _kind(real_report, "monsters")
    assert monsters.new == [] and monsters.removed == []
    # TWO_TAILED_RAT is not a game change: ``_callForBackupChance = 0.75f`` is the same in both
    # sources (TwoTailedRat.cs:34), but v0.107.1 was extracted before ModelDump 5 kept float consts.
    assert {i.id for i in monsters.changed if i.numbers} - {"TWO_TAILED_RAT"} == {
        "AEONGLASS", "AXEBOT", "ENTOMANCER", "EXOSKELETON", "GLOBE_HEAD", "LOUSE_PROGENITOR",
        "MECHA_KNIGHT", "SOUL_FYSH", "TORCH_HEAD_AMALGAM",
    }  # fmt: skip
    # Verified in the source: Entomancer 155 to 165 at Tough Enemies (A8+); Aeonglass Ebb damage
    # 26 to 22, and 32 to 26 at Deadly Enemies (A9+); Soul Fysh De-Gas only at A9+ (17 to 18).
    assert _fields(_changed(real_report, "monsters", "ENTOMANCER").numbers)["hp.max@A8-A10"] == (
        155,
        165,
    )
    aeonglass = _fields(_changed(real_report, "monsters", "AEONGLASS").numbers)
    assert aeonglass["numbers.EbbDamage@A0-A8"] == (26, 22)
    assert aeonglass["numbers.EbbDamage@A9-A10"] == (32, 26)
    assert _fields(_changed(real_report, "monsters", "SOUL_FYSH").numbers)[
        "numbers.DeGasDamage@A9-A10"
    ] == (17, 18)


def test_the_real_patch_reworked_the_move_graph_of_torch_head_amalgam(real_report):
    # TorchHeadAmalgam's opening move is TACKLE_MOVE in v0.107.1 and STRONG_TACKLE_MOVE in v0.111.1.
    changed = _changed(real_report, "monsters", "TORCH_HEAD_AMALGAM")
    assert _fields(changed.properties)["graph.initial"] == ("TACKLE_MOVE", "STRONG_TACKLE_MOVE")
    assert [c.field for c in changed.hooks] == ["graph.states"]


def test_the_real_patch_encounters_and_acts_match_the_notes_in_game_data(real_report):
    encounters = _kind(real_report, "encounters")
    assert encounters.new == [f"BATTLEWORN_DUMMY_EVENT_V{n}_ENCOUNTER" for n in (1, 2, 3)]
    assert encounters.removed == ["BATTLEWORN_DUMMY_EVENT_ENCOUNTER"]
    assert [i.id for i in encounters.changed] == [
        "FAKE_MERCHANT_EVENT_ENCOUNTER",
        "MYSTERIOUS_KNIGHT_EVENT_ENCOUNTER",
        "SLITHERING_STRANGLER_NORMAL",
        "SNAPPING_JAXFRUIT_NORMAL",
    ]
    assert _kind(real_report, "acts").changed == []


def test_the_real_patch_introduced_exactly_nine_new_mechanics(real_report):
    assert set(_mechanics(real_report)) == {
        ("cards.override", "BeforeRoomEntered"),
        ("cards.override", "GetResultLocationForCardPlay"),
        ("encounters.tag", "Jaxfruit"),
        ("monsters.override", "HurtAnimationTrackOffsetForDoom"),
        ("relics.override", "AfterBlockBroken"),
        ("relics.override", "BeforeCombatRewardOffered"),
        ("var_power", "ConcoctPower"),
        ("var_power", "ImitationLearningPower"),
        ("var_power", "OneForAllPower"),
    }
    assert _mechanics(real_report)[("encounters.tag", "Jaxfruit")] == [
        "encounters:SLITHERING_STRANGLER_NORMAL",
        "encounters:SNAPPING_JAXFRUIT_NORMAL",
    ]
