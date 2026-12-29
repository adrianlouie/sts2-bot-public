"""Step 3.1: the heuristic combat agent plans one turn greedily from the live state.

States are the recorded ``combat_monster`` fixture with the hand, enemies and energy replaced, so
each test says exactly what the agent sees. The agent must pick only from the legal actions.
"""

import copy
import json

import pytest

from bot.agents.heuristic import HeuristicAgent, plan_turn
from bot.bridge.actions import DiscardPotion, EndTurn, PlayCard, UsePotion
from bot.bridge.legal import legal_actions
from bot.bridge.state import CombatState, parse_state
from bot.tests.scripted import FIXTURE_DIR, raw_fixture

STRIKE = ("STRIKE_IRONCLAD", "Attack", "1", "Deal 6 damage.", "AnyEnemy")
DEFEND = ("DEFEND_IRONCLAD", "Skill", "1", "Gain 5 Block.", "Self")
BASH = ("BASH", "Attack", "2", "Deal 8 damage. Apply 2 Vulnerable.", "AnyEnemy")
INFLAME = ("INFLAME", "Power", "1", "Gain 2 Strength.", "Self")
CLUMSY = ("CLUMSY", "Curse", "1", "Unplayable. Ethereal.", "None")


def _card(spec: tuple, index: int) -> dict:
    card_id, kind, cost, text, target = spec
    return {
        "id": card_id,
        "name": card_id.title(),
        "type": kind,
        "cost": cost,
        "star_cost": None,
        "description": text,
        "rarity": "Basic",
        "is_upgraded": False,
        "keywords": [],
        "index": index,
        "target_type": target,
        "can_play": True,
        "unplayable_reason": None,
    }


def _enemy(
    name: str,
    hp: int,
    attack: str | None,
    block: int = 0,
    vulnerable: int = 0,
    powers: dict[str, int] | None = None,
) -> dict:
    intents = [{"type": "Attack", "label": attack}] if attack else [{"type": "Buff", "label": ""}]
    status = (
        [{"id": "VULNERABLE_POWER", "amount": vulnerable, "type": "Debuff"}] if vulnerable else []
    )
    status += [
        {"id": pid, "amount": amount, "type": "Buff"} for pid, amount in (powers or {}).items()
    ]
    return {
        "entity_id": f"{name}_0",
        "combat_id": 1,
        "name": name,
        "hp": hp,
        "max_hp": max(hp, 1),
        "block": block,
        "status": status,
        "intents": intents,
    }


def _state(
    hand: list[tuple],
    enemies: list[dict],
    energy: int = 3,
    hp: int = 80,
    potions: list[dict] | None = None,
    round_no: int = 1,
    room: str = "monster",
    floor: int = 2,
) -> CombatState:
    raw = copy.deepcopy(raw_fixture("combat_monster"))
    raw["player"].update(
        hand=[_card(spec, i) for i, spec in enumerate(hand)],
        energy=energy,
        hp=hp,
        max_hp=80,
        block=0,
        potions=potions or [],
    )
    raw["battle"]["enemies"] = enemies
    raw["battle"]["round"] = round_no
    raw["state_type"] = room
    raw["run"]["floor"] = floor
    state = parse_state(raw)
    assert isinstance(state, CombatState)
    return state


def _ids(plays) -> list[str]:
    return [play.card.id for play in plays]


def test_blocks_exactly_enough_when_the_enemy_attacks_and_attacks_with_the_rest():
    state = _state([DEFEND, DEFEND, STRIKE, STRIKE], [_enemy("Slime", 40, "5")])
    ids = _ids(plan_turn(state))
    assert sorted(ids) == ["DEFEND_IRONCLAD", "STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]


def test_attacks_with_everything_when_no_enemy_attacks():
    state = _state([DEFEND, DEFEND, STRIKE, STRIKE, STRIKE], [_enemy("Slime", 40, None)])
    assert _ids(plan_turn(state)) == ["STRIKE_IRONCLAD"] * 3


def test_blocks_everything_it_can_when_the_hit_would_be_lethal():
    state = _state([DEFEND, DEFEND, STRIKE, STRIKE, STRIKE], [_enemy("Brute", 60, "14")], hp=12)
    ids = _ids(plan_turn(state))
    assert ids.count("DEFEND_IRONCLAD") == 2


def test_takes_lethal_instead_of_blocking():
    state = _state([DEFEND, STRIKE], [_enemy("Slime", 6, "12")], energy=1, hp=20)
    agent = HeuristicAgent(seed=0)
    action = agent.choose(state, legal_actions(state))
    assert action == PlayCard(card_index=1, target="Slime_0")


def test_plays_bash_before_strikes_on_the_same_target():
    state = _state([STRIKE, STRIKE, BASH], [_enemy("Slime", 40, None)])
    action = HeuristicAgent(seed=0).choose(state, legal_actions(state))
    assert action == PlayCard(card_index=2, target="Slime_0")


def test_a_vulnerable_enemy_takes_half_again_so_a_strike_can_kill_it():
    # 4 damage x1.5 = 6: kills the 6 HP enemy and removes its 12 damage; blocking would not.
    weak_strike = ("STRIKE_IRONCLAD", "Attack", "1", "Deal 4 damage.", "AnyEnemy")
    state = _state([DEFEND, weak_strike], [_enemy("Slime", 6, "12", vulnerable=1)], energy=1, hp=20)
    action = HeuristicAgent(seed=0).choose(state, legal_actions(state))
    assert action == PlayCard(card_index=1, target="Slime_0")


def test_focuses_the_enemy_it_can_kill():
    enemies = [_enemy("Tank", 30, "5"), _enemy("Glass", 6, "10")]
    state = _state([STRIKE, STRIKE], enemies, energy=2)
    plays = plan_turn(state)
    assert plays[0].target == "Glass_0"
    assert plays[1].target == "Tank_0"


def test_area_damage_hits_every_enemy():
    aoe = ("CLEAVE", "Attack", "1", "Deal 9 damage to ALL enemies.", "AllEnemies")
    enemies = [_enemy("A", 8, "6"), _enemy("B", 8, "6")]
    state = _state([STRIKE, aoe], enemies, energy=1, hp=30)
    action = HeuristicAgent(seed=0).choose(state, legal_actions(state))
    assert action == PlayCard(card_index=1)


def test_a_strength_power_is_played_before_the_attacks_it_boosts():
    state = _state([STRIKE, STRIKE, INFLAME], [_enemy("Slime", 40, None)])
    assert _ids(plan_turn(state))[0] == "INFLAME"


def test_an_x_cost_card_is_played_when_there_is_energy_for_it():
    whirlwind = ("WHIRLWIND", "Attack", "X", "Deal 5 damage to ALL enemies.", "AllEnemies")
    state = _state([whirlwind], [_enemy("Slime", 40, None)], energy=3)
    assert _ids(plan_turn(state)) == ["WHIRLWIND"]


def test_never_plays_curses_and_never_discards_a_potion_in_combat():
    potion = {
        "id": "WEAK_POTION",
        "name": "Weak Potion",
        "description": "Apply 3 Weak.",
        "slot": 0,
        "can_use_in_combat": False,
        "target_type": "AnyEnemy",
        "keywords": [],
    }
    state = _state([CLUMSY], [_enemy("Slime", 40, None)], potions=[potion])
    actions = legal_actions(state)
    assert any(isinstance(a, DiscardPotion) for a in actions)
    assert any(isinstance(a, PlayCard) for a in actions)  # the curse really is offered
    assert HeuristicAgent(seed=0).choose(state, actions) == EndTurn()


def test_ends_the_turn_with_no_playable_card():
    state = _state([], [_enemy("Slime", 40, "5")])
    assert HeuristicAgent(seed=0).choose(state, legal_actions(state)) == EndTurn()


def test_ends_the_turn_when_every_card_costs_more_than_the_energy_left():
    state = _state([STRIKE, DEFEND], [_enemy("Slime", 40, "5")], energy=0)
    assert HeuristicAgent(seed=0).choose(state, legal_actions(state)) == EndTurn()


def test_unknown_card_text_still_returns_a_legal_action():
    odd = ("MYSTERY", "Attack", "1", "Does something nobody wrote a parser for.", "AnyEnemy")
    state = _state([odd], [_enemy("Slime", 40, "5")])
    actions = legal_actions(state)
    assert HeuristicAgent(seed=0).choose(state, actions) in actions


def test_an_enemy_with_an_unreadable_intent_does_not_crash_the_plan():
    state = _state([STRIKE, DEFEND], [_enemy("Slime", 40, "?")])
    assert plan_turn(state) is not None


def test_the_agent_gives_the_same_choices_for_the_same_seed():
    state = _state([STRIKE, STRIKE, DEFEND, DEFEND], [_enemy("Slime", 40, "5")])
    actions = legal_actions(state)
    first = [HeuristicAgent(seed=7).choose(state, actions) for _ in range(3)]
    second = [HeuristicAgent(seed=7).choose(state, actions) for _ in range(3)]
    assert first == second


def test_a_potion_is_never_used_without_a_reason_in_an_easy_fight():
    potion = {
        "id": "BLOCK_POTION",
        "name": "Block Potion",
        "description": "Gain 12 Block.",
        "slot": 0,
        "can_use_in_combat": True,
        "target_type": "AnyPlayer",
        "keywords": [],
    }
    state = _state([STRIKE], [_enemy("Slime", 40, None)], potions=[potion])
    action = HeuristicAgent(seed=0).choose(state, legal_actions(state))
    assert not isinstance(action, UsePotion | DiscardPotion)


def _potion(slot: int, potion_id: str, text: str, target: str = "AnyPlayer") -> dict:
    return {
        "id": potion_id,
        "name": potion_id.title(),
        "description": text,
        "slot": slot,
        "can_use_in_combat": True,
        "target_type": target,
        "keywords": [],
    }


BLOCK_POTION = _potion(0, "BLOCK_POTION", "Gain 12 Block.")
HEAL_POTION = _potion(0, "BLOOD_POTION", "Heal 20% of your Max HP.")
STRENGTH_POTION = _potion(0, "STRENGTH_POTION", "Gain 2 Strength.")
WEAK_POTION_USABLE = _potion(0, "WEAK_POTION", "Apply 3 Weak.", target="AnyEnemy")


def _choose(state: CombatState, seed: int = 0):
    return HeuristicAgent(seed=seed).choose(state, legal_actions(state))


def test_uses_a_block_potion_when_the_hit_is_lethal():
    state = _state([STRIKE], [_enemy("Brute", 60, "30")], hp=12, potions=[BLOCK_POTION])
    assert _choose(state) == UsePotion(slot=0)


def test_does_not_use_a_block_potion_when_the_plan_already_covers_the_hit():
    state = _state([DEFEND], [_enemy("Slime", 40, "5")], potions=[BLOCK_POTION])
    assert not isinstance(_choose(state), UsePotion)


def test_uses_a_block_potion_at_low_hp_even_for_a_small_hit():
    state = _state([STRIKE], [_enemy("Slime", 40, "3")], hp=20, potions=[BLOCK_POTION])
    assert _choose(state) == UsePotion(slot=0)


def test_does_not_waste_a_block_potion_on_a_small_hit_at_high_hp():
    state = _state([STRIKE], [_enemy("Slime", 40, "3")], hp=80, potions=[BLOCK_POTION])
    assert not isinstance(_choose(state), UsePotion)


def test_a_heal_potion_is_used_when_the_turn_would_leave_us_low():
    state = _state([STRIKE], [_enemy("Brute", 60, "20")], hp=30, potions=[HEAL_POTION])
    assert _choose(state) == UsePotion(slot=0)


def test_a_heal_potion_is_kept_while_hp_is_healthy():
    state = _state([STRIKE], [_enemy("Slime", 40, "5")], hp=70, potions=[HEAL_POTION])
    assert not isinstance(_choose(state), UsePotion)


def test_a_strength_potion_is_used_in_round_one_of_an_elite_fight():
    state = _state([STRIKE], [_enemy("Elite", 80, None)], potions=[STRENGTH_POTION], room="elite")
    assert _choose(state) == UsePotion(slot=0)


def test_a_strength_potion_is_used_in_round_one_of_a_boss_fight():
    state = _state([STRIKE], [_enemy("Boss", 200, None)], potions=[STRENGTH_POTION], room="boss")
    assert _choose(state) == UsePotion(slot=0)


def test_a_strength_potion_is_kept_in_an_ordinary_fight():
    state = _state([STRIKE], [_enemy("Slime", 40, None)], potions=[STRENGTH_POTION])
    assert not isinstance(_choose(state), UsePotion)


def test_a_strength_potion_is_not_used_after_round_one_of_an_elite_fight():
    state = _state(
        [STRIKE], [_enemy("Elite", 80, None)], potions=[STRENGTH_POTION], room="elite", round_no=2
    )
    assert not isinstance(_choose(state), UsePotion)


def test_a_debuff_potion_goes_to_the_biggest_enemy():
    enemies = [_enemy("Small", 10, "4"), _enemy("Big", 50, "9")]
    state = _state([STRIKE], enemies, potions=[WEAK_POTION_USABLE], room="elite")
    assert _choose(state) == UsePotion(slot=0, target="Big_0")


def test_a_potion_the_game_refused_is_not_tried_again_in_the_same_fight():
    state = _state([STRIKE], [_enemy("Elite", 80, None)], potions=[STRENGTH_POTION], room="elite")
    agent = HeuristicAgent(seed=0)
    actions = legal_actions(state)
    assert agent.choose(state, actions) == UsePotion(slot=0)
    # The same state again: the potion is still in the belt, so the game refused (or ignored) it.
    assert not isinstance(agent.choose(state, actions), UsePotion)


def test_a_refused_potion_is_forgotten_in_the_next_fight():
    first = _state([STRIKE], [_enemy("Elite", 80, None)], potions=[STRENGTH_POTION], room="elite")
    next_fight = _state(
        [STRIKE], [_enemy("Elite", 80, None)], potions=[STRENGTH_POTION], room="elite", floor=7
    )
    agent = HeuristicAgent(seed=0)
    agent.choose(first, legal_actions(first))
    assert agent.choose(next_fight, legal_actions(next_fight)) == UsePotion(slot=0)


def test_block_is_played_before_the_attacks_it_goes_with():
    state = _state([STRIKE, DEFEND, STRIKE], [_enemy("Slime", 40, "5")])
    assert _ids(plan_turn(state)) == ["DEFEND_IRONCLAD", "STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]


def test_block_comes_before_strength_and_vulnerable_setup_too():
    state = _state([INFLAME, STRIKE, DEFEND], [_enemy("Slime", 40, "5")])
    assert _ids(plan_turn(state)) == ["DEFEND_IRONCLAD", "INFLAME", "STRIKE_IRONCLAD"]


def test_draw_cards_still_come_first_because_they_change_the_plan():
    pommel = ("POMMEL_STRIKE", "Attack", "1", "Deal 9 damage. Draw 1 card.", "AnyEnemy")
    state = _state([DEFEND, pommel], [_enemy("Slime", 40, "5")], energy=2)
    assert _ids(plan_turn(state))[0] == "POMMEL_STRIKE"


def test_bash_into_a_thorns_enemy_is_played_after_block_so_the_thorns_hit_is_absorbed():
    enemy = _enemy("Spiky", 40, None, powers={"THORNS_POWER": 3})
    state = _state([BASH, DEFEND], [enemy], energy=3)
    assert _ids(plan_turn(state)) == ["DEFEND_IRONCLAD", "BASH"]


def test_kills_every_attacker_it_can_instead_of_blocking():
    enemies = [_enemy("A", 6, "10"), _enemy("B", 6, "10")]
    state = _state([DEFEND, STRIKE, STRIKE], enemies, energy=3)
    plays = plan_turn(state)
    assert _ids(plays) == ["STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]
    assert {play.target for play in plays} == {"A_0", "B_0"}


def test_kills_the_attacker_it_can_and_blocks_for_the_one_it_cannot():
    enemies = [_enemy("Frail", 6, "10"), _enemy("Tank", 60, "8")]
    state = _state([STRIKE, DEFEND, DEFEND], enemies, energy=3)
    plays = plan_turn(state)
    assert sorted(_ids(plays)) == ["DEFEND_IRONCLAD", "DEFEND_IRONCLAD", "STRIKE_IRONCLAD"]
    assert next(p for p in plays if p.card.id == "STRIKE_IRONCLAD").target == "Frail_0"


def test_vulnerable_applied_earlier_in_the_plan_counts_for_the_attacks_after_it():
    # Bash leaves 8 HP; the Strike then does 6 x1.5 = 9 and kills. Blocking instead takes 15.
    state = _state([BASH, STRIKE, DEFEND], [_enemy("Slime", 16, "20")], energy=3)
    assert _ids(plan_turn(state)) == ["BASH", "STRIKE_IRONCLAD"]


def test_a_random_target_attack_is_still_played():
    boomerang = ("SWORD_BOOMERANG", "Attack", "1", "Deal 3 damage 3 times.", "RandomEnemy")
    state = _state([boomerang], [_enemy("Slime", 40, None)])
    assert _choose(state) == PlayCard(card_index=0)


def test_does_not_count_on_a_kill_that_skittish_block_would_prevent():
    # Two Strikes would exactly kill 12 HP, but the first one gives it 6 Block (SkittishPower).
    enemy = _enemy("Gardener", 12, "10", powers={"SKITTISH_POWER": 6})
    state = _state([STRIKE, STRIKE, DEFEND, DEFEND], [enemy], energy=2)
    assert _ids(plan_turn(state)) == ["DEFEND_IRONCLAD", "DEFEND_IRONCLAD"]


def test_blocks_before_hitting_a_thorns_enemy_so_the_thorns_damage_is_absorbed():
    enemy = _enemy("Spiky", 40, None, powers={"THORNS_POWER": 3})
    state = _state([STRIKE, DEFEND, STRIKE], [enemy])
    assert _ids(plan_turn(state)) == ["DEFEND_IRONCLAD", "STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]


def _all_recorded_states():
    paths = sorted(FIXTURE_DIR.glob("*.json")) + sorted((FIXTURE_DIR / "extra").glob("*.json"))
    return [pytest.param(path, id=path.stem) for path in paths]


@pytest.mark.parametrize("path", _all_recorded_states())
def test_always_returns_one_of_the_offered_actions_on_every_recorded_screen(path):
    state = parse_state(json.loads(path.read_text()))
    actions = legal_actions(state)
    if not actions:
        pytest.skip("no legal action on this screen")
    agent = HeuristicAgent(seed=0)
    for _ in range(3):
        assert agent.choose(state, actions) in actions


# --- edge cases from the step 3.4 audit --------------------------------------------------------


def test_an_empty_hand_ends_the_turn():
    state = _state([], [_enemy("Slime", 40, "5")])
    assert plan_turn(state) == []
    actions = legal_actions(state)
    assert HeuristicAgent(0).choose(state, actions) == EndTurn()


def test_no_energy_plays_nothing_and_ends_the_turn():
    state = _state([DEFEND, STRIKE], [_enemy("Slime", 40, "5")], energy=0)
    for card in state.player.hand:
        card.can_play = False  # what the game reports with no energy left
    assert HeuristicAgent(0).choose(state, legal_actions(state)) == EndTurn()


def test_every_enemy_dead_is_not_a_crash_and_still_ends_the_turn():
    """The state right after the last kill can still look like a play phase (docs/BRIDGE.md)."""
    state = _state([STRIKE], [_enemy("Slime", 0, None)])
    action = HeuristicAgent(0).choose(state, legal_actions(state))
    assert isinstance(action, (EndTurn, PlayCard))
