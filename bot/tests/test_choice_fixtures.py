"""Acceptance tests of step 3.2: the out-of-combat rules, on states the bot really met.

Each fixture in ``fixtures/v0.111.1/choices/`` is one raw state copied from a run log by
``bot.tools.record_choice``. A rule test loads one, sometimes edits a number (HP, gold) to put the
agent in the situation the rule is about, and asserts the action chosen.
"""

import copy
import json

import pytest

from bot.agents.heuristic import HeuristicAgent
from bot.bridge.actions import (
    ClaimReward,
    ClaimTreasureRelic,
    ConfirmSelection,
    DiscardPotion,
    Proceed,
    SelectCard,
    SelectCardReward,
    SelectRelic,
    ShopPurchase,
    SkipCardReward,
)
from bot.bridge.legal import legal_actions
from bot.bridge.state import GameState, parse_state
from bot.tests.scripted import FIXTURE_DIR

CHOICES = FIXTURE_DIR / "choices"
VERSION = "v0.111.1"


def choice_raw(name: str) -> dict:
    """The raw state of a recorded choice, checked to be from the game version we test on."""
    saved = json.loads((CHOICES / f"{name}.json").read_text())
    assert saved["game_version"] == VERSION
    return saved["state"]


def choice_state(name: str) -> GameState:
    """The typed state of a recorded choice."""
    return parse_state(choice_raw(name))


@pytest.mark.parametrize("path", sorted(CHOICES.glob("*.json")), ids=lambda p: p.stem)
def test_every_recorded_choice_gets_a_legal_action(path):
    state = choice_state(path.stem)
    actions = legal_actions(state)
    assert actions, "a recorded choice must offer actions"
    assert HeuristicAgent(0).choose(state, actions) in actions


# --- helpers for the rule tests ------------------------------------------------------------


def edited(name: str, edit) -> GameState:
    """A recorded choice with ``edit(raw)`` applied to its raw state, then parsed."""
    raw = copy.deepcopy(choice_raw(name))
    edit(raw)
    return parse_state(raw)


def decide(state: GameState, agent: HeuristicAgent | None = None):
    """What the heuristic agent does on ``state``, checked to be one of the legal actions."""
    actions = legal_actions(state)
    action = (agent or HeuristicAgent(0)).choose(state, actions)
    assert action in actions
    return action


def _fill_belt(raw: dict) -> None:
    """Put a potion in every slot of the belt."""
    raw["player"]["potions"] = [
        {
            "id": "FIRE_POTION",
            "name": "Fire Potion",
            "description": "Deal 20 damage.",
            "slot": slot,
            "can_use_in_combat": True,
            "target_type": "AnyEnemy",
            "keywords": [],
        }
        for slot in range(raw["player"]["max_potion_slots"])
    ]


def _claim_everything(state, agent) -> list:
    """Follow the agent through a rewards screen, removing each claimed item, until it leaves."""
    raw = copy.deepcopy(state.model_dump(mode="json"))
    taken = []
    for _ in range(10):
        current = parse_state(raw)
        action = decide(current, agent)
        taken.append(action)
        if not isinstance(action, ClaimReward):
            return taken
        raw["rewards"]["items"] = [i for i in raw["rewards"]["items"] if i["index"] != action.index]
    raise AssertionError(f"never left the rewards screen: {taken}")


# --- rewards, card rewards, treasure -------------------------------------------------------


def test_claims_every_reward_before_proceeding():
    state = choice_state("rewards_with_potion")
    kinds = [i.type for i in state.rewards.items]
    taken = _claim_everything(state, HeuristicAgent(0))
    assert isinstance(taken[-1], Proceed)
    assert len(taken) == len(kinds) + 1


def test_does_not_claim_a_potion_with_a_full_belt_and_does_not_discard_one_to_make_room():
    state = edited("rewards_with_potion", _fill_belt)
    potion_index = next(i.index for i in state.rewards.items if i.type == "potion")
    taken = _claim_everything(state, HeuristicAgent(0))
    assert ClaimReward(index=potion_index) not in taken
    assert not any(isinstance(a, DiscardPotion) for a in taken)
    assert isinstance(taken[-1], Proceed)


def test_a_card_reward_skipped_on_this_floor_is_not_opened_again():
    agent = HeuristicAgent(0)
    weak = edited("card_reward_early", _make_every_card_weak)
    assert isinstance(decide(weak, agent), SkipCardReward)
    # The skipped card stays listed on the rewards screen of the same floor (BRIDGE.md).
    rewards = edited("rewards_with_potion", lambda raw: raw["run"].update(floor=weak.run.floor))
    taken = _claim_everything(rewards, agent)
    assert all(not (isinstance(a, ClaimReward) and a.index == 2) for a in taken)
    assert isinstance(taken[-1], Proceed)


def _make_every_card_weak(raw: dict) -> None:
    for card in raw["card_reward"]["cards"]:
        card.update(description="Gain 3 Block.", type="Skill", rarity="Common", cost="1")


def test_takes_a_card_reward_instead_of_skipping_with_a_starter_deck():
    action = decide(choice_state("card_reward_early"))
    assert isinstance(action, SelectCardReward)


def test_takes_the_strongest_card_of_the_reward():
    state = edited("card_reward_early", _make_third_card_strongest)
    assert decide(state) == SelectCardReward(card_index=2)


def _make_third_card_strongest(raw: dict) -> None:
    cards = raw["card_reward"]["cards"]
    for card in cards[:2]:
        card.update(description="Deal 7 damage.", type="Attack", rarity="Common", cost="1")
    cards[2].update(description="Deal 14 damage.", type="Attack", rarity="Common", cost="1")


def test_skips_a_borderline_card_when_the_deck_is_large_but_takes_it_when_it_is_small():
    def borderline(raw: dict) -> None:
        for card in raw["card_reward"]["cards"]:
            card.update(description="Deal 5 damage twice.", type="Attack", rarity="Common")

    state = edited("card_reward_early", borderline)
    assert isinstance(decide(state), SelectCardReward)  # a starter deck: bar 7, card scores 10
    big = HeuristicAgent(0)
    big._deck.observe(choice_state("card_select_remove"))  # a deck of 15
    for _ in range(10):  # ... and ten more cards taken since: bar 7 + 0.25 * 13 = 10.25
        big._deck.observe(state, SelectCardReward(card_index=0))
    assert isinstance(decide(state, big), SkipCardReward)


def test_a_reward_screen_with_nothing_left_to_claim_proceeds():
    def only_proceed(raw: dict) -> None:
        raw["rewards"]["items"] = []

    assert isinstance(decide(edited("rewards_with_potion", only_proceed)), Proceed)


def test_claims_the_chest_relic_once_then_leaves():
    state = choice_state("treasure_chest")
    agent = HeuristicAgent(0)
    first = decide(state, agent)
    assert isinstance(first, ClaimTreasureRelic)
    # Once the game lets us leave (``can_proceed``) we do, even if the relic is still listed.
    leavable = edited("treasure_chest", lambda raw: raw["treasure"].update(can_proceed=True))
    assert isinstance(decide(leavable, agent), Proceed)


def test_takes_a_relic_when_offered_a_choice_and_never_skips():
    def offer(raw: dict) -> None:
        raw.clear()
        raw.update(
            state_type="relic_select",
            run={"act": 1, "floor": 8, "ascension": 0},
            relic_select={
                "prompt": "Choose a relic.",
                "can_skip": True,
                "relics": [
                    {"index": i, "id": f"R{i}", "name": f"R{i}", "rarity": "Boss", "keywords": []}
                    for i in range(3)
                ],
            },
        )

    assert isinstance(decide(edited("treasure_chest", offer)), SelectRelic)


def test_the_3_1_agent_leaves_every_screen_but_combat_to_the_random_agent():
    from bot.agents.random_agent import RandomAgent

    for name in ("card_reward_early", "rewards_with_potion", "treasure_chest", "map_elite_or_shop"):
        state = choice_state(name)
        actions = legal_actions(state)
        old = HeuristicAgent(7, out_of_combat=False).choose(state, actions)
        assert old == RandomAgent(7).choose(state, actions), name


# --- the map --------------------------------------------------------------------------------


def _map_at(name: str, hp: int, gold: int | None = None):
    def edit(raw: dict) -> None:
        raw["player"]["hp"] = hp
        if gold is not None:
            raw["player"]["gold"] = gold

    return edited(name, edit)


def _type_of(state, action) -> str:
    return next(o.type for o in state.map.next_options if o.index == action.index)


def test_map_takes_the_elite_path_at_full_hp():
    state = _map_at("map_elite_or_unknown", hp=82, gold=100)
    assert _type_of(state, decide(state)) == "Elite"


def test_map_avoids_an_elite_path_at_low_hp():
    state = _map_at("map_elite_or_unknown", hp=20, gold=100)
    assert _type_of(state, decide(state)) != "Elite"


def test_map_avoids_an_elite_when_a_shop_is_the_alternative_and_hp_is_low():
    state = _map_at("map_elite_or_shop", hp=25)
    assert _type_of(state, decide(state)) == "Shop"


def test_map_looks_past_the_next_node_to_the_rest_site_that_a_hurt_player_needs():
    # Two plain options; only one leads to a rest site. Hurt, the agent walks toward it.
    def edit(raw: dict) -> None:
        raw["player"]["hp"] = 20
        graph = raw["map"]
        graph["nodes"] = [
            {"col": 0, "row": 1, "type": "Monster", "children": [[0, 2]]},
            {"col": 1, "row": 1, "type": "Monster", "children": [[1, 2]]},
            {"col": 0, "row": 2, "type": "Monster", "children": []},
            {"col": 1, "row": 2, "type": "RestSite", "children": []},
        ]
        graph["next_options"] = [
            {"index": 0, "col": 0, "row": 1, "type": "Monster", "leads_to": []},
            {"index": 1, "col": 1, "row": 1, "type": "Monster", "leads_to": []},
        ]

    state = edited("map_elite_or_unknown", edit)
    assert decide(state).index == 1


def test_map_without_a_node_list_still_picks_an_option():
    def edit(raw: dict) -> None:
        raw["map"]["nodes"] = []

    state = edited("map_elite_or_shop", edit)
    assert decide(state) in legal_actions(state)


def test_map_choices_are_repeatable_for_the_same_seed():
    state = _map_at("map_elite_or_unknown", hp=60)
    assert decide(state, HeuristicAgent(3)) == decide(state, HeuristicAgent(3))


# --- rest sites -----------------------------------------------------------------------------


def _rest_at(hp: int, enable=None):
    def edit(raw: dict) -> None:
        raw["player"]["hp"] = hp
        for option in raw["rest_site"]["options"]:
            if enable is not None:
                option["is_enabled"] = option["id"] in enable

    return edited("rest_site_low_hp", edit)


def _rest_kind(state, action) -> str:
    return next(o.id for o in state.rest_site.options if o.index == action.index)


def test_rests_below_half_hp():
    state = _rest_at(hp=30)
    assert _rest_kind(state, decide(state)) == "HEAL"


def test_smiths_at_high_hp():
    state = _rest_at(hp=75)
    assert _rest_kind(state, decide(state)) == "SMITH"


def test_rests_before_the_boss_when_hurt_but_not_hurt_enough_for_an_ordinary_rest():
    def row_before_boss(raw: dict) -> None:
        raw["player"]["hp"] = 60
        for option in raw["map"]["next_options"]:
            option["row"] = raw["map"]["boss"]["row"] - 1

    agent = HeuristicAgent(0)
    decide(edited("map_elite_or_shop", row_before_boss), agent)  # the agent walks to that row
    state = _rest_at(hp=int(0.6 * 80))
    assert _rest_kind(state, decide(state, agent)) == "HEAL"
    assert _rest_kind(state, decide(state)) == "SMITH"  # a fresh agent: no boss ahead


def test_heals_when_smith_is_not_on_offer_and_smiths_when_heal_is_not():
    state = _rest_at(hp=75, enable={"HEAL"})
    assert _rest_kind(state, decide(state)) == "HEAL"
    state = _rest_at(hp=10, enable={"SMITH"})
    assert _rest_kind(state, decide(state)) == "SMITH"


def test_an_option_it_does_not_know_is_taken_only_when_heal_and_smith_are_gone():
    def hatch(raw: dict) -> None:
        raw["rest_site"]["options"].append(
            {"index": 2, "id": "HATCH", "name": "Hatch", "description": "", "is_enabled": True}
        )
        for option in raw["rest_site"]["options"][:2]:
            option["is_enabled"] = False

    state = edited("rest_site_low_hp", hatch)
    action = decide(state)
    assert _rest_kind(state, action) == "HATCH"


def test_leaves_the_rest_site_once_nothing_is_left_to_do():
    def done(raw: dict) -> None:
        raw["rest_site"]["options"] = []
        raw["rest_site"]["can_proceed"] = True

    assert isinstance(decide(edited("rest_site_low_hp", done)), Proceed)


# --- card-selection screens -----------------------------------------------------------------


def _picked_card(state, action):
    """The card a toggle action refers to, from the screen of ``state``."""
    screen = getattr(state, "card_select", None) or state.hand_select
    if isinstance(action, SelectCard):
        return screen.cards[action.index]
    return next(c for c in screen.cards if c.index == action.card_index)


def _with_card(fixture: str, position: int, **card):
    def edit(raw: dict) -> None:
        screen = raw.get("card_select") or raw["hand_select"]
        screen["cards"][position].update(card)

    return edited(fixture, edit)


def test_upgrade_screen_prefers_bash_and_non_basics_over_strike():
    state = choice_state("card_select_upgrade")
    assert _picked_card(state, decide(state)).name not in ("Strike", "Defend")
    starters = edited(
        "card_select_upgrade",
        lambda raw: raw["card_select"].update(cards=raw["card_select"]["cards"][:8]),
    )
    assert [c.name for c in starters.card_select.cards][-1] == "Bash"
    assert _picked_card(starters, decide(starters)).name == "Bash"


def test_upgrade_screen_never_picks_a_card_that_is_already_upgraded():
    state = choice_state("card_select_upgrade")
    chosen = _picked_card(state, decide(state))
    assert not chosen.is_upgraded


def test_remove_screen_removes_a_curse_then_a_strike():
    state = choice_state("card_select_remove")
    assert _picked_card(state, decide(state)).name == "Strike"
    cursed = _with_card(
        "card_select_remove",
        7,
        name="Regret",
        id="REGRET",
        type="Curse",
        rarity="Curse",
        description="Unplayable.",
    )
    assert _picked_card(cursed, decide(cursed)).name == "Regret"


def test_choose_a_card_screen_picks_a_card_and_does_not_cancel():
    state = choice_state("card_select_choose")
    assert isinstance(decide(state), SelectCard)


def test_put_on_top_of_the_draw_pile_picks_the_best_card():
    state = choice_state("card_select_put_on_top")
    assert _picked_card(state, decide(state)).name == "Bash"


def test_hand_select_exhausts_a_status_or_the_weakest_card():
    state = choice_state("hand_select_exhaust")
    assert _picked_card(state, decide(state)).name == "Strike"  # not the Setup Strike
    wound = _with_card(
        "hand_select_exhaust",
        0,
        name="Wound",
        id="WOUND",
        type="Status",
        rarity="Status",
        description="Unplayable.",
    )
    assert _picked_card(wound, decide(wound)).name == "Wound"


def test_hand_select_upgrades_the_best_card():
    state = _with_card("hand_select_upgrade", 0, name="Bash", id="BASH")
    assert _picked_card(state, decide(state)).name == "Bash"


def test_hand_select_make_free_prefers_the_costliest_good_card():
    state = _with_card(
        "hand_select_make_free", 4, name="Bludgeon", cost="3", description="Deal 32 damage."
    )
    assert _picked_card(state, decide(state)).name == "Bludgeon"


def test_a_selection_screen_is_picked_then_confirmed_and_never_toggled_twice():
    agent = HeuristicAgent(0)
    state = choice_state("card_select_upgrade")
    first = decide(state, agent)
    ready = edited("card_select_upgrade", lambda raw: raw["card_select"].update(can_confirm=True))
    assert isinstance(decide(ready, agent), ConfirmSelection)
    assert isinstance(first, SelectCard)


# --- the shop -------------------------------------------------------------------------------


def _shop_with(gold: int, unstock=(), fill_belt=False):
    """The recorded shop with ``gold`` to spend; ``can_afford`` follows the prices."""

    def edit(raw: dict) -> None:
        raw["player"]["gold"] = gold
        for item in raw["shop"]["items"]:
            item["can_afford"] = item["price"] <= gold
            if item["index"] in unstock:
                item["is_stocked"] = False
        if fill_belt:
            _fill_belt(raw)

    return edited("shop_early", edit)


def _bought(state, action):
    assert isinstance(action, ShopPurchase)
    return next(i for i in state.shop.items if i.index == action.index)


def _shop_walk(state, agent=None, limit: int = 12) -> list:
    """Follow the agent through a shop, taking each purchase out of the stock and the gold."""
    agent = agent or HeuristicAgent(0)
    raw = copy.deepcopy(state.model_dump(mode="json"))
    bought = []
    for _ in range(limit):
        current = parse_state(raw)
        action = decide(current, agent)
        if not isinstance(action, ShopPurchase):
            assert isinstance(action, Proceed)
            return bought
        item = _bought(current, action)
        bought.append(item)
        raw["player"]["gold"] -= item.price
        for other in raw["shop"]["items"]:
            if other["index"] == item.index:
                other["is_stocked"] = False
            other["can_afford"] = other["is_stocked"] and other["price"] <= raw["player"]["gold"]
    raise AssertionError(f"never left the shop: {[i.index for i in bought]}")


def test_shop_buys_removal_when_affordable():
    state = _shop_with(gold=80)
    assert _bought(state, decide(state)).category == "card_removal"


def test_shop_buys_a_good_card_and_leaves():
    state = _shop_with(gold=60, unstock={13})
    bought = _shop_walk(state)
    assert bought, "a good card is on offer for 60 gold"
    assert all(i.category == "card" for i in bought)
    assert sum(i.price for i in bought) <= 60


def test_shop_leaves_with_nothing_worth_buying():
    state = _shop_with(gold=10)
    assert isinstance(decide(state), Proceed)


def test_shop_never_buys_the_same_item_twice_when_the_game_keeps_listing_it():
    state = _shop_with(gold=200)
    agent = HeuristicAgent(0)
    first = decide(state, agent)  # the purchase "does nothing": the same state comes back
    second = decide(state, agent)
    assert first != second


def test_shop_does_not_buy_a_potion_with_a_full_belt():
    state = _shop_with(gold=60, unstock={0, 1, 2, 3, 4, 5, 6, 13}, fill_belt=True)
    assert isinstance(decide(state), Proceed)
    roomy = _shop_with(gold=60, unstock={0, 1, 2, 3, 4, 5, 6, 13})
    assert _bought(roomy, decide(roomy)).category == "potion"


def test_shop_tries_the_removal_before_a_relic_and_a_relic_before_a_card():
    state = _shop_with(gold=1000)
    order = [i.category for i in _shop_walk(state)]
    assert order[0] == "card_removal"
    assert order.index("relic") < order.index("card")


# --- events ---------------------------------------------------------------------------------


def _event_with(name: str, options: dict[int, str] | None = None, hp: int | None = None):
    """A recorded event whose option descriptions (by index) and the player's HP are replaced."""

    def edit(raw: dict) -> None:
        if hp is not None:
            raw["player"]["hp"] = hp
        for option in raw["event"]["options"]:
            if options and option["index"] in options:
                option["description"] = options[option["index"]]

    return edited(name, edit)


def _option_title(state, action) -> str:
    return next(o.title for o in state.event.options if o.index == action.index)


def test_neow_picks_the_best_option_by_what_its_text_promises():
    state = choice_state("event_neow")
    titles = [o.title for o in state.event.options]
    assert "Large Capsule" in titles  # two random relics outweigh a Strike and a Defend
    assert _option_title(state, decide(state)) == "Large Capsule"


def test_event_avoids_hp_loss_at_low_hp():
    # Trudge On: Gain 65 Gold. Lose 8 HP.  versus  Rest: Heal 24 HP. Fight some enemies.
    state = choice_state("event_dense_vegetation")
    low = _event_with("event_dense_vegetation", hp=12)
    assert _option_title(low, decide(low)) == "Rest"
    assert _option_title(state, decide(state)) in ("Trudge On", "Rest")


def test_event_never_takes_an_option_that_would_kill_it():
    state = _event_with("event_dense_vegetation", options={0: "Lose 99 HP.", 1: "Nothing."}, hp=20)
    assert _option_title(state, decide(state)) != state.event.options[0].title


def test_event_takes_free_gold_or_a_relic_over_a_cost():
    free = _event_with("event_slippery_bridge", {0: "Gain 100 Gold.", 1: "Lose 10 HP."}, hp=70)
    assert decide(free).index == 0
    relic = _event_with("event_slippery_bridge", {0: "Lose 10 Gold.", 1: "Obtain a random Relic."})
    assert decide(relic).index == 1


def test_event_takes_a_card_removal_over_a_little_gold():
    state = _event_with(
        "event_slippery_bridge", {0: "Gain 30 Gold.", 1: "Remove 1 card from your Deck."}
    )
    assert decide(state).index == 1


def test_event_refuses_a_curse_for_a_small_reward():
    state = _event_with(
        "event_slippery_bridge",
        {0: "Add Injury to your Deck. Gain 20 Gold.", 1: "Nothing happens."},
    )
    assert decide(state).index == 1


def test_event_dialogue_is_advanced_before_anything_else():
    def talk(raw: dict) -> None:
        raw["event"]["in_dialogue"] = True
        raw["event"]["options"] = []

    state = edited("event_slippery_bridge", talk)
    assert type(decide(state)).__name__ == "AdvanceDialogue"


def test_a_lone_proceed_option_is_taken():
    def only_proceed(raw: dict) -> None:
        raw["event"]["options"] = [
            {
                "index": 0,
                "title": "Proceed",
                "description": "",
                "is_locked": False,
                "is_proceed": True,
                "was_chosen": False,
                "keywords": [],
            }
        ]

    state = edited("event_slippery_bridge", only_proceed)
    assert decide(state).index == 0


def test_an_event_whose_text_it_cannot_read_still_gets_a_legal_choice():
    state = _event_with("event_slippery_bridge", {0: "The lights flicker.", 1: "Something stirs."})
    assert decide(state) in legal_actions(state)


# --- enchanting relics: the mod sees the enchant previews now (step 3.4) ---------------------


def _shop_with_gold(raw: dict, gold: int) -> None:
    raw["player"]["gold"] = gold
    for item in raw["shop"]["items"]:
        item["can_afford"] = item["price"] <= gold


def test_a_crystal_sphere_with_no_divinations_left_is_left_at_once_not_clicked_at_random():
    from bot.bridge.actions import CrystalSphereProceed

    state = choice_state("crystal_sphere_no_divinations_left")
    assert len(legal_actions(state)) > 50  # dozens of cell clicks and one way out
    for seed in range(8):
        assert decide(state, HeuristicAgent(seed)) == CrystalSphereProceed()


def test_a_crystal_sphere_that_cannot_be_left_yet_still_gets_a_legal_click():
    state = edited(
        "crystal_sphere_no_divinations_left",
        lambda raw: raw["crystal_sphere"].update(can_proceed=False),
    )
    assert isinstance(decide(state), type(legal_actions(state)[0]))


def _emptied_shop(can_proceed: bool):
    """A shop the Lord's Parasol has bought out, as the live game showed it (step 3.4 live check:
    every item unstocked, inventory open). ``can_proceed`` is False in the recorded 3.2 wedge."""

    def edit(raw: dict) -> None:
        shop = raw["shop"]
        for item in shop["items"]:
            item["is_stocked"] = False
            item["can_afford"] = False
        shop.update(can_proceed=can_proceed, inventory_open=True, busy=False)

    return edited("shop_proceed_refused", edit)


@pytest.mark.parametrize("can_proceed", [False, True], ids=["game_says_no", "game_says_yes"])
def test_an_emptied_shop_is_left_by_proceed_whatever_the_game_reports(can_proceed):
    state = _emptied_shop(can_proceed)
    actions = legal_actions(state)
    assert actions == [Proceed()], "nothing to buy, so leaving is the only action"
    assert decide(state) == Proceed()
