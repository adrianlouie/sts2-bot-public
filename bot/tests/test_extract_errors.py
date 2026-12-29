"""Audit 2.5: an extractor that meets a value it does not know names the item that carries it.

The strict schemas are the patch tripwire: a new enum value must fail
validation. Until now the failure said ``tags.0 Input should be ...`` with no hint of which of the
hundreds of items it was. Also: a new character's pool, and a rules-text table that is empty.
"""

import copy
import json

import pytest

from bot.extract.cards_relics import build_cards, build_relics, character_of_pool
from bot.extract.events import build_events
from bot.extract.localization import LocalizationError, load_loc_table
from bot.extract.monsters_encounters import build_acts, build_encounters, build_monsters
from bot.extract.potions_powers import build_potions, build_powers
from bot.tests.pck_builder import build_pck
from bot.tests.test_extract_cards_relics import SAMPLE as CARDS_SAMPLE
from bot.tests.test_extract_cards_relics import _loc as cards_loc
from bot.tests.test_extract_events import SAMPLE as EVENTS_SAMPLE
from bot.tests.test_extract_events import _tables as events_tables
from bot.tests.test_extract_monsters_encounters import ENCOUNTER_LOC, MONSTER_LOC
from bot.tests.test_extract_monsters_encounters import SAMPLE as MONSTERS_SAMPLE
from bot.tests.test_extract_potions_powers import POTION_LOC, POWER_LOC
from bot.tests.test_extract_potions_powers import SAMPLE as POTIONS_SAMPLE


def _load(path) -> dict:
    return copy.deepcopy(json.loads(path.read_text()))


def test_an_unknown_card_rarity_names_the_card():
    raw = _load(CARDS_SAMPLE)
    raw["cards"][0]["rarity"] = "Mythic"
    with pytest.raises(ValueError, match=rf"(?s)card {raw['cards'][0]['id']}\b.*Mythic"):
        build_cards(raw, cards_loc(raw))


def test_an_unknown_multiplayer_constraint_names_the_card_and_the_value():
    raw = _load(CARDS_SAMPLE)
    raw["cards"][0]["multiplayer_constraint"] = "CoopOnly"
    with pytest.raises(ValueError, match=rf"(?s)card {raw['cards'][0]['id']}\b.*CoopOnly"):
        build_cards(raw, cards_loc(raw))


def test_an_unknown_relic_rarity_names_the_relic():
    raw = _load(CARDS_SAMPLE)
    raw["relics"][0]["rarity"] = "Mythic"
    with pytest.raises(ValueError, match=rf"(?s)relic {raw['relics'][0]['id']}\b.*Mythic"):
        build_relics(raw, cards_loc(raw))


def test_an_unknown_potion_rarity_names_the_potion():
    raw = _load(POTIONS_SAMPLE)
    raw["potions"][0]["rarity"] = "Mythic"
    with pytest.raises(ValueError, match=rf"potion {raw['potions'][0]['id']}\b"):
        build_potions(raw, POTION_LOC)


def test_an_unknown_power_type_names_the_power():
    raw = _load(POTIONS_SAMPLE)
    raw["powers"][0]["type"] = "Aura"
    with pytest.raises(ValueError, match=rf"power {raw['powers'][0]['id']}\b"):
        build_powers(raw, POWER_LOC)


def test_an_unknown_encounter_tag_names_the_encounter():
    raw = _load(MONSTERS_SAMPLE)
    encounter = raw["encounters"][0]
    encounter["tags"] = [*encounter["tags"], "Newtag"]
    with pytest.raises(ValueError, match=rf"(?s)encounter {encounter['id']}\b.*Newtag"):
        build_encounters(raw, ENCOUNTER_LOC)


def test_a_bad_monster_value_names_the_monster():
    raw = _load(MONSTERS_SAMPLE)
    raw["monsters"][0]["levels"][0]["min_hp"] = "lots"
    with pytest.raises(ValueError, match=rf"monster {raw['monsters'][0]['id']}\b"):
        build_monsters(raw, MONSTER_LOC)


def test_a_bad_act_value_names_the_act():
    raw = _load(MONSTERS_SAMPLE)
    raw["acts"][0]["id"] = 7
    with pytest.raises(ValueError, match=r"act \S*7\b"):
        build_acts(raw)


def test_a_bad_event_value_names_the_event():
    raw = _load(EVENTS_SAMPLE)
    event = next(e for e in raw["events"] if not e["id"].startswith("DEPRECATED"))
    event["is_shared"] = "perhaps"
    tables = events_tables(raw)
    with pytest.raises(ValueError, match=rf"event {event['id']}\b"):
        build_events(raw, *tables)


@pytest.mark.parametrize(
    "pool",
    [
        "SHARED_CARD_POOL",
        "COLORLESS_CARD_POOL",
        "EVENT_RELIC_POOL",
        "CURSE_CARD_POOL",
        "TOKEN_POTION_POOL",
        "STATUS_CARD_POOL",
        "QUEST_CARD_POOL",
        "FALLBACK_RELIC_POOL",
        "DEPRECATED_CARD_POOL",
    ],
)
def test_the_known_shared_pools_belong_to_no_character(pool):
    assert character_of_pool(pool) is None


def test_the_five_characters_pools_map_to_their_character():
    assert character_of_pool("IRONCLAD_CARD_POOL") == "ironclad"
    assert character_of_pool("NECROBINDER_RELIC_POOL") == "necrobinder"


def test_a_pool_of_an_unknown_owner_is_an_error_not_a_silent_none():
    """A sixth character would otherwise be written with ``character: None`` and nobody would
    see it."""
    with pytest.raises(ValueError, match="WATCHER_CARD_POOL"):
        character_of_pool("WATCHER_CARD_POOL")


def test_an_empty_localization_table_is_an_error(tmp_path):
    pck = tmp_path / "game.pck"
    build_pck(pck, {"localization/eng/powers.json": b"{}"})
    with pytest.raises(LocalizationError, match="empty"):
        load_loc_table(pck, "powers")


def test_powers_with_no_title_at_all_are_an_error():
    """A renamed or emptied table would otherwise write every power with ``title: null``."""
    raw = _load(POTIONS_SAMPLE)
    with pytest.raises(ValueError, match="no power has a title"):
        build_powers(raw, {})


def test_an_option_key_from_another_event_is_an_error_not_a_garbage_page():
    """``key[len(prefix):]`` used to slice any key, so a handler for ``OTHER.pages.INITIAL...``
    on event ``AB`` made a page called ``_EVENT.pages.INITIAL``."""
    raw = _load(EVENTS_SAMPLE)
    event = next(e for e in raw["events"] if not e["id"].startswith("DEPRECATED"))
    event["option_handlers"] = {
        **event["option_handlers"],
        "OTHER_EVENT.pages.INITIAL.options.X": "H",
    }
    with pytest.raises(ValueError, match=rf"event {event['id']}.*OTHER_EVENT"):
        build_events(raw, *events_tables(raw))
