"""Read what a card, a potion or an enemy intent does from the text the bridge reports.

Sits between the typed state and the combat heuristic (data flow: state -> ``combat_text`` ->
``HeuristicAgent`` -> action). The bridge sends each card's rules text with the live numbers
already worked in (Strength, Weak and Frail show in "Deal 4 damage."; recorded in the v0.111.1
Ironclad logs), so reading the text gives what the card does *now* with no modifier arithmetic of
our own. It does not include the target's Vulnerable, which depends on who is hit.

This is the baseline's stand-in for structured card data: it is tied to the English text and is
replaced by the simulator's data-driven effects in Phase 4. Text it cannot read gives an effect with
``known=False``, never an error, so a new card or a patch cannot crash the agent.
"""

from __future__ import annotations

import re
from dataclasses import dataclass

from bot.bridge.state import Card, Enemy

_DEAL = re.compile(r"\bDeal (\d+) damage")
_HITS_TIMES = re.compile(r"\s+(\d+) times")
_BLOCK = re.compile(r"\bGain (\d+) Block")
_STATUS = re.compile(r"(\d+) (Vulnerable|Weak)")
_STRENGTH = re.compile(r"\bGain (\d+) Strength")
_HP_LOSS = re.compile(r"\bLose (\d+) HP")
_DRAW = re.compile(r"\bDraw (\d+) cards?")
_HEAL = re.compile(r"\bHeal\b")
_ENERGY = re.compile(r"\bGain((?:\s*\[[^\]]*energy_icon[^\]]*\])+)")
# Attack intents carry their damage in the label: "12", or "3x4" for four hits of 3.
_INTENT_DAMAGE = re.compile(r"^\s*(\d+)\s*(?:x\s*(\d+))?\s*$", re.IGNORECASE)
_DAMAGING_INTENTS = frozenset({"Attack", "DeathBlow"})


@dataclass(frozen=True)
class CardEffect:
    """What one card or potion does, as far as its text says.

    ``damage`` is per hit and ``hits`` the number of hits; ``aoe`` means every enemy takes it.
    ``vulnerable`` and ``weak`` are the stacks applied, ``strength`` the Strength gained (even if
    temporary), ``hp_loss`` what it costs the player, ``draws`` the cards drawn and
    ``energy_gain`` the energy gained at once, ``heals`` whether it restores HP (potions such as
    Blood Potion; the amount is often a percentage, so it is only a flag). ``known`` is False when
    no effect was recognised.
    """

    damage: int = 0
    hits: int = 1
    aoe: bool = False
    block: int = 0
    vulnerable: int = 0
    weak: int = 0
    strength: int = 0
    hp_loss: int = 0
    draws: int = 0
    energy_gain: int = 0
    heals: bool = False
    known: bool = False


def describe_effect(text: str | None, target_type: str | None = None) -> CardEffect:
    """Parse the rules ``text`` of a card or potion into a ``CardEffect``.

    Only the first "Deal N damage" and first "Gain N Block" count: a clause like "Gain another 8
    Block if ..." or "Deals 3 additional damage for each ..." is a conditional bonus we do not
    plan on. ``target_type`` ("AllEnemies") also marks area damage, since the text of some cards
    does not say "ALL enemies".
    """
    text = text or ""
    damage = hits = 0
    deal = _DEAL.search(text)
    if deal:
        damage, hits = int(deal.group(1)), 1
        after = text[deal.end() :]
        if after.startswith(" twice"):
            hits = 2
        elif times := _HITS_TIMES.match(after):
            hits = int(times.group(1))
    vulnerable = weak = 0
    for sentence in re.split(r"(?<=\.)\s+", text):
        if "apply" not in sentence.lower():
            continue
        for amount, name in _STATUS.findall(sentence):
            if name == "Vulnerable":
                vulnerable += int(amount)
            else:
                weak += int(amount)
    effect = CardEffect(
        damage=damage,
        hits=hits or 1,
        aoe=target_type == "AllEnemies" or "ALL enemies" in text,
        block=_first_int(_BLOCK, text),
        vulnerable=vulnerable,
        weak=weak,
        strength=_first_int(_STRENGTH, text),
        hp_loss=_first_int(_HP_LOSS, text),
        draws=_first_int(_DRAW, text),
        energy_gain=_energy_gained(text),
        heals=_HEAL.search(text) is not None,
    )
    known = any(
        (
            effect.damage,
            effect.block,
            effect.vulnerable,
            effect.weak,
            effect.strength,
            effect.hp_loss,
            effect.draws,
            effect.energy_gain,
            effect.heals,
        )
    )
    return CardEffect(**{**effect.__dict__, "known": known})


def card_effect(card: Card) -> CardEffect:
    """The effect of a hand card, from its live description and target type."""
    return describe_effect(card.description, card.target_type)


def incoming_damage(enemy: Enemy) -> int:
    """Damage this enemy will deal to the player next, before the player's block.

    Sums every attack intent (``Attack``, and ``DeathBlow``, which also carries a damage number).
    A label "3x4" is four hits of 3, so 12. Labels are the damage the player will take before
    block: the mod builds them with ``IntentModel.GetIntentLabel``, whose ``AttackIntent.
    GetSingleDamage`` runs ``Hook.ModifyDamage`` with the enemy as dealer and the player as target,
    so they include the enemy's Strength and Weak and the player's Vulnerable (a Calcified
    Cultist's attack also grew by exactly its Strength gain in the v0.111.1 logs). An empty or
    unreadable label counts as 0: the agent then under-blocks rather than crashes.
    """
    total = 0
    for intent in enemy.intents:
        if intent.type not in _DAMAGING_INTENTS:
            continue
        match = _INTENT_DAMAGE.match(intent.label or "")
        if match:
            total += int(match.group(1)) * int(match.group(2) or 1)
    return total


def _first_int(pattern: re.Pattern[str], text: str) -> int:
    """The number captured by the first match of ``pattern``, or 0."""
    match = pattern.search(text)
    return int(match.group(1)) if match else 0


def _energy_gained(text: str) -> int:
    """Energy gained at once: "Gain [E][E]." is 2, but "Gain [E] at the start of ..." is a power."""
    match = _ENERGY.search(text)
    if not match or text[match.end() :].lstrip().lower().startswith("at the start"):
        return 0
    return match.group(1).count("[")
