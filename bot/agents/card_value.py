"""How good a card is, in points, from its rules text and the deck it would join (step 3.2).

Sits in the agent layer, under ``bot.agents.choices``: card rewards and shops ask ``card_value``
and ``reward_threshold``, upgrade and remove screens ask ``upgrade_priority`` and
``removal_priority``. A card is scored from its text (``bot.agents.combat_text.describe_effect``),
never from its id, so a patch that buffs a card changes its score with no code change and a new
card needs none. The numbers are rough on purpose: a learned value model replaces this in
Phase 6 (CLAUDE.md, "Patch resilience").

A card scores the sum of what its text does (damage, block, Vulnerable, draw ...) divided by a
cost factor, so a 0-cost card is not penalised and a 3-cost card must earn its energy. A starter
Strike scores 6 and a Defend 4.5, so a card is worth taking when it beats them. Text we cannot
read (most Powers) gets a flat value by type, with ``_OVERRIDES`` for the few cards whose effect
the text parser misses and whose value is clear from the description alone.
"""

from __future__ import annotations

import re

from bot.agents.deck import DeckCard, DeckProfile

# ``describe_effect`` only reads "Apply N Vulnerable" at the start of a sentence, but cards also
# say "Deal 4 damage and apply 1 Vulnerable to ALL enemies." Combat planning keeps that reader
# unchanged (the 3.1 comparison measured it); card scoring reads the lowercase form as well.
_APPLY = re.compile(r"\b[Aa]pply (\d+) (Vulnerable|Weak)")

_DAMAGE = 1.0  # per point of damage, times hits
_AOE_MULTIPLIER = 1.6  # damage to all enemies: about 1.6 enemies hit on average
_BLOCK = 0.9  # per point of block: a point blocked is a point not lost, but block does not carry
_VULNERABLE = 3.0  # per stack
_WEAK = 2.5  # per stack
_STRENGTH = 4.0  # per point: it lasts for the rest of the fight
_DRAW = 3.0  # per card
_ENERGY = 4.0  # per energy gained
_HP_LOSS = -1.0  # per HP the card costs
_X_COST_ENERGY = 2  # an X-cost card is scored as if played with this much energy
_UNREADABLE = {"Power": 7.5, "Attack": 3.0, "Skill": 3.0}  # flat value for text we cannot read
_DEFAULT_UNREADABLE = 2.0
_JUNK = -30.0  # a curse or status: never take, always remove first
_RARITY_BONUS = {"Uncommon": 1.0, "Rare": 2.0}
# Cards whose text the parser reads wrongly. Keyed by name without the upgrade mark.
_OVERRIDES = {
    "Demon Form": 14.0,  # "At the start of your turn, gain N Strength": lowercase, so unread
    "Tank": -5.0,  # "Take N% more damage from enemies": a drawback the parser does not see
}

# Take a reward card only if it scores at least this. A starter Strike scores 6, so the base is
# above it; every card past 12 raises the bar, because a thicker deck draws its best cards less.
_TAKE_BASE = 7.0
_TAKE_PER_CARD = 0.25
_DECK_SIZE_FREE = 12

_BASH_BONUS = 4.0  # Bash is the one starter worth upgrading first: Vulnerable is its point
_BASIC_STRIKE_PENALTY = 2.0  # upgrading a Strike adds 3 damage; almost anything else adds more


def card_value(card: DeckCard, profile: DeckProfile | None = None) -> float:
    """The points ``card`` is worth, for ``profile``'s deck if given (needs that deck's gaps).

    With a known deck, a card that fills a gap scores higher (block in an attack-heavy deck, the
    first area attack) and one that adds to a surplus lower. Curses and statuses score ``_JUNK``.
    """
    if card.is_junk:
        return _JUNK
    override = _OVERRIDES.get(card.base_name)
    if override is not None:
        return override
    effect = card.effect
    if effect.known:
        damage = effect.damage * effect.hits * (_AOE_MULTIPLIER if effect.aoe else 1.0)
        x = _X_COST_ENERGY if card.cost.strip().upper() == "X" else 1
        vulnerable, weak = _statuses(card)
        raw = (
            damage * _DAMAGE * x
            + effect.block * _BLOCK
            + vulnerable * _VULNERABLE
            + weak * _WEAK
            + effect.strength * _STRENGTH
            + effect.draws * _DRAW
            + effect.energy_gain * _ENERGY
            + effect.hp_loss * _HP_LOSS
        )
        value = raw / (0.7 + 0.3 * _cost(card))
    else:
        value = _UNREADABLE.get(card.type or "", _DEFAULT_UNREADABLE)
    value += _RARITY_BONUS.get(card.rarity or "", 0.0)
    if profile is not None and profile.known:
        value += _fit(card, profile)
    return value


def reward_threshold(deck_size: int) -> float:
    """The score a reward card needs to be worth taking into a deck of ``deck_size`` cards."""
    return _TAKE_BASE + _TAKE_PER_CARD * max(0, deck_size - _DECK_SIZE_FREE)


def upgrade_priority(card: DeckCard) -> float:
    """How much an upgrade is worth on ``card`` (higher first); an upgraded or junk card, none."""
    if card.upgraded or card.is_junk:
        return -100.0
    priority = card_value(card)
    if card.base_name == "Bash":
        priority += _BASH_BONUS
    if card.is_basic and card.base_name == "Strike":
        priority -= _BASIC_STRIKE_PENALTY
    return priority


def removal_priority(card: DeckCard) -> float:
    """How much we want ``card`` gone from the deck (higher first): junk, Strikes, Defends, rest.

    Also the order for exhausting or discarding a card from the hand.
    """
    if card.is_junk:
        return 100.0
    if card.is_basic:
        return 60.0 if card.base_name == "Strike" else 50.0
    return -card_value(card)


def _cost(card: DeckCard) -> int:
    """The energy cost as a number: X-cost counts as ``_X_COST_ENERGY``, unknown as 1."""
    text = card.cost.strip().upper()
    if text == "X":
        return _X_COST_ENERGY
    try:
        return int(text)
    except ValueError:
        return 1


def _statuses(card: DeckCard) -> tuple[int, int]:
    """The Vulnerable and Weak stacks the card applies, in either spelling of "apply"."""
    effect = card.effect
    vulnerable, weak = effect.vulnerable, effect.weak
    if not (vulnerable or weak):
        for amount, name in _APPLY.findall(card.description):
            if name == "Vulnerable":
                vulnerable += int(amount)
            else:
                weak += int(amount)
    return vulnerable, weak


def _fit(card: DeckCard, profile: DeckProfile) -> float:
    """What the deck's gaps and surpluses add to or take from ``card``'s score."""
    effect, size = card.effect, max(profile.size, 1)
    bonus = 0.0
    if effect.block:
        bonus += 2.0 if profile.blockers < 0.25 * size else 0.0
        bonus -= 1.5 if profile.blockers >= 0.45 * size else 0.0
    if effect.damage:
        bonus += 1.5 if profile.attacks < 0.3 * size else 0.0
        bonus -= 1.5 if profile.attacks >= 0.55 * size else 0.0
    if effect.damage and effect.aoe:
        bonus += 2.0 if profile.aoe == 0 else 0.0
        bonus -= 1.5 if profile.aoe >= 2 else 0.0
    if (effect.strength or _statuses(card)[0]) and profile.attacks >= 4:
        bonus += 1.0
    if (effect.draws or effect.energy_gain) and profile.draw == 0:
        bonus += 1.0
    return bonus
