import json

import pytest
from pydantic import BaseModel

from bot.bridge.state import (
    BundleSelectState,
    CardRewardState,
    CardSelectState,
    CombatState,
    EventState,
    GameOverState,
    HandSelectState,
    MapState,
    MenuState,
    Player,
    RelicSelectState,
    RestSiteState,
    RewardsState,
    ShopState,
    TreasureState,
    UnknownState,
    parse_state,
)
from bot.tests.scripted import raw_fixture
from bot.tools.record_fixture import FIXTURES_ROOT

FIXTURE_DIR = FIXTURES_ROOT / "v0.111.1"

EXPECTED_MODEL = {
    "bundle_select": BundleSelectState,
    "card_reward": CardRewardState,
    "card_select": CardSelectState,
    "combat_boss": CombatState,
    "combat_elite": CombatState,
    "combat_monster": CombatState,
    "event": EventState,
    "game_over": GameOverState,
    "hand_select": HandSelectState,
    "map": MapState,
    "rest_site": RestSiteState,
    "rewards": RewardsState,
    "shop": ShopState,
    "treasure": TreasureState,
}


def _raw(screen: str) -> dict:
    return json.loads((FIXTURE_DIR / f"{screen}.json").read_text())


def _unmodelled(value, path: str = "") -> list[str]:
    """Return the paths of fields the models did not declare (they landed in ``model_extra``)."""
    found: list[str] = []
    if isinstance(value, BaseModel):
        for key in value.model_extra or {}:
            found.append(f"{path}.{key}")
        for name in type(value).model_fields:
            found += _unmodelled(getattr(value, name), f"{path}.{name}")
    elif isinstance(value, list):
        for i, item in enumerate(value):
            found += _unmodelled(item, f"{path}[{i}]")
    return found


def test_every_recorded_fixture_has_an_expected_model():
    on_disk = {p.stem for p in FIXTURE_DIR.glob("*.json")}
    assert on_disk == set(EXPECTED_MODEL), "new fixture: add it to EXPECTED_MODEL"


@pytest.mark.parametrize("screen", sorted(EXPECTED_MODEL))
def test_fixture_parses_into_its_screen_model(screen):
    assert type(parse_state(_raw(screen))) is EXPECTED_MODEL[screen]


@pytest.mark.parametrize("screen", sorted(EXPECTED_MODEL))
def test_fixture_has_no_unmodelled_fields(screen):
    assert _unmodelled(parse_state(_raw(screen))) == []


def test_combat_state_exposes_hand_enemies_and_intents():
    state = parse_state(_raw("combat_monster"))
    assert state.state_type == "monster"
    assert state.player.energy == 3
    assert [c.id for c in state.player.hand][:2] == ["STRIKE_IRONCLAD", "DEFEND_IRONCLAD"]
    assert state.battle.enemies[0].entity_id == "SHRINKER_BEETLE_0"
    assert state.battle.enemies[0].intents[0].type == "DebuffStrong"


def test_card_cost_parses_numbers_and_x_cost():
    state = parse_state(_raw("combat_monster"))
    assert state.player.hand[0].energy_cost == 1
    x_cost = state.player.hand[0].model_copy(update={"cost": "X"})
    assert x_cost.energy_cost is None
    assert x_cost.is_x_cost


def test_shop_items_keep_category_specific_fields():
    state = parse_state(_raw("shop"))
    by_category = {item.category: item for item in state.shop.items}
    assert by_category["card"].card_id
    assert by_category["relic"].relic_id
    assert by_category["potion"].potion_id
    assert by_category["card_removal"].price > 0


def test_map_state_lists_next_options():
    state = parse_state(_raw("map"))
    assert state.map.next_options
    assert state.map.boss.name


def test_ironclad_player_has_no_character_resources():
    player = parse_state(_raw("combat_monster")).player
    assert player.stars is None and player.orbs is None and player.pets is None


def test_regent_defect_and_necrobinder_fields_parse_when_present():
    # Shapes copied from STS2MCP docs/raw-full.md, "Player Object" and "Orb Object".
    base = _raw("combat_monster")["player"]
    player = Player.model_validate(
        base
        | {
            "stars": 2,
            "orbs": [
                {
                    "id": "LIGHTNING",
                    "name": "Lightning",
                    "description": "Passive: placeholder text.",
                    "passive_val": 3,
                    "evoke_val": 8,
                    "keywords": [],
                }
            ],
            "orb_slots": 3,
            "orb_empty_slots": 2,
            "pets": [
                {
                    "id": "OSTY",
                    "name": "Osty",
                    "alive": True,
                    "hp": 12,
                    "max_hp": 12,
                    "block": 0,
                    "status": [],
                }
            ],
        }
    )
    assert player.stars == 2
    assert player.orbs[0].evoke_val == 8 and player.orb_slots == 3
    assert player.pets[0].alive and player.pets[0].id == "OSTY"
    assert _unmodelled(player) == []


def test_relic_select_parses_from_documented_shape():
    raw = {
        "state_type": "relic_select",
        "relic_select": {
            "prompt": "Choose a relic.",
            "relics": [
                {
                    "index": 0,
                    "id": "BLACK_STAR",
                    "name": "Black Star",
                    "description": "Elites drop an additional relic.",
                    "rarity": "Rare",
                    "keywords": [],
                }
            ],
            "can_skip": True,
        },
        "run": {"act": 1, "floor": 16, "ascension": 0},
        "player": _raw("rewards")["player"],
    }
    state = parse_state(raw)
    assert type(state) is RelicSelectState
    assert state.relic_select.can_skip
    assert _unmodelled(state) == []


def test_menu_state_parses_without_player_or_run():
    raw = {
        "state_type": "menu",
        "message": "No run in progress. Player is in the main menu.",
        "menu_screen": "main",
        "options": ["continue", "singleplayer", "quit"],
    }
    state = parse_state(raw)
    assert type(state) is MenuState
    assert state.menu_screen == "main" and "continue" in state.options
    assert state.player is None


def test_menu_options_given_as_name_and_enabled_objects_are_flattened():
    # Shape recorded live on the character-select screen (step 1.3).
    raw = {
        "state_type": "menu",
        "menu_screen": "character_select",
        "message": "Select a character.",
        "options": [
            {"name": "IRONCLAD", "enabled": True},
            {"name": "SILENT", "enabled": False},
            {"name": "embark", "enabled": True},
        ],
    }
    state = parse_state(raw)
    assert type(state) is MenuState
    assert state.options == ["IRONCLAD", "embark"]
    assert state.disabled_options == ["SILENT"]


@pytest.mark.parametrize("state_type", ["unknown", "overlay", "some_future_screen"])
def test_unlisted_state_types_fall_back_to_unknown_state(state_type):
    state = parse_state({"state_type": state_type, "anything": 1})
    assert type(state) is UnknownState
    assert state.state_type == state_type


def test_transitional_combat_without_battle_still_parses():
    state = parse_state({"state_type": "monster", "message": "loading"})
    assert type(state) is CombatState and state.battle is None


def test_new_fields_from_a_patch_do_not_break_parsing():
    raw = _raw("combat_monster")
    raw["battle"]["enemies"][0]["brand_new_field"] = 7
    state = parse_state(raw)
    assert state.battle.enemies[0].model_extra == {"brand_new_field": 7}


def test_shop_parses_inventory_open_and_busy():
    """``inventory_open`` and ``busy`` are optional: older recordings lack them."""
    raw = raw_fixture("shop")
    assert parse_state(raw).shop.busy is None
    raw["shop"].update(inventory_open=True, busy=True)
    shop = parse_state(raw).shop
    assert shop.inventory_open is True and shop.busy is True
