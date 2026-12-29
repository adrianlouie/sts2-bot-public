"""The agent's own view of its deck, since the bridge does not report it outside combat (step 3.2).

Sits in the agent layer, beside the policy that reads it (``bot.agents.card_value``, ``choices``).
On the map, reward, shop and rest screens ``Player`` carries no deck (STS2MCP ``BuildPlayerState``
only serializes the piles during a fight), and in combat the piles list cards by name and rules
text with no id (``PileCard``). So the deck is rebuilt from what the bridge does show:

- at the start of every fight, hand + draw + discard + exhaust is the whole deck (generated
  cards appear only mid-fight, so round-1 piles are clean);
- a deck-wide ``card_select`` (remove, transform) lists every card in full;
- in between, a card taken from a reward or bought in a shop is added at once.

Anything else that changes the deck (an upgrade, an event, a transform) shows up at the next
fight. That staleness is accepted: this is a heuristic that Phase 6's learned model replaces.
Before the first fight the deck is unknown and the profile is the Ironclad starter deck's size.
"""

from __future__ import annotations

from dataclasses import dataclass

from bot.agents.combat_text import CardEffect, describe_effect
from bot.bridge.actions import Action, SelectCardReward, ShopPurchase
from bot.bridge.state import (
    Card,
    CardRewardState,
    CardSelectState,
    CombatState,
    GameState,
    PileCard,
    ShopItem,
    ShopState,
)

STARTER_DECK_SIZE = 10  # Ironclad: five Strikes, four Defends and Bash
_BASIC_NAMES = frozenset({"Strike", "Defend"})
_FULL_DECK_SCREENS = frozenset({"select", "transform"})  # list every card, not just upgradable


@dataclass(frozen=True)
class DeckCard:
    """One card of the deck as the agent knows it.

    ``type`` and ``rarity`` are ``None`` for a card seen only in a pile, which carries neither.
    """

    name: str
    description: str
    cost: str
    upgraded: bool
    type: str | None = None
    rarity: str | None = None

    @property
    def base_name(self) -> str:
        """The name without the upgrade mark ("Strike+" is "Strike")."""
        return self.name.removesuffix("+")

    @property
    def effect(self) -> CardEffect:
        """What the rules text says the card does (``bot.agents.combat_text``)."""
        return describe_effect(self.description)

    @property
    def is_basic(self) -> bool:
        """A starter Strike or Defend."""
        return self.base_name in _BASIC_NAMES and self.rarity in (None, "Basic")

    @property
    def is_junk(self) -> bool:
        """A curse, status or other card that cannot be played (its text says Unplayable)."""
        return self.type in ("Curse", "Status") or "Unplayable" in self.description

    @classmethod
    def from_card(cls, card: Card) -> DeckCard:
        """From a full card (hand, reward, select screen)."""
        return cls(
            name=card.name or card.id,
            description=card.description or "",
            cost=card.cost,
            upgraded=card.is_upgraded,
            type=card.type,
            rarity=card.rarity,
        )

    @classmethod
    def from_shop_item(cls, item: ShopItem) -> DeckCard:
        """From a shop card slot (``item.category == "card"``)."""
        name = item.card_name or item.card_id or ""
        return cls(
            name=name,
            description=item.card_description or "",
            cost=item.card_cost or "",
            upgraded=name.endswith("+"),
            type=item.card_type,
            rarity=item.card_rarity,
        )

    @classmethod
    def from_pile(cls, card: PileCard) -> DeckCard:
        """From a pile entry: the name's trailing "+" is the only upgrade signal."""
        name = card.name or ""
        return cls(name, card.description or "", card.cost, name.endswith("+"))


@dataclass(frozen=True)
class DeckProfile:
    """Counts the card-value rules ask about. All zero for an unknown deck."""

    known: bool  # False before the first fight: every count below is then 0
    size: int
    attacks: int  # cards that deal damage
    blockers: int  # cards that give block
    aoe: int  # damage to all enemies
    draw: int  # cards that draw or give energy
    scaling: int  # Strength or Vulnerable sources
    basics: int  # starter Strikes and Defends
    junk: int  # unplayable curses and statuses


class DeckTracker:
    """Rebuilds the deck from the states the agent sees; see the module docstring."""

    def __init__(self) -> None:
        """Start with an unknown deck."""
        self._cards: list[DeckCard] = []
        self._fight: tuple[int, int] | None = None
        self.known = False

    @property
    def cards(self) -> list[DeckCard]:
        """The deck as last seen, plus cards added since."""
        return list(self._cards)

    @property
    def size(self) -> int:
        """Cards in the deck, or the starter deck's size before the first fight."""
        return len(self._cards) if self.known else STARTER_DECK_SIZE

    def profile(self) -> DeckProfile:
        """The counts of what the deck does (all zero but ``size`` before the first fight)."""
        attacks = blockers = aoe = draw = scaling = basics = junk = 0
        for card in self._cards if self.known else []:
            effect = card.effect
            attacks += effect.damage > 0
            blockers += effect.block > 0
            aoe += effect.damage > 0 and effect.aoe
            draw += effect.draws > 0 or effect.energy_gain > 0
            scaling += effect.strength > 0 or effect.vulnerable > 0
            basics += card.is_basic
            junk += card.is_junk
        return DeckProfile(
            self.known, self.size, attacks, blockers, aoe, draw, scaling, basics, junk
        )

    def observe(self, state: GameState, action: Action | None = None) -> None:
        """Update from ``state``, and from ``action``, the one the agent is about to take on it."""
        if isinstance(state, CombatState) and state.player is not None:
            self._observe_fight(state)
        elif isinstance(state, CardSelectState) and state.card_select is not None:
            screen = state.card_select
            if screen.screen_type in _FULL_DECK_SCREENS and screen.cards:
                self._cards = [DeckCard.from_card(c) for c in screen.cards]
                self.known = True
        if isinstance(state, CardRewardState) and isinstance(action, SelectCardReward):
            cards = state.card_reward.cards if state.card_reward else []
            if 0 <= action.card_index < len(cards):
                self._add(DeckCard.from_card(cards[action.card_index]))
        elif isinstance(state, ShopState) and isinstance(action, ShopPurchase) and state.shop:
            item = next((i for i in state.shop.items if i.index == action.index), None)
            if item is not None and item.category == "card" and item.card_name:
                self._add(DeckCard.from_shop_item(item))

    def _observe_fight(self, state: CombatState) -> None:
        """Rebuild the deck from the piles once per fight, at its first state."""
        player = state.player
        assert player is not None
        fight = (state.run.act, state.run.floor) if state.run else None
        if fight is not None and fight == self._fight:
            return
        self._fight = fight
        cards = [DeckCard.from_card(c) for c in player.hand]
        for pile in (player.draw_pile, player.discard_pile, player.exhaust_pile):
            cards += [DeckCard.from_pile(c) for c in pile]
        if cards:
            self._cards, self.known = cards, True

    def _add(self, card: DeckCard) -> None:
        """Add a card gained between refreshes.

        Before the first fight the deck is unknown and that fight's piles will include the card
        anyway, so it is not added then.
        """
        if self.known:
            self._cards.append(card)
