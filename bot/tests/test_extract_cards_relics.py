"""Tests for the cards / relics transform, on a small excerpt of the real dump (v0.111.1)."""

import copy
import json

import pytest

from bot.extract.cards_relics import build_cards, build_relics, to_json_text, write_data
from bot.extract.schema import KNOWN_VAR_KINDS
from bot.tools.record_fixture import FIXTURES_ROOT

SAMPLE = FIXTURES_ROOT / "v0.111.1" / "extract" / "model_dump_sample.json"
UI_MEMBERS = {"Title", "ExtraHoverTips", "HoverTips", "FlashSfx", "Frame", "Portrait", "Icon"}


@pytest.fixture
def raw() -> dict:
    return json.loads(SAMPLE.read_text())


def _loc(raw: dict) -> dict[str, str]:
    """Rules text for every live sample item; deprecated ones have none, as in the game."""
    loc = {}
    for item in raw["cards"] + raw["relics"]:
        if not item["pool"].startswith("DEPRECATED"):
            loc[f"{item['id']}.title"] = item["id"].title()
            loc[f"{item['id']}.description"] = "text {Damage:diff()}"
    loc["BURNING_BLOOD.flavor"] = "flavor"
    return loc


@pytest.fixture
def cards(raw):
    return {c.id: c for c in build_cards(raw, _loc(raw)).cards}


@pytest.fixture
def relics(raw):
    return {r.id: r for r in build_relics(raw, _loc(raw)).relics}


def test_bash_has_damage_8_upgrading_to_10(cards):
    bash = cards["BASH"]
    assert bash.cost.energy == 2
    assert {v.name: v.base for v in bash.vars} == {"Damage": 8, "VulnerablePower": 2}
    assert {v.name: v.base for v in bash.upgrades[0].vars} == {"Damage": 10, "VulnerablePower": 3}


def test_whirlwind_is_x_cost(cards):
    assert cards["WHIRLWIND"].cost.x is True
    assert cards["WHIRLWIND"].cost.energy is None


def test_cascade_x_cost_has_no_energy_number(cards):
    assert cards["CASCADE"].cost.x is True
    assert cards["CASCADE"].cost.energy is None


def test_wound_is_unplayable_with_no_energy_cost(cards):
    wound = cards["WOUND"]
    assert wound.cost.energy is None and wound.cost.x is False
    assert wound.keywords == ["Unplayable"]
    assert wound.upgrades == []


def test_deprecated_card_is_flagged_and_may_lack_text(cards):
    card = cards["DEPRECATED_CARD"]
    assert card.deprecated and card.text.title is None
    assert not cards["BASH"].deprecated


def test_deprecated_relic_is_flagged(relics):
    assert relics["DEPRECATED_RELIC"].deprecated


def test_missing_loc_key_raises_for_live_card(raw):
    loc = _loc(raw)
    del loc["BASH.description"]
    with pytest.raises(KeyError, match="BASH"):
        build_cards(raw, loc)


def test_missing_loc_key_raises_for_live_relic(raw):
    loc = _loc(raw)
    del loc["AKABEKO.title"]
    with pytest.raises(KeyError, match="AKABEKO"):
        build_relics(raw, loc)


def test_starter_relic_has_no_merchant_cost(relics):
    assert relics["BURNING_BLOOD"].rarity == "Starter"
    assert relics["BURNING_BLOOD"].merchant_cost is None
    assert relics["AKABEKO"].merchant_cost == 225


def test_powervar_records_power_type(cards):
    vulnerable = next(v for v in cards["BASH"].vars if v.kind == "PowerVar")
    assert vulnerable.power == "VulnerablePower"


def test_stringvar_keeps_text_not_number(relics):
    var = next(v for v in relics["PAELS_CLAW"].vars if v.kind == "StringVar")
    assert var.text == "enchantments:GOOPY.title"


def test_cards_sorted_by_id(raw):
    shuffled = copy.deepcopy(raw)
    shuffled["cards"].reverse()
    ids = [c.id for c in build_cards(shuffled, _loc(raw)).cards]
    assert ids == sorted(ids)


def test_duplicate_ids_raise(raw):
    raw["cards"].append(copy.deepcopy(raw["cards"][0]))
    with pytest.raises(ValueError, match="duplicate card ids"):
        build_cards(raw, _loc(raw))


def test_pool_index_is_copied_from_the_dump(raw, cards):
    # The index is the card's place in GenerateAllCards, which generation draws in, so it must
    # survive the transform untouched (BASH is 5th in the Ironclad pool, not alphabetical).
    assert cards["BASH"].pool_index == 5
    assert cards["ARMAMENTS"].pool_index == 2
    assert all(cards[c["id"]].pool_index == c["pool_index"] for c in raw["cards"])


def test_pool_maps_to_character(cards, relics):
    assert cards["BASH"].character == "ironclad"
    assert cards["FALLING_STAR"].character == "regent"
    assert cards["WOUND"].character is None
    assert relics["BURNING_BLOOD"].character == "ironclad"
    assert relics["AKABEKO"].character is None


def test_star_cost_and_its_upgrade(cards):
    assert cards["FALLING_STAR"].star_cost.energy == 2
    seven = cards["SEVEN_STARS"]
    assert (seven.cost.energy, seven.star_cost.energy) == (2, 7)
    assert (seven.upgrades[0].cost.energy, seven.upgrades[0].star_cost.energy) == (1, 7)
    assert cards["BASH"].star_cost is None


def test_cost_upgrade_lowers_energy(cards):
    assert cards["BARRICADE"].cost.energy == 3
    assert cards["BARRICADE"].upgrades[0].cost.energy == 2


def test_upgrade_can_remove_a_keyword(cards):
    assert cards["ECHO_FORM"].keywords == ["Ethereal"]
    assert cards["ECHO_FORM"].upgrades[0].keywords == []


def test_upgradable_card_without_on_upgrade_is_flagged(cards):
    assert cards["ARMAMENTS"].upgrade_in_effect_code is True
    assert cards["BASH"].upgrade_in_effect_code is False
    assert cards["WOUND"].upgrade_in_effect_code is False  # cannot be upgraded at all


def test_relic_consts_are_recorded(relics):
    assert relics["PEN_NIB"].consts == {"_attacksThreshold": 10}


def test_overrides_drop_ui_members(cards, relics):
    for item in [*cards.values(), *relics.values()]:
        assert not UI_MEMBERS & set(item.overrides), item.id
    assert cards["BARRICADE"].overrides == ["OnPlay", "OnUpgrade"]


def test_every_var_kind_in_the_sample_is_known(cards, relics):
    kinds = {v.kind for item in [*cards.values(), *relics.values()] for v in item.vars}
    assert kinds <= KNOWN_VAR_KINDS


def test_output_text_is_deterministic_and_ends_with_newline(raw):
    first = to_json_text(build_cards(raw, _loc(raw)))
    second = to_json_text(build_cards(copy.deepcopy(raw), _loc(raw)))
    assert first == second and first.endswith("}\n")


def test_write_data_writes_under_the_dump_version_and_check_passes_after(raw, tmp_path):
    loc = _loc(raw)
    written = write_data(raw, loc, loc, tmp_path, "v0.111.1")
    assert [p.relative_to(tmp_path).as_posix() for p in written] == [
        "v0.111.1/cards.json",
        "v0.111.1/relics.json",
    ]
    assert write_data(raw, loc, loc, tmp_path, "v0.111.1", check=True) == []


def test_write_data_check_reports_drift_and_writes_nothing(raw, tmp_path):
    loc = _loc(raw)
    write_data(raw, loc, loc, tmp_path, "v0.111.1")
    cards_path = tmp_path / "v0.111.1" / "cards.json"
    cards_path.write_text(cards_path.read_text() + " ")
    before = cards_path.read_text()
    assert write_data(raw, loc, loc, tmp_path, "v0.111.1", check=True) == [cards_path]
    assert cards_path.read_text() == before


def test_write_data_check_reports_missing_files(raw, tmp_path):
    loc = _loc(raw)
    assert len(write_data(raw, loc, loc, tmp_path, "v0.111.1", check=True)) == 2


def test_write_data_refuses_a_dump_from_another_game_version(raw, tmp_path):
    loc = _loc(raw)
    with pytest.raises(ValueError, match="v0.111.1 .* v0.108.0"):
        write_data(raw, loc, loc, tmp_path, "v0.108.0")
    assert not list(tmp_path.rglob("*.json"))
