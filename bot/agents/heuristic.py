"""The heuristic baseline: plan one combat turn greedily from the live state (step 3.1).

Sits in the agent layer of the data flow (state -> legal actions -> ``HeuristicAgent.choose`` ->
action). In a fight it enumerates the sets of hand cards that fit the energy, scores each with a
small one-turn simulation (damage dealt, damage prevented, kills, Vulnerable, Weak, Strength,
powers, and the enemy's Thorns and Skittish) and plays the first card of the best set. A set that
kills an attacker scores better than blocking its hit, because a dead enemy deals nothing. It
re-plans from the fresh state after every card, so draws, generated cards and dead enemies need
no special handling. Out of combat (step 3.2) the rules of ``bot.agents.choices`` answer each
screen from the deck that ``bot.agents.deck`` tracks, and ``RandomAgent`` takes whatever they
leave open. ``HeuristicAgent(seed, out_of_combat=False)`` is the 3.1 agent, combat only, kept so
its logs stay comparable.

Card and enemy numbers come from the bridge's text (``bot.agents.combat_text``). Draw order and
enemy move history are hidden, so a plan only ever knows the current hand and the intents shown.
The floor this agent sets is what the search of Phase 5 has to beat.
"""

from __future__ import annotations

import itertools
import random
from dataclasses import dataclass

from bot.agents.choices import OutOfCombat
from bot.agents.combat_text import CardEffect, card_effect, describe_effect, incoming_damage
from bot.agents.deck import DeckTracker
from bot.agents.random_agent import RandomAgent
from bot.agents.selection import SelectionDriver, is_selection
from bot.bridge.actions import Action, EndTurn, PlayCard, UsePotion
from bot.bridge.state import Card, CombatState, Enemy, GameState, Potion

# Score weights, in "points of enemy HP removed". Preventing damage is worth more than dealing it:
# an HP point lost is gone for the run, while a fight can be won a turn later.
_HP_LOSS_WEIGHT = 1.5
_LOW_HP_LOSS_WEIGHT = 3.0  # at or under 30% of max HP, every point lost is dangerous
_LOW_HP_FRACTION = 0.3
_DEATH_PENALTY = 1000.0  # a plan that leaves us dead is never chosen over one that does not
_KILL_BONUS = 3.0  # tempo: a dead enemy also stops buffing and summoning
_VULNERABLE_VALUE = 4.0  # per enemy newly made Vulnerable: +50% damage on later attacks
_STRENGTH_VALUE = 2.5  # per point of Strength: it lasts for the rest of the fight
_DRAW_VALUE = 2.0  # per card drawn
_ENERGY_VALUE = 1.5  # per energy gained
_UNKNOWN_CARD_VALUE = 0.5  # an attack or skill we cannot read: play it only with energy to spare
_NEVER = -100.0  # an unreadable curse, status or quest: never worth a play
_VULNERABLE_MULTIPLIER = 1.5  # VulnerablePower.CanonicalVars "DamageIncrease"
_WEAK_MULTIPLIER = 0.75  # WeakPower.CanonicalVars "DamageDecrease"
# Potion rules (step 3.1): defensive potions when the planned turn still hurts, the rest at the
# start of a hard fight. Rooms in which a fight is hard enough to spend a potion on:
_HARD_ROOMS = frozenset({"elite", "boss"})
_BLOCK_POTION_LOSS_FRACTION = 0.25  # use block when the plan still loses this share of current HP
_LOW_HP_POTION_FRACTION = 0.3  # ... or any loss at all at or under this share of max HP
_MAX_CANDIDATES = 12  # a hand holds at most 10; 2**12 subsets stays cheap
_TIE = 1e-9
_NEEDS_ENEMY = "AnyEnemy"
_RANDOM_TARGET = "RandomEnemy"


@dataclass(frozen=True)
class PlannedPlay:
    """One planned card play: the card and the enemy ``entity_id`` it targets, if it needs one."""

    card: Card
    target: str | None = None


@dataclass
class _Candidate:
    """A playable hand card with what it costs and does this turn."""

    card: Card
    effect: CardEffect
    cost: int
    hits: int  # hits of its damage: the printed hits, times X for an X-cost card


@dataclass
class _Foe:
    """One living enemy as the one-turn simulation sees it."""

    entity_id: str
    hp: int
    block: int
    incoming: int
    vulnerable: bool
    weak: bool
    new_vulnerable: bool = False
    new_weak: bool = False
    thorns: int = 0  # ThornsPower: each powered-attack hit on this enemy hurts the attacker
    skittish: int = 0  # SkittishPower: block it gains once per turn after a card hurts it
    skittish_used: bool = False


class HeuristicAgent:
    """Plays combat by one-turn planning and other screens by rule; ``RandomAgent`` fills gaps."""

    def __init__(self, seed: int, out_of_combat: bool = True):
        """Create an agent whose tie-breaks and fallback choices are determined by ``seed``.

        With ``out_of_combat=False`` every screen but combat goes to ``RandomAgent``, which is
        exactly the agent step 3.1 measured.
        """
        self._rng = random.Random(seed)
        self._fallback = RandomAgent(seed)
        self._deck = DeckTracker()
        self._rules = OutOfCombat(seed, self._deck) if out_of_combat else None
        self._selection = SelectionDriver()
        self._fight: tuple[int, int] | None = None
        # Potions already tried in this fight. A potion the game refuses or ignores is still in
        # the belt on the next decision; without this the agent would retry it until the runner
        # gave up on the run as stuck.
        self._tried: set[tuple[int, str]] = set()

    def choose(self, state: GameState, actions: list[Action]) -> Action:
        """Pick one of ``actions`` (never empty).

        A potion or the plan's next card in combat, the screen's rule elsewhere, and a random
        action where the rules have none.
        """
        action = self._pick(state, actions)
        if self._rules is not None:
            self._deck.observe(state, action)
        return action

    def _pick(self, state: GameState, actions: list[Action]) -> Action:
        """The choice itself, before the deck tracker sees it."""
        if self._rules is not None and not isinstance(state, CombatState):
            action = self._rule_choice(state, actions)
            if action is not None:
                return action
        if isinstance(state, CombatState) and state.battle is not None and state.player is not None:
            plan, lost = _plan(state, self._rng)
            potion = self._potion(state, actions, lost)
            if potion is not None:
                return potion
            if plan:
                action = _action_for(plan[0], actions)
                if action is not None:
                    return action
            end_turn = next((a for a in actions if isinstance(a, EndTurn)), None)
            if end_turn is not None:
                return end_turn
        return self._fallback.choose(state, actions)

    def _rule_choice(self, state: GameState, actions: list[Action]) -> Action | None:
        """The rules' answer for a screen outside combat, or ``None`` to fall back to random.

        Card-selection screens (including a hand-select prompt in a fight) go through the
        ``SelectionDriver``, which only needs the rules to say which card is best.
        """
        assert self._rules is not None
        if not is_selection(actions):
            self._selection.reset()
            return self._rules.choose(state, actions)
        picker = self._rules.picker(state)
        return self._selection.choose(state, actions, picker) if picker else None

    def _potion(self, state: CombatState, actions: list[Action], lost: int) -> UsePotion | None:
        """A ``UsePotion`` action if a potion is worth using now, else ``None``.

        ``lost`` is the HP the best card plan still leaves unblocked. Block and healing potions
        are for turns that still hurt; every other potion is used in round 1 of an elite or boss
        fight. Discarding a potion is never worth it in combat, so it is never offered here.
        """
        player, battle = state.player, state.battle
        assert player is not None and battle is not None
        fight = (state.run.act, state.run.floor) if state.run else None
        if fight != self._fight:
            self._fight, self._tried = fight, set()
        offered = [a for a in actions if isinstance(a, UsePotion)]
        for potion in sorted(player.potions, key=lambda p: p.slot):
            if (potion.slot, potion.id) in self._tried:
                continue
            uses = [a for a in offered if a.slot == potion.slot]
            if not uses or not _wants_potion(potion, state, lost):
                continue
            self._tried.add((potion.slot, potion.id))
            hp = {e.entity_id: e.hp for e in battle.enemies}
            return max(uses, key=lambda a: hp.get(a.target or "", 0))
        return None


def plan_turn(state: CombatState, rng: random.Random | None = None) -> list[PlannedPlay]:
    """The best ordered list of card plays for the rest of this turn (empty: end the turn).

    See ``_plan`` for how the plan is chosen.
    """
    return _plan(state, rng)[0]


def _plan(state: CombatState, rng: random.Random | None) -> tuple[list[PlannedPlay], int]:
    """The best plan for the turn and the HP it still leaves unblocked.

    The cards in the plan are ordered energy and draws, block, Strength, Vulnerable and Weak,
    then damage (see ``_order``): block already in place absorbs Thorns damage from the attacks
    and is not lost if the plan changes after a draw. A plan is only chosen over doing
    nothing if it scores strictly higher; among equal plans the shorter wins, and ``rng`` picks
    between equals of the same length (the first, with no ``rng``).
    """
    battle, player = state.battle, state.player
    if battle is None or player is None:
        return [], 0
    candidates = _candidates(state)
    foes = [_foe(e) for e in battle.enemies if e.hp > 0]
    round_no = battle.round or 1
    energy = player.energy or 0
    best_score, _, best_lost = _evaluate([], state, foes, round_no)
    best: list[tuple[list[PlannedPlay], int]] = [([], best_lost)]
    for size in range(1, len(candidates) + 1):
        for subset in itertools.combinations(candidates, size):
            if sum(c.cost for c in subset) > energy + sum(c.effect.energy_gain for c in subset):
                continue
            ordered = sorted(subset, key=_order)
            score, plays, lost = _evaluate(ordered, state, foes, round_no)
            if score > best_score + _TIE:
                best_score, best = score, [(plays, lost)]
            elif abs(score - best_score) <= _TIE and len(plays) == len(best[0][0]):
                best.append((plays, lost))
    return best[0] if rng is None else rng.choice(best)


def _candidates(state: CombatState) -> list[_Candidate]:
    """The hand cards the game lets us play and we can afford, with their cost and hit count."""
    player = state.player
    assert player is not None
    energy = player.energy or 0
    found: list[_Candidate] = []
    for card in player.hand:
        if card.can_play is False or card.index is None:
            continue
        effect = card_effect(card)
        if card.is_x_cost:
            if energy > 0:
                found.append(_Candidate(card, effect, energy, effect.hits * energy))
            continue
        cost = card.energy_cost
        if cost is not None and cost <= energy + effect.energy_gain:
            found.append(_Candidate(card, effect, cost, effect.hits))
    return found[:_MAX_CANDIDATES]


def _order(candidate: _Candidate) -> int:
    """Play order group: draws and energy, block, Strength, Vulnerable and Weak, then damage.

    Draws and energy go first because the cards they bring change the plan. Block goes before
    everything that can cost HP or be cut short, including Bash (an attack that also applies
    Vulnerable), whose Thorns damage block then absorbs. Strength and Vulnerable still go before
    the attacks they boost.
    """
    effect = candidate.effect
    if effect.energy_gain or effect.draws:
        return 0
    if effect.block:
        return 1
    if effect.strength:
        return 2
    if effect.vulnerable or effect.weak:
        return 3
    if effect.damage:
        return 4
    return 5


def _foe(enemy: Enemy) -> _Foe:
    """Snapshot an enemy for the simulation."""
    powers = {p.id: p.amount for p in enemy.status}
    skittish = powers.get("SKITTISH_POWER", 0)
    return _Foe(
        entity_id=enemy.entity_id,
        hp=enemy.hp,
        block=enemy.block,
        incoming=incoming_damage(enemy),
        vulnerable=powers.get("VULNERABLE_POWER", 0) > 0,
        weak=powers.get("WEAK_POWER", 0) > 0,
        thorns=powers.get("THORNS_POWER", 0),
        skittish=skittish,
        # Whether Skittish already fired this turn is hidden (SkittishPower keeps it in internal
        # data). Block at least as big as its amount is read as "it has", so a re-plan after the
        # first hit does not count the same block twice.
        skittish_used=skittish > 0 and enemy.block >= skittish,
    )


def _evaluate(
    ordered: list[_Candidate], state: CombatState, foes: list[_Foe], round_no: int
) -> tuple[float, list[PlannedPlay], int]:
    """Play ``ordered`` on a copy of the fight: the plan's score, its plays and the HP it loses."""
    player = state.player
    assert player is not None
    sim = [_Foe(**foe.__dict__) for foe in foes]
    plays: list[PlannedPlay] = []
    value = 0.0
    strength = kills = immediate_loss = 0
    block = player.block  # running total: Thorns damage lands on it before the enemies' turn does
    for candidate in ordered:
        effect = candidate.effect
        alive = [f for f in sim if f.hp > 0]
        target: _Foe | None = None
        if candidate.card.target_type == _NEEDS_ENEMY and alive:
            target = _pick_target(alive, candidate, strength)
        plays.append(PlannedPlay(candidate.card, target.entity_id if target else None))
        if effect.damage:
            for foe in _damaged(alive, candidate, target):
                before = foe.hp
                removed, hits_made = _hit(foe, effect.damage + strength, candidate.hits)
                value += removed
                kills += 1 if before > 0 and foe.hp <= 0 else 0
                # ThornsPower.BeforeDamageReceived: every powered-attack hit damages the attacker
                # with ValueProp.Unpowered, which is blockable (only Unblockable is not).
                thorns = foe.thorns * hits_made
                absorbed = min(block, thorns)
                block -= absorbed
                immediate_loss += thorns - absorbed
        for foe in alive if effect.aoe else ([target] if target else []):
            if effect.vulnerable and not foe.vulnerable:
                foe.new_vulnerable = foe.vulnerable = True  # later attacks in the plan hit harder
            if effect.weak and not foe.weak:
                foe.new_weak = True
        strength += effect.strength
        value += _STRENGTH_VALUE * effect.strength
        block += effect.block
        immediate_loss += effect.hp_loss
        value += _DRAW_VALUE * effect.draws + _ENERGY_VALUE * effect.energy_gain
        if not effect.known:
            value += _unreadable_value(candidate.card, round_no)
    value += _KILL_BONUS * kills
    survivors = [f for f in sim if f.hp > 0]
    value += _VULNERABLE_VALUE * sum(f.new_vulnerable for f in survivors)
    incoming = sum(
        int(f.incoming * _WEAK_MULTIPLIER) if f.new_weak else f.incoming for f in survivors
    )
    lost = max(0, incoming - block) + immediate_loss
    after = player.hp - lost
    if after <= 0:
        value -= _DEATH_PENALTY + lost
    else:
        low = after <= _LOW_HP_FRACTION * player.max_hp
        value -= (_LOW_HP_LOSS_WEIGHT if low else _HP_LOSS_WEIGHT) * lost
    return value, plays, lost


def _damaged(alive: list[_Foe], candidate: _Candidate, target: _Foe | None) -> list[_Foe]:
    """The enemies a damaging card hits: all of them, its chosen target, or one random enemy.

    A random-target card has no target to name, so it is scored against the sturdiest enemy:
    that never plans on a kill the dice may not give.
    """
    if candidate.effect.aoe:
        return alive
    if target is not None:
        return [target]
    if candidate.card.target_type == _RANDOM_TARGET and alive:
        return [max(alive, key=lambda f: f.hp + f.block)]
    return []


def _hit(foe: _Foe, damage: int, hits: int) -> tuple[float, int]:
    """Hit ``foe`` up to ``hits`` times for ``damage``: the HP removed and the hits landed.

    Block does not count as damage dealt. After the whole card, a Skittish enemy that lost HP
    gains its block once per turn (SkittishPower.AfterAttack: only when the card dealt unblocked
    damage, and only after all of the card's hits), which later cards must break through.
    """
    removed = made = 0
    for _ in range(hits):
        if foe.hp <= 0:
            break
        per_hit = int(damage * _VULNERABLE_MULTIPLIER) if foe.vulnerable else damage
        absorbed = min(foe.block, per_hit)
        foe.block -= absorbed
        dealt = min(foe.hp, per_hit - absorbed)
        foe.hp -= dealt
        removed += dealt
        made += 1
    if foe.skittish and not foe.skittish_used and removed > 0 and foe.hp > 0:
        foe.skittish_used = True
        foe.block += foe.skittish
    return float(removed), made


def _pick_target(alive: list[_Foe], candidate: _Candidate, strength: int) -> _Foe:
    """The enemy a single-target card should hit: one it can kill, else the weakest.

    A killable enemy that hits hardest goes first, since its death also removes its damage from
    what must be blocked. A card that only applies Weak goes to the hardest hitter.
    """
    effect = candidate.effect
    if not effect.damage and effect.weak and not effect.vulnerable:
        return max(alive, key=lambda f: (f.incoming, -f.hp))
    per_hit = effect.damage + strength

    def key(foe: _Foe) -> tuple[int, int, int, str]:
        dealt = int(per_hit * _VULNERABLE_MULTIPLIER) if foe.vulnerable else per_hit
        kills = effect.damage > 0 and dealt * candidate.hits >= foe.hp + foe.block
        return (0 if kills else 1, -foe.incoming if kills else 0, foe.hp + foe.block, foe.entity_id)

    return min(alive, key=key)


def _unreadable_value(card: Card, round_no: int) -> float:
    """What to give a card whose text we could not read, by type: powers early, junk never."""
    if card.type == "Power":
        return max(2.0, 8.0 - 2.0 * (round_no - 1))
    if card.type in ("Attack", "Skill"):
        return _UNKNOWN_CARD_VALUE
    return _NEVER


def _wants_potion(potion: Potion, state: CombatState, lost: int) -> bool:
    """Whether ``potion`` should be used now, given the HP ``lost`` the card plan leaves.

    Block potions: when the plan still loses a quarter of current HP, or anything at all while at
    or under 30% of max HP (which also covers a lethal turn). Healing: when the turn would leave
    us at or under 30% of max HP. Everything else, including potions we cannot read: round 1 of an
    elite or boss fight, where a potion changes the outcome most.
    """
    player, battle = state.player, state.battle
    assert player is not None and battle is not None
    effect = describe_effect(potion.description, potion.target_type)
    low = player.hp <= _LOW_HP_POTION_FRACTION * player.max_hp
    if effect.heals:
        return player.hp - lost <= _LOW_HP_POTION_FRACTION * player.max_hp
    if effect.block:
        return lost >= _BLOCK_POTION_LOSS_FRACTION * player.hp or (lost > 0 and low)
    return state.state_type in _HARD_ROOMS and (battle.round or 1) == 1


def _action_for(play: PlannedPlay, actions: list[Action]) -> Action | None:
    """The legal ``PlayCard`` for a planned play, or ``None`` if the game does not offer it."""
    wanted = PlayCard(card_index=play.card.index or 0, target=play.target)
    return wanted if wanted in actions else None
