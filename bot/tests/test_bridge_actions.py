import pytest
from pydantic import ValidationError

from bot.bridge.actions import (
    EndTurn,
    PlayCard,
    parse_action,
)

# One payload per action, copied from STS2MCP docs/raw-full.md ("POST - Perform Actions").
DOCUMENTED_PAYLOADS = [
    {"action": "menu_select", "option": "singleplayer"},
    {"action": "play_card", "card_index": 0, "target": "JAW_WORM_0"},
    {"action": "play_card", "card_index": 2},
    {"action": "use_potion", "slot": 0, "target": "JAW_WORM_0"},
    {"action": "use_potion", "slot": 1},
    {"action": "discard_potion", "slot": 0},
    {"action": "end_turn"},
    {"action": "undo_end_turn"},
    {"action": "combat_select_card", "card_index": 0},
    {"action": "combat_confirm_selection"},
    {"action": "claim_reward", "index": 0},
    {"action": "select_card_reward", "card_index": 1},
    {"action": "skip_card_reward"},
    {"action": "proceed"},
    {"action": "choose_event_option", "index": 0},
    {"action": "advance_dialogue"},
    {"action": "choose_rest_option", "index": 0},
    {"action": "shop_purchase", "index": 0},
    {"action": "choose_map_node", "index": 0},
    {"action": "select_card", "index": 0},
    {"action": "confirm_selection"},
    {"action": "cancel_selection"},
    {"action": "select_bundle", "index": 0},
    {"action": "confirm_bundle_selection"},
    {"action": "cancel_bundle_selection"},
    {"action": "select_relic", "index": 0},
    {"action": "skip_relic_selection"},
    {"action": "claim_treasure_relic", "index": 0},
    {"action": "crystal_sphere_set_tool", "tool": "big"},
    {"action": "crystal_sphere_click_cell", "x": 4, "y": 7},
    {"action": "crystal_sphere_proceed"},
]


@pytest.mark.parametrize("payload", DOCUMENTED_PAYLOADS, ids=lambda p: str(p))
def test_documented_payload_round_trips_unchanged(payload):
    action = parse_action(payload)
    assert action.to_payload() == payload
    assert parse_action(action.to_payload()) == action


def test_play_card_without_target_omits_the_target_key():
    assert PlayCard(card_index=3).to_payload() == {"action": "play_card", "card_index": 3}


def test_actions_are_hashable_and_immutable():
    assert EndTurn() == EndTurn()
    assert len({EndTurn(), EndTurn()}) == 1
    with pytest.raises(ValidationError):
        EndTurn().action = "proceed"


@pytest.mark.parametrize(
    "bad",
    [
        {"action": "play_card", "card_index": -1},
        {"action": "play_card"},
        {"action": "menu_select"},
        {"action": "choose_map_node", "index": -2},
        {"action": "crystal_sphere_click_cell", "x": 1},
        {"action": "not_a_real_action"},
        {},
    ],
)
def test_invalid_payload_is_rejected(bad):
    with pytest.raises(ValidationError):
        parse_action(bad)
