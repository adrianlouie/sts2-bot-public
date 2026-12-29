import json

import pytest

from bot.bridge.actions import (
    ChooseEventOption,
    ChooseMapNode,
    ChooseRestOption,
    ClaimReward,
    ClaimTreasureRelic,
    CombatConfirmSelection,
    CombatSelectCard,
    ConfirmSelection,
    EndTurn,
    MenuSelect,
    PlayCard,
    Proceed,
    SelectBundle,
    SelectCard,
    SelectCardReward,
    ShopPurchase,
    SkipCardReward,
)
from bot.bridge.legal import legal_actions
from bot.bridge.state import parse_state
from bot.tools.record_fixture import FIXTURES_ROOT

FIXTURE_DIR = FIXTURES_ROOT / "v0.111.1"
ALL_FIXTURES = sorted(p.stem for p in FIXTURE_DIR.glob("*.json"))


def _raw(name: str) -> dict:
    return json.loads((FIXTURE_DIR / f"{name}.json").read_text())


def _legal(name: str):
    return legal_actions(parse_state(_raw(name)))


@pytest.mark.parametrize("name", ALL_FIXTURES)
def test_every_settled_fixture_has_at_least_one_legal_action(name):
    assert _legal(name)


@pytest.mark.parametrize("name", ["combat_monster", "combat_elite", "combat_boss"])
def test_a_combat_that_is_not_in_its_play_phase_has_no_legal_action(name):
    raw = _raw(name)
    raw["battle"]["is_play_phase"] = False
    assert legal_actions(parse_state(raw)) == []


@pytest.mark.parametrize("name", ALL_FIXTURES)
def test_legal_actions_are_distinct(name):
    actions = _legal(name)
    assert len(actions) == len(set(actions))


def test_combat_offers_end_turn_and_only_playable_cards():
    raw = _raw("combat_monster")
    actions = legal_actions(parse_state(raw))
    assert EndTurn() in actions
    played = {a.card_index for a in actions if isinstance(a, PlayCard)}
    playable = {c["index"] for c in raw["player"]["hand"] if c["can_play"]}
    assert played == playable


def test_a_single_target_card_is_offered_once_per_living_enemy():
    raw = _raw("combat_monster")
    attack = next(c for c in raw["player"]["hand"] if c["target_type"] == "AnyEnemy")
    enemies = raw["battle"]["enemies"]
    targets = {
        a.target
        for a in legal_actions(parse_state(raw))
        if isinstance(a, PlayCard) and a.card_index == attack["index"]
    }
    assert targets == {e["entity_id"] for e in enemies if e["hp"] > 0}


def test_a_dead_enemy_is_never_targeted():
    raw = _raw("combat_monster")
    raw["battle"]["enemies"][0]["hp"] = 0
    dead = raw["battle"]["enemies"][0]["entity_id"]
    targets = {a.target for a in legal_actions(parse_state(raw)) if isinstance(a, PlayCard)}
    assert dead not in targets


def test_with_every_enemy_dead_no_targeted_card_or_potion_is_offered():
    raw = _raw("combat_monster")
    for enemy in raw["battle"]["enemies"]:
        enemy["hp"] = 0
    raw["player"]["potions"] = [
        {
            "id": "FIRE_POTION",
            "name": "Fire Potion",
            "description": "",
            "slot": 0,
            "can_use_in_combat": True,
            "target_type": "AnyEnemy",
            "keywords": [],
        }
    ]
    payloads = [a.to_payload() for a in legal_actions(parse_state(raw))]
    assert not any(p["action"] == "use_potion" for p in payloads)
    assert not any(p["action"] == "play_card" and "target" in p for p in payloads)
    assert {"action": "end_turn"} in payloads


def test_an_unplayable_card_is_not_offered():
    raw = _raw("combat_monster")
    raw["player"]["hand"][0]["can_play"] = False
    actions = legal_actions(parse_state(raw))
    assert all(not (isinstance(a, PlayCard) and a.card_index == 0) for a in actions)


def test_an_empty_hand_still_allows_ending_the_turn():
    raw = _raw("combat_monster")
    raw["player"]["hand"] = []
    assert legal_actions(parse_state(raw)) == [EndTurn()]


def test_zero_energy_leaves_only_cards_the_game_marks_playable():
    raw = _raw("combat_monster")
    raw["player"]["energy"] = 0
    for card in raw["player"]["hand"]:
        card["can_play"] = False
    assert legal_actions(parse_state(raw)) == [EndTurn()]


def test_potions_offer_use_and_discard_per_slot():
    raw = _raw("combat_monster")
    raw["player"]["potions"] = [
        {
            "id": "FIRE_POTION",
            "name": "Fire Potion",
            "description": "Deal 20 damage.",
            "slot": 0,
            "can_use_in_combat": True,
            "target_type": "AnyEnemy",
            "keywords": [],
        },
        {
            "id": "BLOCK_POTION",
            "name": "Block Potion",
            "description": "Gain 12 Block.",
            "slot": 1,
            "can_use_in_combat": True,
            "target_type": "Self",
            "keywords": [],
        },
    ]
    payloads = [a.to_payload() for a in legal_actions(parse_state(raw))]
    enemies = [e["entity_id"] for e in raw["battle"]["enemies"]]
    for enemy in enemies:
        assert {"action": "use_potion", "slot": 0, "target": enemy} in payloads
    assert {"action": "use_potion", "slot": 1} in payloads
    assert {"action": "discard_potion", "slot": 0} in payloads
    assert {"action": "discard_potion", "slot": 1} in payloads


def test_a_potion_the_game_says_is_not_usable_can_only_be_discarded():
    raw = _raw("combat_monster")
    raw["player"]["potions"] = [
        {
            "id": "FIRE_POTION",
            "name": "Fire Potion",
            "description": "",
            "slot": 0,
            "can_use_in_combat": False,
            "target_type": "AnyEnemy",
            "keywords": [],
        }
    ]
    payloads = [a.to_payload() for a in legal_actions(parse_state(raw))]
    assert not any(p["action"] == "use_potion" for p in payloads)
    assert {"action": "discard_potion", "slot": 0} in payloads


def test_hand_select_offers_each_card_and_confirm_only_when_allowed():
    raw = _raw("hand_select")
    actions = legal_actions(parse_state(raw))
    offered = {c["index"] for c in raw["hand_select"]["cards"]}
    assert {a.card_index for a in actions if isinstance(a, CombatSelectCard)} == offered
    assert CombatConfirmSelection() not in actions
    raw["hand_select"]["can_confirm"] = True
    assert CombatConfirmSelection() in legal_actions(parse_state(raw))


def test_rewards_offer_each_item_and_proceed():
    actions = _legal("rewards")
    assert {a.index for a in actions if isinstance(a, ClaimReward)} == {0, 1}
    assert Proceed() in actions


def _rewards_with_potion(held: int, slots: int) -> list:
    """Legal actions on a reward screen that offers a potion at index 2, with ``held`` potions."""
    raw = _raw("rewards")
    raw["rewards"]["items"].append({"index": 2, "type": "potion", "description": "Fire Potion"})
    potion = {
        "id": "FIRE_POTION",
        "name": "Fire Potion",
        "description": "",
        "slot": 0,
        "can_use_in_combat": True,
        "target_type": "AnyEnemy",
    }
    raw["player"]["potions"] = [{**potion, "slot": i} for i in range(held)]
    raw["player"]["max_potion_slots"] = slots
    return legal_actions(parse_state(raw))


def test_a_potion_reward_is_not_offered_when_every_potion_slot_is_full():
    # The bridge answers ok and changes nothing (docs/BRIDGE.md), which only burns the stuck budget.
    actions = _rewards_with_potion(held=3, slots=3)
    assert 2 not in {a.index for a in actions if isinstance(a, ClaimReward)}
    assert Proceed() in actions


def test_a_potion_reward_is_offered_while_a_potion_slot_is_free():
    actions = _rewards_with_potion(held=2, slots=3)
    assert 2 in {a.index for a in actions if isinstance(a, ClaimReward)}


def test_card_reward_offers_each_card_and_skip():
    raw = _raw("card_reward")
    actions = legal_actions(parse_state(raw))
    assert {a.card_index for a in actions if isinstance(a, SelectCardReward)} == set(
        range(len(raw["card_reward"]["cards"]))
    )
    assert (SkipCardReward() in actions) == raw["card_reward"]["can_skip"]


def test_map_offers_every_next_node():
    raw = _raw("map")
    actions = legal_actions(parse_state(raw))
    assert {a.index for a in actions if isinstance(a, ChooseMapNode)} == {
        o["index"] for o in raw["map"]["next_options"]
    }


def test_event_offers_unlocked_options():
    raw = _raw("event")
    raw["event"]["options"][1]["is_locked"] = True
    unlocked = [o["index"] for o in raw["event"]["options"] if not o["is_locked"]]
    assert len(unlocked) < len(raw["event"]["options"])
    actions = legal_actions(parse_state(raw))
    assert [a.index for a in actions if isinstance(a, ChooseEventOption)] == unlocked


def test_event_in_dialogue_offers_advance_dialogue():
    raw = _raw("event")
    raw["event"]["in_dialogue"] = True
    raw["event"]["options"] = []
    payloads = [a.to_payload() for a in legal_actions(parse_state(raw))]
    assert payloads == [{"action": "advance_dialogue"}]


def test_rest_site_offers_enabled_options_only():
    raw = _raw("rest_site")
    raw["rest_site"]["options"][1]["is_enabled"] = False
    actions = legal_actions(parse_state(raw))
    assert [a.index for a in actions if isinstance(a, ChooseRestOption)] == [0]


def test_rest_site_offers_proceed_once_a_choice_was_made():
    raw = _raw("rest_site")
    raw["rest_site"]["can_proceed"] = True
    assert Proceed() in legal_actions(parse_state(raw))


def test_shop_offers_only_stocked_affordable_items_and_leaving():
    raw = _raw("shop")
    actions = legal_actions(parse_state(raw))
    bought = {a.index for a in actions if isinstance(a, ShopPurchase)}
    expected = {i["index"] for i in raw["shop"]["items"] if i["is_stocked"] and i["can_afford"]}
    assert bought == expected
    assert Proceed() in actions


def test_a_broke_player_can_still_leave_the_shop():
    raw = _raw("shop")
    for item in raw["shop"]["items"]:
        item["can_afford"] = False
    assert legal_actions(parse_state(raw)) == [Proceed()]


def test_treasure_offers_each_relic_and_proceed_when_allowed():
    raw = _raw("treasure")
    actions = legal_actions(parse_state(raw))
    assert [a.index for a in actions if isinstance(a, ClaimTreasureRelic)] == [0]
    raw["treasure"]["can_proceed"] = True
    assert Proceed() in legal_actions(parse_state(raw))


def test_card_select_offers_each_card_and_confirm_when_allowed():
    raw = _raw("card_select")
    actions = legal_actions(parse_state(raw))
    assert {a.index for a in actions if isinstance(a, SelectCard)} == set(
        range(len(raw["card_select"]["cards"]))
    )
    assert ConfirmSelection() not in actions
    raw["card_select"]["can_confirm"] = True
    assert ConfirmSelection() in legal_actions(parse_state(raw))


def test_bundle_select_offers_each_bundle():
    raw = _raw("bundle_select")
    actions = legal_actions(parse_state(raw))
    assert {a.index for a in actions if isinstance(a, SelectBundle)} == {
        b["index"] for b in raw["bundle_select"]["bundles"]
    }


def test_relic_select_offers_each_relic_and_skip_when_allowed():
    raw = {
        "state_type": "relic_select",
        "relic_select": {
            "prompt": "Choose a relic.",
            "relics": [
                {"index": 0, "id": "A", "name": "A", "description": "", "rarity": "Boss"},
                {"index": 1, "id": "B", "name": "B", "description": "", "rarity": "Boss"},
            ],
            "can_skip": True,
        },
    }
    payloads = [a.to_payload() for a in legal_actions(parse_state(raw))]
    assert payloads == [
        {"action": "select_relic", "index": 0},
        {"action": "select_relic", "index": 1},
        {"action": "skip_relic_selection"},
    ]


def test_game_over_offers_return_to_main_menu():
    assert _legal("game_over") == [MenuSelect(option="main_menu")]


def test_menu_and_unknown_states_have_no_in_run_actions():
    assert legal_actions(parse_state({"state_type": "menu", "menu_screen": "main"})) == []
    assert legal_actions(parse_state({"state_type": "unknown"})) == []
