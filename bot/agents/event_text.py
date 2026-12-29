"""Score an event option from its rules text (step 3.2).

Sits under ``bot.agents.choices``: an event offers a few options, each with a one-line
description ("Gain 65 Gold. Lose 8 HP."), and this turns that line into points. It reads the
effects the logs of step 3.1 showed (gold, HP, Max HP, healing, relics, removing and upgrading
cards, curses, fights) and nothing else: text it does not recognise scores 0, so a new event is
never an error, only a coin toss between the options we cannot read. Keeping to text means a
patch that changes an event's numbers needs no code change.

The weights are in the same rough "points" as ``bot.agents.card_value``: a removed Strike is worth
about 6, a relic about 6, 25 gold about 1, and an HP point costs more the lower HP already is.
"""

from __future__ import annotations

import re

_GOLD_GAIN = re.compile(r"Gain (\d+) Gold", re.IGNORECASE)
_GOLD_LOSS = re.compile(r"(?:Lose|Pay) (\d+) Gold", re.IGNORECASE)
_GOLD_ALL = re.compile(r"Lose (?:ALL|all) (?:of your )?Gold", re.IGNORECASE)
_MAX_HP_GAIN = re.compile(r"(?:Gain (\d+) Max HP|Raise your Max HP by (\d+))", re.IGNORECASE)
_MAX_HP_LOSS = re.compile(r"Lose (\d+) Max HP", re.IGNORECASE)
_HEAL = re.compile(r"Heal (\d+) HP", re.IGNORECASE)
_HEAL_FULL = re.compile(r"Heal to full", re.IGNORECASE)
_HP_LOSS = re.compile(r"(?:Lose (\d+) HP|Take (\d+) damage)", re.IGNORECASE)
_RELIC = re.compile(r"\b(?:(\d+) random |a random |random )?Relics?\b", re.IGNORECASE)
_REMOVE = re.compile(r"Remove (\d+|a|1) cards?", re.IGNORECASE)
_UPGRADE = re.compile(r"Upgrade (\d+|a|an|1 of your) (?:random )?(?:Strikes?|cards?)", re.I)
_UPGRADE_ALL = re.compile(r"Upgrade ALL", re.IGNORECASE)
_TRANSFORM = re.compile(r"Transform (\d+|a|1)(?: of your)? (?:cards?|Strikes?)", re.IGNORECASE)
_CARDS = re.compile(r"(?:Choose \d+ of \d+|card reward|Rare card|Colorless)", re.IGNORECASE)
_POTION = re.compile(r"(?:Procure|Obtain) (?:\d+|a|an)?\s*(?:random )?(?:Common )?Potions?", re.I)
_CURSE = re.compile(
    r"(?:Add|Receive) (?:\d+ |a |an )?(?:random )?"
    r"(?:Injury|Clumsy|Guilty|Regret|Doubt|Shame|Writhe|Decay|Parasite|Normality|Pain|Greed|"
    r"Poor Sleep|Curse)",
    re.IGNORECASE,
)
_FIGHT = re.compile(r"\bFight\b", re.IGNORECASE)

_GOLD_PER_POINT = 25.0
_GOLD_CAP = 250  # more gold than this in one go is not worth proportionally more
_MAX_HP_GAIN_VALUE = 0.8
_MAX_HP_LOSS_COST = 1.0
_HEAL_VALUE = 0.25  # per HP healed that was actually missing
_HP_COST_BASE = 0.5  # per HP lost when healthy ...
_HP_COST_MISSING = 1.0  # ... plus this times the share of max HP already missing
_NEAR_DEATH_FRACTION = 0.25
_NEAR_DEATH_PENALTY = 5.0
_DEATH = -100.0
_RELIC_VALUE = 6.0
_REMOVE_VALUE = 6.0
_REMOVE_CAP = 2  # "Remove 5 cards" comes with a catch we cannot read: count two
_UPGRADE_VALUE = 3.0
_UPGRADE_ALL_VALUE = 10.0
_TRANSFORM_VALUE = 2.0
_CARDS_VALUE = 4.0
_POTION_VALUE = 2.0
_CURSE_COST = 4.0
_FIGHT_COST_HEALTHY = 1.5
_FIGHT_COST_HURT = 5.0
_HURT_FRACTION = 0.6
_NAMED_RELIC_VALUE = 3.0  # an option that is a relic (Neow's) whose text we could not read


def option_value(text: str, hp: int, max_hp: int, gold: int, has_relic: bool = False) -> float:
    """The points an event option with description ``text`` is worth to a player in this state.

    ``has_relic`` is true when the bridge lists a relic on the option (``relic_name``); a relic
    whose effect the text does not describe still counts for a little.
    """
    max_hp = max(max_hp, 1)
    share = hp / max_hp
    value = 0.0
    for match in _GOLD_GAIN.finditer(text):
        value += min(int(match.group(1)), _GOLD_CAP) / _GOLD_PER_POINT
    for match in _GOLD_LOSS.finditer(text):
        value -= int(match.group(1)) / _GOLD_PER_POINT
    if _GOLD_ALL.search(text):
        value -= gold / _GOLD_PER_POINT
    for match in _MAX_HP_GAIN.finditer(text):
        value += _MAX_HP_GAIN_VALUE * int(match.group(1) or match.group(2))
    for match in _MAX_HP_LOSS.finditer(text):
        value -= _MAX_HP_LOSS_COST * int(match.group(1))
    missing = max_hp - hp
    for match in _HEAL.finditer(text):
        value += _HEAL_VALUE * min(int(match.group(1)), missing)
    if _HEAL_FULL.search(text):
        value += _HEAL_VALUE * missing
    for match in _HP_LOSS.finditer(text):
        value += _hp_cost(int(match.group(1) or match.group(2)), hp, max_hp)
    relic = _RELIC.search(text)
    if relic:
        count = int(relic.group(1)) if relic.group(1) else 2 if text.count("Relics") else 1
        value += _RELIC_VALUE * count
    elif has_relic:
        value += _NAMED_RELIC_VALUE
    for match in _REMOVE.finditer(text):
        count = int(match.group(1)) if match.group(1).isdigit() else 1
        value += _REMOVE_VALUE * min(count, _REMOVE_CAP)
    if _UPGRADE_ALL.search(text):
        value += _UPGRADE_ALL_VALUE
    else:
        for match in _UPGRADE.finditer(text):
            value += _UPGRADE_VALUE * (int(match.group(1)) if match.group(1).isdigit() else 1)
    for match in _TRANSFORM.finditer(text):
        value += _TRANSFORM_VALUE * (int(match.group(1)) if match.group(1).isdigit() else 1)
    if _CARDS.search(text):
        value += _CARDS_VALUE
    value += _POTION_VALUE * len(_POTION.findall(text))
    value -= _CURSE_COST * len(_CURSE.findall(text))
    if _FIGHT.search(text):
        value -= _FIGHT_COST_HEALTHY if share >= _HURT_FRACTION else _FIGHT_COST_HURT
    return value


def _hp_cost(lost: int, hp: int, max_hp: int) -> float:
    """Minus the points of losing ``lost`` HP at ``hp``: worse the lower HP is; a death is out."""
    if lost >= hp:
        return _DEATH
    share = hp / max_hp
    cost = lost * (_HP_COST_BASE + _HP_COST_MISSING * (1.0 - share))
    if (hp - lost) < _NEAR_DEATH_FRACTION * max_hp:
        cost += _NEAR_DEATH_PENALTY
    return -cost
