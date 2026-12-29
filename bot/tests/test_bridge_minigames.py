"""Crystal sphere and fake merchant screens.

Neither was reached live in step 1.5, so the raw states below are built from STS2MCP's
``docs/raw-full.md`` and its ``McpMod.StateBuilder.cs`` (commit 55e0648), not recorded fixtures.
They stay unverified until a live run hits the screen (docs/BRIDGE.md).
"""

from bot.bridge.actions import (
    CrystalSphereClickCell,
    CrystalSphereProceed,
    CrystalSphereSetTool,
    Proceed,
    ShopPurchase,
)
from bot.bridge.client import is_stable
from bot.bridge.legal import legal_actions
from bot.bridge.state import CrystalSphereState, FakeMerchantState, UnknownState, parse_state

_RUN = {"act": 2, "floor": 20, "ascension": 0}


def _fake_merchant(started_fight: bool = False, gold_short: bool = False) -> dict:
    items = [
        {
            "index": 0,
            "category": "relic",
            "price": 150,
            "is_stocked": True,
            "can_afford": not gold_short,
            "relic_id": "VAJRA",
            "relic_name": "Vajra",
            "relic_description": "Start each combat with 1 Strength.",
            "keywords": [],
        },
        {
            "index": 1,
            "category": "relic",
            "price": 90,
            "is_stocked": False,
            "can_afford": True,
            "relic_id": "ANCHOR",
            "relic_name": "Anchor",
            "relic_description": "Start each combat with 10 Block.",
            "keywords": [],
        },
    ]
    return {
        "state_type": "fake_merchant",
        "fake_merchant": {
            "event_id": "FAKE_MERCHANT",
            "event_name": "Fake Merchant",
            "started_fight": started_fight,
            "shop": {"items": [] if started_fight else items, "can_proceed": True},
        },
        "run": _RUN,
    }


def _sphere(**overrides) -> dict:
    sphere = {
        "instructions_title": "Crystal Sphere",
        "instructions_description": "Use divination tools to reveal cells.",
        "grid_width": 9,
        "grid_height": 11,
        "cells": [
            {"x": 4, "y": 7, "is_hidden": True, "is_clickable": True},
            {
                "x": 2,
                "y": 3,
                "is_hidden": False,
                "is_clickable": False,
                "item_type": "CrystalSphereGold",
                "is_good": True,
            },
        ],
        "clickable_cells": [{"x": 4, "y": 7}, {"x": 5, "y": 7}],
        "revealed_items": [
            {
                "item_type": "CrystalSphereGold",
                "x": 2,
                "y": 3,
                "width": 1,
                "height": 1,
                "is_good": True,
            }
        ],
        "tool": "big",
        "can_use_big_tool": True,
        "can_use_small_tool": True,
        "divinations_left_text": "3 divinations remaining",
        "can_proceed": False,
    }
    sphere.update(overrides)
    return {"state_type": "crystal_sphere", "crystal_sphere": sphere, "run": _RUN}


def test_a_fake_merchant_parses_into_its_own_state_with_a_relic_shop():
    state = parse_state(_fake_merchant())
    assert isinstance(state, FakeMerchantState)
    assert [i.relic_name for i in state.fake_merchant.shop.items] == ["Vajra", "Anchor"]


def test_a_fake_merchant_offers_affordable_stocked_relics_and_leaving():
    actions = legal_actions(parse_state(_fake_merchant()))
    assert actions == [ShopPurchase(index=0), Proceed()]


def test_a_fake_merchant_the_player_cannot_afford_only_offers_leaving():
    assert legal_actions(parse_state(_fake_merchant(gold_short=True))) == [Proceed()]


def test_a_fake_merchant_after_the_fight_only_offers_leaving():
    assert legal_actions(parse_state(_fake_merchant(started_fight=True))) == [Proceed()]


def test_a_crystal_sphere_parses_with_its_cells_and_tools():
    state = parse_state(_sphere())
    assert isinstance(state, CrystalSphereState)
    sphere = state.crystal_sphere
    assert (sphere.grid_width, sphere.grid_height) == (9, 11)
    assert sphere.tool == "big"
    assert [(c.x, c.y) for c in sphere.clickable_cells] == [(4, 7), (5, 7)]


def test_a_crystal_sphere_offers_each_clickable_cell_and_the_other_tool():
    actions = legal_actions(parse_state(_sphere()))
    assert CrystalSphereClickCell(x=4, y=7) in actions
    assert CrystalSphereClickCell(x=5, y=7) in actions
    assert CrystalSphereSetTool(tool="small") in actions
    assert CrystalSphereSetTool(tool="big") not in actions  # already the active tool


def test_a_crystal_sphere_only_offers_a_tool_the_game_says_can_be_used():
    actions = legal_actions(parse_state(_sphere(can_use_small_tool=False)))
    assert not any(isinstance(a, CrystalSphereSetTool) for a in actions)


def test_a_crystal_sphere_offers_leaving_only_when_the_game_allows_it():
    assert CrystalSphereProceed() not in legal_actions(parse_state(_sphere()))
    finished = _sphere(can_proceed=True, clickable_cells=[])
    assert CrystalSphereProceed() in legal_actions(parse_state(finished))


def test_both_minigame_screens_count_as_stable():
    assert is_stable(_fake_merchant())
    assert is_stable(_sphere())


def test_an_overlay_with_no_known_action_stays_unknown_and_offers_nothing():
    # The mod's catch-all ``overlay`` says it "may require manual interaction in-game", so the
    # runner raising StuckError there is the honest outcome (docs/BRIDGE.md).
    raw = {"state_type": "overlay", "overlay": {"screen_type": "NSomething", "message": "..."}}
    state = parse_state(raw)
    assert isinstance(state, UnknownState)
    assert legal_actions(state) == []
