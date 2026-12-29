"""Out-of-combat choices of the heuristic agent: one small rule per screen (step 3.2).

Sits in the agent layer (state -> legal actions -> ``HeuristicAgent`` -> **``OutOfCombat``** ->
action). Every rule answers one screen (rewards, card reward, map, rest, shop, event, treasure,
card selection) with one of the legal actions, or ``None`` when it has nothing to say (an unknown
screen, an empty list), in which case the agent falls back to ``RandomAgent``. A rule never
returns an action the game did not offer: ``OutOfCombat.choose`` checks that.

The rules are deliberately simple. They exist to get the baseline bot past the first acts so
that its combat can be measured there, and the learned value model of Phase 6 replaces them.
Cards are valued from their text by ``bot.agents.card_value``, against the deck that
``bot.agents.deck`` tracks.
"""

from __future__ import annotations

import random
from collections.abc import Callable

from bot.agents.card_value import (
    card_value,
    removal_priority,
    reward_threshold,
    upgrade_priority,
)
from bot.agents.deck import DeckCard, DeckProfile, DeckTracker
from bot.agents.event_text import option_value
from bot.agents.selection import Picker
from bot.bridge.actions import (
    Action,
    AdvanceDialogue,
    ChooseEventOption,
    ChooseMapNode,
    ChooseRestOption,
    ClaimReward,
    ClaimTreasureRelic,
    CombatSelectCard,
    CrystalSphereProceed,
    Proceed,
    SelectCard,
    SelectCardReward,
    SelectRelic,
    ShopPurchase,
    SkipCardReward,
)
from bot.bridge.state import (
    Card,
    CardRewardState,
    CardSelectState,
    CrystalSphereState,
    EventState,
    GameState,
    HandSelectState,
    MapGraph,
    MapOption,
    MapState,
    Player,
    RelicSelectState,
    RestSiteState,
    RewardsState,
    ShopItem,
    ShopState,
    TreasureState,
)

# The order reward items are claimed in: relics change the run most, a card needs the deck's
# state of mind last, and a type we do not know is claimed after every type we do.
_REWARD_ORDER = {"relic": 0, "gold": 1, "potion": 2, "card": 3}
_UNKNOWN_REWARD = 4


def _order(kind: str) -> int:
    """Where a reward of this ``type`` comes in the claiming order."""
    return _REWARD_ORDER.get(kind, _UNKNOWN_REWARD)


# Map: what stepping on a node is worth, in points, before the route that follows it. HP matters
# most: an elite pays a relic but costs a lot of HP, so it is a good fight only when healthy, and
# a rest site is worth what the missing HP is worth.
_ELITE_HEALTHY = 0.7  # at or above this share of max HP an elite is worth fighting
_ELITE_HURT = 0.5  # below this share, an elite is a coin flip with the run
_ELITE_VALUES = (4.0, -2.0, -10.0)  # healthy, in between, hurt
_REST_BASE = 1.5  # a rest site always allows a Smith
_REST_PER_MISSING_HP_SHARE = 10.0
_NODE_VALUES = {"Monster": 1.0, "Unknown": 1.0, "Treasure": 3.0}
_SHOP_GOLD_VALUE = 100.0  # every this much gold, up to the cap, is one point of shop value
_SHOP_GOLD_CAP = 300

# Rest: heal below this share of max HP, else smith. Just before the boss the bar is higher,
# because the boss fight starts with whatever HP is left and a rest site is the last chance.
_REST_HEAL_BELOW = 0.5
_REST_HEAL_BELOW_BOSS = 0.7
_REST_HEAL = "HEAL"
_REST_SMITH = "SMITH"
# Shop: what we are willing to pay for. The card removal always comes first (thinning Strikes
# is the best use of gold there is), then a relic (we cannot read a relic's worth, and relics are
# rarely bad), then the best card that beats the reward bar by a margin that grows with price,
# then a cheap potion if the belt has room.
_SHOP_CARD_PRICE_MARGIN = 0.02  # extra card score demanded per gold of price
_SHOP_POTION_MAX_PRICE = 60
_FREE_CARD_ENERGY_VALUE = 2.0  # "make free": a card that costs more saves more energy


def _node_value(kind: str, player: Player) -> float:
    """What a node of type ``kind`` is worth to a player in this state."""
    hp_share = player.hp / max(player.max_hp, 1)
    if kind == "Elite":
        healthy, between, hurt = _ELITE_VALUES
        if hp_share >= _ELITE_HEALTHY:
            return healthy
        return between if hp_share >= _ELITE_HURT else hurt
    if kind == "RestSite":
        return _REST_BASE + _REST_PER_MISSING_HP_SHARE * (1.0 - hp_share)
    if kind == "Shop":
        return 1.0 + min(player.gold, _SHOP_GOLD_CAP) / _SHOP_GOLD_VALUE
    return _NODE_VALUES.get(kind, 0.0)


def _route_value(graph: MapGraph, player: Player) -> dict[tuple[int, int], float]:
    """The best total node value from each node to the end of the act, counting the node itself.

    Computed from the top row down, so every node's children are done before it. The HP share is
    that of the player now, which is a guess for the later nodes of a route; the choice is made
    again at every fork, so the guess only has to be good for the next few steps.
    """
    nodes = {(n.col, n.row): n for n in graph.nodes}
    value: dict[tuple[int, int], float] = {}
    for key in sorted(nodes, key=lambda k: -k[1]):
        node = nodes[key]
        ahead = [value[(c[0], c[1])] for c in node.children if (c[0], c[1]) in value]
        value[key] = _node_value(node.type, player) + max(ahead, default=0.0)
    return value


def _option_value(option: MapOption, route: dict[tuple[int, int], float], player: Player) -> float:
    """The route value of a next node; with no node list, the node and the best one after it."""
    known = route.get((option.col, option.row))
    if known is not None:
        return known
    ahead = max((_node_value(str(n.get("type", "")), player) for n in option.leads_to), default=0.0)
    return _node_value(option.type, player) + ahead


def _card_scorer(prompt: str, profile: DeckProfile) -> Callable[[Card], float]:
    """How much the screen with this (lower-case) ``prompt`` wants a card: higher is picked."""
    if "upgrade" in prompt:
        return lambda c: upgrade_priority(DeckCard.from_card(c))
    if any(word in prompt for word in ("remove", "transform", "exhaust", "discard")):
        return lambda c: removal_priority(DeckCard.from_card(c))
    if "free" in prompt:

        def costliest(card: Card) -> float:
            cost = card.energy_cost or 0
            return card_value(DeckCard.from_card(card), profile) + _FREE_CARD_ENERGY_VALUE * cost

        return costliest
    return lambda c: card_value(DeckCard.from_card(c), profile)


def _score_pick(action: Action, cards: list[Card], score: Callable[[Card], float]) -> float:
    """The score of the card a toggle action selects (very low for an unknown card)."""
    card = _card_of(action, cards)
    return score(card) if card is not None else float("-inf")


def _card_of(action: Action, cards: list[Card]) -> Card | None:
    """The card a ``select_card`` (by list position) or ``combat_select_card`` (by index) picks."""
    if isinstance(action, SelectCard):
        return cards[action.index] if 0 <= action.index < len(cards) else None
    if isinstance(action, CombatSelectCard):
        return next((c for c in cards if c.index == action.card_index), None)
    return None


def _position(action: Action) -> int:
    """The index an action carries, to break ties toward the first card."""
    return getattr(action, "index", getattr(action, "card_index", 0))


class OutOfCombat:
    """The rules for every screen outside combat, with the little state they need.

    State is what the screens themselves do not tell us: the floor on which a card reward was
    skipped (the skipped card stays listed on the rewards screen, so claiming it again would loop
    forever) and the floor whose chest has been claimed.
    """

    def __init__(self, seed: int, deck: DeckTracker):
        """Create the rules; ``seed`` breaks ties and ``deck`` is the agent's view of its deck."""
        self._rng = random.Random(seed)
        self._deck = deck
        self._skipped_cards_on: tuple[int, int] | None = None
        self._chest_claimed_on: tuple[int, int] | None = None
        # Row of the node we last walked to and of the act's boss: a rest site on the row before
        # the boss is the last one, which changes when it is worth healing.
        self._node_row: int | None = None
        self._boss_row: int | None = None
        # Shop items already tried on this floor. The game may refuse a purchase and leave the
        # item listed, and the relic and potion indexes are not verified live yet (BRIDGE.md).
        self._shop_floor: tuple[int, int] | None = None
        self._shop_tried: set[int] = set()

    def choose(self, state: GameState, actions: list[Action]) -> Action | None:
        """One of ``actions`` for ``state``, or ``None`` to leave the choice to the fallback."""
        rule = {
            RewardsState: self._rewards,
            CardRewardState: self._card_reward,
            TreasureState: self._treasure,
            RelicSelectState: self._relic_select,
            MapState: self._map,
            RestSiteState: self._rest,
            ShopState: self._shop,
            EventState: self._event,
            CrystalSphereState: self._crystal_sphere,
        }.get(type(state))
        action = rule(state, actions) if rule else None  # type: ignore[operator]
        return action if action in actions else None

    @staticmethod
    def _floor(state: GameState) -> tuple[int, int] | None:
        """The (act, floor) the state is on, to tell one room from the next."""
        return (state.run.act, state.run.floor) if state.run else None

    def _rewards(self, state: RewardsState, actions: list[Action]) -> Action | None:
        """Claim every reward there is room for, then leave.

        A potion with a full belt is not offered as a claim, and a discard to make room is never
        worth it, so those are left behind. A card reward skipped on this floor stays listed and is
        not claimed again.
        """
        if state.rewards is None:
            return None
        kinds = {item.index: item.type for item in state.rewards.items}
        skipped = self._floor(state) == self._skipped_cards_on
        claims = [
            a
            for a in actions
            if isinstance(a, ClaimReward) and not (skipped and kinds.get(a.index) == "card")
        ]
        if claims:
            return min(
                claims, key=lambda a: (_REWARD_ORDER.get(kinds.get(a.index, ""), 4), a.index)
            )
        return next((a for a in actions if isinstance(a, Proceed)), None)

    def _card_reward(self, state: CardRewardState, actions: list[Action]) -> Action | None:
        """Take the best card if it beats the bar for a deck this size, else skip."""
        if state.card_reward is None or not state.card_reward.cards:
            return None
        profile = self._deck.profile()
        scored = [
            (card_value(DeckCard.from_card(card), profile), i)
            for i, card in enumerate(state.card_reward.cards)
        ]
        best, index = max(scored, key=lambda pair: (pair[0], -pair[1]))
        skip = next((a for a in actions if isinstance(a, SkipCardReward)), None)
        if best < reward_threshold(self._deck.size) and skip is not None:
            self._skipped_cards_on = self._floor(state)
            return skip
        return SelectCardReward(card_index=index)

    def _treasure(self, state: TreasureState, actions: list[Action]) -> Action | None:
        """Take the chest's relic, then leave. A chest is claimed once even if it stays listed."""
        floor = self._floor(state)
        claims = [a for a in actions if isinstance(a, ClaimTreasureRelic)]
        if claims and floor != self._chest_claimed_on:
            self._chest_claimed_on = floor
            return claims[0]
        return next((a for a in actions if isinstance(a, Proceed)), None)

    def _relic_select(self, state: RelicSelectState, actions: list[Action]) -> Action | None:
        """Take a relic (a relic is never worse than none); which one is left to the dice."""
        picks = [a for a in actions if isinstance(a, SelectRelic)]
        return self._rng.choice(picks) if picks else None

    def _map(self, state: MapState, actions: list[Action]) -> Action | None:
        """Step to the node that starts the most valuable route to the end of the act.

        Ties, and a map the bridge sent without its node list, are settled by the seeded dice and
        the first option respectively.
        """
        graph, player = state.map, state.player
        if graph is None or player is None or not graph.next_options:
            return None
        route = _route_value(graph, player)
        scored = [(_option_value(o, route, player), o.index) for o in graph.next_options]
        top = max(score for score, _ in scored)
        best = [ChooseMapNode(index=i) for score, i in scored if score >= top - 1e-9]
        choice = self._rng.choice(best)
        chosen = next(o for o in graph.next_options if o.index == choice.index)
        self._node_row = chosen.row
        self._boss_row = graph.boss.row if graph.boss else None
        return choice

    def _rest(self, state: RestSiteState, actions: list[Action]) -> Action | None:
        """Heal when hurt, otherwise smith; any other option only if neither is on offer.

        "Hurt" is under half of max HP, or under 70% on the row before the boss. With no option
        left to take the rule leaves (``Proceed``).
        """
        site, player = state.rest_site, state.player
        if site is None or player is None:
            return None
        enabled = {o.id: ChooseRestOption(index=o.index) for o in site.options if o.is_enabled}
        before_boss = (
            self._node_row is not None
            and self._boss_row is not None
            and self._node_row == self._boss_row - 1
        )
        bar = _REST_HEAL_BELOW_BOSS if before_boss else _REST_HEAL_BELOW
        hurt = player.hp < bar * player.max_hp
        order = (_REST_HEAL, _REST_SMITH) if hurt else (_REST_SMITH, _REST_HEAL)
        for kind in order:
            if kind in enabled:
                return enabled[kind]
        others = [a for kind, a in enabled.items() if kind not in order]
        if others:
            return others[0]
        return next((a for a in actions if isinstance(a, Proceed)), None)

    def _shop(self, state: ShopState, actions: list[Action]) -> Action | None:
        """Buy, in order, the card removal, a relic, the best worthwhile card, a cheap potion.

        Only what the game says we can afford is considered. Each item is tried once per shop
        visit, so a refused purchase cannot loop. When nothing is worth buying, leave.
        """
        shop, player = state.shop, state.player
        if shop is None or player is None or not shop.items:
            return None
        floor = self._floor(state)
        if floor != self._shop_floor:
            self._shop_floor, self._shop_tried = floor, set()
        offered = {a.index for a in actions if isinstance(a, ShopPurchase)}
        items = [i for i in shop.items if i.index in offered and i.index not in self._shop_tried]

        def buy(item: ShopItem) -> Action:
            self._shop_tried.add(item.index)
            return ShopPurchase(index=item.index)

        removal = [i for i in items if i.category == "card_removal"]
        if removal:
            return buy(removal[0])
        relics = [i for i in items if i.category == "relic"]
        if relics:
            return buy(max(relics, key=lambda i: i.price))
        profile, size = self._deck.profile(), self._deck.size
        cards = [
            (card_value(DeckCard.from_shop_item(i), profile), i)
            for i in items
            if i.category == "card"
        ]
        worth = [
            (value, i)
            for value, i in cards
            if value >= reward_threshold(size) + _SHOP_CARD_PRICE_MARGIN * i.price
        ]
        if worth:
            return buy(max(worth, key=lambda pair: pair[0])[1])
        room = len(player.potions) < player.max_potion_slots
        potions = [i for i in items if i.category == "potion" and i.price <= _SHOP_POTION_MAX_PRICE]
        if room and potions:
            return buy(min(potions, key=lambda i: i.price))
        return next((a for a in actions if isinstance(a, Proceed)), None)

    def _event(self, state: EventState, actions: list[Action]) -> Action | None:
        """Advance dialogue, otherwise take the option whose text scores best (ties: the dice).

        An option that only continues the event (``is_proceed``) scores a hair above zero so it
        is taken when it is all that is left.
        """
        event, player = state.event, state.player
        if event is None or player is None:
            return None
        advance = next((a for a in actions if isinstance(a, AdvanceDialogue)), None)
        offered = {a.index for a in actions if isinstance(a, ChooseEventOption)}
        options = [o for o in event.options if o.index in offered]
        if not options:
            return advance
        if event.in_dialogue and advance is not None:
            return advance
        scored = [
            (
                option_value(
                    o.description or "",
                    player.hp,
                    player.max_hp,
                    player.gold,
                    has_relic=bool(o.relic_name),
                )
                + (0.01 if o.is_proceed else 0.0),
                o.index,
            )
            for o in options
        ]
        top = max(score for score, _ in scored)
        return self._rng.choice(
            [ChooseEventOption(index=i) for score, i in scored if score >= top - 1e-9]
        )

    def _crystal_sphere(self, state: CrystalSphereState, actions: list[Action]) -> Action | None:
        """Leave the divination minigame as soon as the game lets us.

        Its reward is small, and clicking cells at random did nothing once no divinations were
        left (live, step 3.2: a run died of "stuck" with one proceed among 58 cell clicks). With
        no way to leave yet, the choice is left to the fallback, which clicks a cell.
        """
        return next((a for a in actions if isinstance(a, CrystalSphereProceed)), None)

    def picker(self, state: GameState) -> Picker | None:
        """The function that picks a card on this selection screen, or ``None`` for a bundle.

        What the prompt asks for decides the order: an upgrade goes to the card that gains most,
        a removal, transform, exhaust or discard to the card we want gone, a free card to the
        costliest good one, and any other pick (add to deck, put on top, choose a card) to the
        best card for the deck.
        """
        screen = state.card_select if isinstance(state, CardSelectState) else None
        screen = screen or (state.hand_select if isinstance(state, HandSelectState) else None)
        if screen is None:
            return None
        cards, prompt = screen.cards, (screen.prompt or "").lower()
        profile = self._deck.profile()
        score = _card_scorer(prompt, profile)

        def pick(_state: GameState, fresh: list[Action]) -> Action:
            """The best of the picks not yet made (the first on a tie)."""
            return max(fresh, key=lambda a: (_score_pick(a, cards, score), -_position(a)))

        return pick
