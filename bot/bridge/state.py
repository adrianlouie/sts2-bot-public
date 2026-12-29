"""Typed models of the game state the STS2MCP bridge reports.

Sits at the read end of the data flow (game -> bridge -> state -> agent). ``parse_state`` turns the
raw JSON of ``GET /api/v1/singleplayer`` into one model per screen (``state_type``). Field names
and shapes come from the fixtures in ``bot/tests/fixtures/<version>/`` and from STS2MCP's
``docs/raw-full.md`` (MIT, see docs/CREDITS.md).

Every model keeps unknown fields (``extra="allow"``): a game patch that adds a field must not
crash a live run. Fields that only some characters have (Regent stars, Defect orbs, Necrobinder
pets) are optional. So is every text the mod reads through ``SafeGetText`` and friends, which
return null when the game has no text yet (Phase 2 audit, step 2.5). Transitional states (see
docs/BRIDGE.md) parse too, with their sections ``None`` or only a ``message`` or ``error``;
``bot.bridge.client.is_stable`` decides whether to act on them.
"""

from __future__ import annotations

from typing import Any

from pydantic import BaseModel, ConfigDict, model_validator


class _Model(BaseModel):
    """Base for every bridge model: tolerate fields we have not seen yet."""

    model_config = ConfigDict(extra="allow")


class Keyword(_Model):
    """A rules keyword with its tooltip text."""

    name: str
    description: str


class Card(_Model):
    """A card in hand, in a reward or select list, or in the deck view."""

    id: str
    name: str | None = None
    type: str
    cost: str
    star_cost: str | int | None = None
    description: str | None = None
    rarity: str
    is_upgraded: bool
    keywords: list[Keyword] = []
    index: int | None = None
    # Hand-only fields.
    target_type: str | None = None
    can_play: bool | None = None
    unplayable_reason: str | None = None

    @property
    def is_x_cost(self) -> bool:
        """True for an X-cost card; the bridge sends the cost as the string ``"X"``."""
        return self.cost.strip().upper() == "X"

    @property
    def energy_cost(self) -> int | None:
        """The energy cost as an int, or ``None`` for X-cost (or any non-numeric) cards."""
        try:
            return int(self.cost)
        except ValueError:
            return None


class PileCard(_Model):
    """A card as listed in the draw, discard or exhaust pile (no id; the draw order is hidden)."""

    name: str | None = None
    cost: str
    star_cost: str | int | None = None
    description: str | None = None


class Power(_Model):
    """A status effect (buff or debuff) on the player or an enemy."""

    id: str
    name: str | None = None
    amount: int
    type: str
    description: str | None = None
    keywords: list[Keyword] = []


class Intent(_Model):
    """What an enemy intends to do this turn."""

    type: str
    label: str | None = None
    title: str | None = None
    description: str | None = None


class DebugCard(_Model):
    """A card as the mod's debug block lists it: id and upgrade level, in pile order."""

    id: str
    upgrade: int


class DebugPower(_Model):
    """A power by id with its amount; the debug block includes the hidden ones."""

    id: str
    amount: int


class EnemyDebug(_Model):
    """What the replay maps and compares an enemy by (step 4.5a, ``BuildEnemyState``).

    ``slot_name`` is the encounter slot, stable for the whole fight; list position is not, because
    the bridge drops dead enemies and the sim never does.
    """

    slot_name: str | None = None
    monster_id: str | None = None
    move_id: str | None = None
    powers: list[DebugPower] = []


class PlayerDebug(_Model):
    """The exact piles and powers (step 4.5a, ``BuildPlayerState``); ``draw_order`` is top first."""

    combat_seq: int
    draw_order: list[DebugCard] = []
    hand: list[DebugCard] = []
    discard: list[DebugCard] = []
    exhaust: list[DebugCard] = []
    powers: list[DebugPower] = []


class Enemy(_Model):
    """An enemy in combat, with this turn's intents."""

    entity_id: str
    combat_id: int
    name: str | None = None
    hp: int
    max_hp: int
    block: int
    status: list[Power] = []
    intents: list[Intent] = []
    debug: EnemyDebug | None = None


class Battle(_Model):
    """The combat section: round, whose turn it is, and the enemies.

    When the combat state is unavailable the mod sends only ``error`` (``BuildBattleState`` in
    McpMod.StateBuilder.cs), so every other field is optional.
    """

    round: int | None = None
    turn: str | None = None
    is_play_phase: bool | None = None
    enemies: list[Enemy] = []
    error: str | None = None


class Relic(_Model):
    """A relic the player owns."""

    id: str
    name: str | None = None
    description: str | None = None
    counter: int | str | None = None
    keywords: list[Keyword] = []


class Potion(_Model):
    """A potion on the belt."""

    id: str
    name: str | None = None
    description: str | None = None
    slot: int
    can_use_in_combat: bool
    target_type: str
    keywords: list[Keyword] = []


class Orb(_Model):
    """A Defect orb channelled in a slot."""

    id: str
    name: str | None = None
    description: str | None = None
    passive_val: int | None = None
    evoke_val: int | None = None
    keywords: list[Keyword] = []


class Pet(_Model):
    """A Necrobinder pet such as Osty."""

    id: str
    name: str
    alive: bool
    hp: int
    max_hp: int
    block: int
    status: list[Power] = []


class RunInfo(_Model):
    """Where the run is: act, floor and Ascension level."""

    act: int
    floor: int
    ascension: int


class Player(_Model):
    """The local player. Combat-only and character-only fields are optional."""

    character: str
    hp: int
    max_hp: int
    block: int
    gold: int
    status: list[Power] = []
    relics: list[Relic] = []
    potions: list[Potion] = []
    max_potion_slots: int
    # Combat only.
    energy: int | None = None
    max_energy: int | None = None
    hand: list[Card] = []
    draw_pile_count: int | None = None
    discard_pile_count: int | None = None
    exhaust_pile_count: int | None = None
    draw_pile: list[PileCard] = []
    discard_pile: list[PileCard] = []
    exhaust_pile: list[PileCard] = []
    debug: PlayerDebug | None = None
    # Character specific: Regent stars, Defect orbs, Necrobinder pets.
    stars: int | None = None
    orbs: list[Orb] | None = None
    orb_slots: int | None = None
    orb_empty_slots: int | None = None
    pets: list[Pet] | None = None


class _State(_Model):
    """Fields every screen shares. ``player`` and ``run`` are absent in menus."""

    state_type: str
    run: RunInfo | None = None
    player: Player | None = None
    message: str | None = None  # a few screens add a status line, e.g. combat ending
    # The game's action executor is still running an action (``ActionExecutor.IsRunning``); absent
    # from a mod older than step 4.5c.
    actions_running: bool | None = None


class CombatState(_State):
    """A fight: ``monster``, ``elite`` or ``boss`` (the room type).

    ``battle`` is ``None`` while combat is starting or ending.
    """

    battle: Battle | None = None


class HandSelect(_Model):
    """A choose-cards-from-hand prompt during combat (for example a discard or exhaust)."""

    mode: str
    prompt: str | None = None
    cards: list[Card] = []
    can_confirm: bool
    selected_cards: list[dict[str, Any]] = []  # ``{"index", "name"}``; absent when none picked


class HandSelectState(_State):
    """Hand-select prompt; the combat state is still reported alongside."""

    hand_select: HandSelect | None = None
    battle: Battle | None = None


class RewardItem(_Model):
    """One entry of the post-combat reward list."""

    index: int
    type: str
    description: str | None = None
    gold_amount: int | None = None
    # Potion rewards only.
    potion_id: str | None = None
    potion_name: str | None = None
    potion_description: str | None = None


class Rewards(_Model):
    """The post-combat reward list."""

    items: list[RewardItem] = []
    can_proceed: bool


class RewardsState(_State):
    """Reward screen after combat."""

    rewards: Rewards | None = None


class CardReward(_Model):
    """Pick-one-card offer."""

    cards: list[Card] = []
    can_skip: bool


class CardRewardState(_State):
    """Card reward screen."""

    card_reward: CardReward | None = None


class MapOption(_Model):
    """A node the player can travel to next, with a one-level lookahead."""

    index: int
    col: int
    row: int
    type: str
    leads_to: list[dict[str, Any]] = []


class MapNode(_Model):
    """A node of the full map graph; ``children`` are ``[col, row]`` pairs."""

    col: int
    row: int
    type: str
    children: list[list[int]] = []
    # Only the boss node carries these.
    id: str | None = None
    name: str | None = None


class MapBoss(_Model):
    """A possible boss of this act."""

    col: int
    row: int
    id: str | None = None  # absent until the act's boss encounter is set up
    name: str | None = None


class MapGraph(_Model):
    """The act map: visited path, next options, all nodes and the boss."""

    current_position: dict[str, Any] | None = None
    visited: list[Any] = []
    next_options: list[MapOption] = []
    nodes: list[MapNode] = []
    boss: MapBoss | None = None
    bosses: list[MapBoss] = []


class MapState(_State):
    """Map screen. ``next_options`` is empty while the map is still loading."""

    map: MapGraph | None = None


class EventOption(_Model):
    """One choice of an event or dialogue."""

    index: int
    title: str | None = None
    description: str | None = None
    is_locked: bool
    is_proceed: bool
    was_chosen: bool
    # Set on relic options (Neow and the other Ancients): the relic's own name and rules text.
    relic_name: str | None = None
    relic_description: str | None = None
    keywords: list[Keyword] = []


class Event(_Model):
    """An event room (``is_ancient`` for the Ancient events that open an act)."""

    event_id: str
    event_name: str | None = None
    is_ancient: bool
    in_dialogue: bool
    body: str | None = None
    options: list[EventOption] = []


class EventState(_State):
    """Event screen. ``options`` is empty while the event is loading."""

    event: Event | None = None


# After the Act 3 boss falls, the game shows this event and then kills the player: a feature still
# in development ("the Architect"), so a won run ends with 0 HP exactly like a lost one. Seeing the
# event is therefore the only sign of a win (seen live in step 3.2, seed 516: the Queen died, the
# Architect event followed, then game over at 0 HP).
VICTORY_EVENT_ID = "THE_ARCHITECT"


class RestOption(_Model):
    """One rest-site action (rest, smith, and so on)."""

    index: int
    id: str
    name: str | None = None
    description: str | None = None
    is_enabled: bool


class RestSite(_Model):
    """The campfire."""

    options: list[RestOption] = []
    can_proceed: bool


class RestSiteState(_State):
    """Rest-site screen."""

    rest_site: RestSite | None = None


class ShopItem(_Model):
    """A shop slot.

    ``category`` is ``card``, ``relic``, ``potion`` or ``card_removal``; only the fields of that
    category are present.
    """

    index: int
    category: str
    price: int
    is_stocked: bool
    can_afford: bool
    on_sale: bool | None = None
    keywords: list[Keyword] = []
    card_id: str | None = None
    card_name: str | None = None
    card_type: str | None = None
    card_cost: str | None = None
    card_star_cost: str | int | None = None
    card_rarity: str | None = None
    card_description: str | None = None
    relic_id: str | None = None
    relic_name: str | None = None
    relic_description: str | None = None
    potion_id: str | None = None
    potion_name: str | None = None
    potion_description: str | None = None


class Shop(_Model):
    """The merchant's stock."""

    items: list[ShopItem] = []
    can_proceed: bool = False
    error: str | None = None  # "not ready yet": the inventory is still loading
    # Both only from the fixed mod. ``busy``: the inventory's input is blocked, as while Lord's
    # Parasol buys the whole shop (LordsParasol.PurchaseEverything); proceed is refused until it
    # ends. ``inventory_open``: the shopkeeper's stock is on screen (proceed closes it first).
    inventory_open: bool | None = None
    busy: bool | None = None


class ShopState(_State):
    """Shop screen."""

    shop: Shop | None = None


class FakeMerchant(_Model):
    """The Fake Merchant event: a relic-only shop. Shape from STS2MCP (not seen live yet).

    After the player starts the fight, ``started_fight`` is true and the shop has no items.
    """

    event_id: str = ""
    event_name: str = ""
    started_fight: bool = False
    shop: Shop | None = None
    message: str | None = None


class FakeMerchantState(_State):
    """Fake Merchant screen; it takes the same ``shop_purchase`` and ``proceed`` as a shop."""

    fake_merchant: FakeMerchant | None = None


class CrystalPoint(_Model):
    """A grid coordinate."""

    x: int
    y: int


class CrystalCell(_Model):
    """One crystal-sphere grid cell; ``item_type`` and ``is_good`` only exist once revealed."""

    x: int
    y: int
    is_hidden: bool
    is_clickable: bool
    is_highlighted: bool | None = None
    is_hovered: bool | None = None
    item_type: str | None = None
    is_good: bool | None = None


class CrystalSphere(_Model):
    """The crystal-sphere minigame. Shape from STS2MCP (not seen live yet)."""

    instructions_title: str = ""
    instructions_description: str = ""
    grid_width: int
    grid_height: int
    cells: list[CrystalCell] = []
    clickable_cells: list[CrystalPoint] = []
    revealed_items: list[dict[str, Any]] = []
    tool: str = "none"
    can_use_big_tool: bool = False
    can_use_small_tool: bool = False
    divinations_left_text: str = ""
    can_proceed: bool = False


class CrystalSphereState(_State):
    """Crystal sphere minigame screen."""

    crystal_sphere: CrystalSphere | None = None


class TreasureRelic(_Model):
    """A relic in a treasure chest."""

    index: int
    id: str
    name: str | None = None
    description: str | None = None
    rarity: str
    keywords: list[Keyword] = []


class Treasure(_Model):
    """A treasure chest. While it loads or opens the mod sends only a ``message`` here."""

    relics: list[TreasureRelic] = []
    can_proceed: bool = False
    message: str | None = None


class TreasureState(_State):
    """Treasure screen. ``treasure`` has no relics while the chest is opening."""

    treasure: Treasure | None = None


class RelicChoice(_Model):
    """A relic offered on the boss-relic screen."""

    index: int
    id: str
    name: str | None = None
    description: str | None = None
    rarity: str
    keywords: list[Keyword] = []


class RelicSelect(_Model):
    """Pick one relic (boss reward)."""

    prompt: str
    relics: list[RelicChoice] = []
    can_skip: bool


class RelicSelectState(_State):
    """Relic-choice overlay."""

    relic_select: RelicSelect | None = None


class CardSelect(_Model):
    """Pick cards from a list (upgrade, remove, transform)."""

    screen_type: str
    prompt: str | None = None
    cards: list[Card] = []
    preview_showing: bool
    preview_cards: list[Card] = []  # only while a preview is open
    can_skip: bool | None = None  # only on choose-a-card screens
    can_cancel: bool
    can_confirm: bool


class CardSelectState(_State):
    """Card-select overlay outside combat."""

    card_select: CardSelect | None = None


class Bundle(_Model):
    """A group of cards offered together."""

    index: int
    card_count: int
    cards: list[Card] = []


class BundleSelect(_Model):
    """Pick one bundle of cards."""

    screen_type: str
    prompt: str
    bundles: list[Bundle] = []
    preview_showing: bool
    preview_cards: list[Card] = []
    can_cancel: bool
    can_confirm: bool


class BundleSelectState(_State):
    """Bundle-select overlay."""

    bundle_select: BundleSelect | None = None


class GameOver(_Model):
    """The end-of-run screen."""

    message: str
    options: list[str] = []


class GameOverState(_State):
    """Game-over screen; its only option is ``main_menu``."""

    game_over: GameOver | None = None


class MenuState(_State):
    """A menu: main menu, profile select, character select, popups. No run is in progress."""

    menu_screen: str | None = None
    options: list[str] = []
    disabled_options: list[str] = []
    blocked_options: list[dict[str, Any]] = []  # e.g. an unrevealed timeline epoch
    characters: list[dict[str, Any]] | None = None  # character select: per-character details
    current_profile_id: int | None = None  # profile select
    body: str | None = None  # popup text
    lobby: dict[str, Any] | None = None  # multiplayer lobby; the bot never plays it

    @model_validator(mode="before")
    @classmethod
    def _flatten_options(cls, data: Any) -> Any:
        """Accept both option shapes the mod sends.

        The main menu lists plain strings; sub-menus (game mode, character select) list
        ``{"name": ..., "enabled": bool}`` objects (found live in step 1.3, docs/BRIDGE.md).
        ``options`` keeps the names of enabled entries and ``disabled_options`` the rest.
        """
        if not isinstance(data, dict):
            return data
        enabled: list[str] = []
        disabled: list[str] = []
        for option in data.get("options") or []:
            if isinstance(option, dict):
                (enabled if option.get("enabled", True) else disabled).append(str(option["name"]))
            else:
                enabled.append(str(option))
        return {**data, "options": enabled, "disabled_options": disabled}


class UnknownState(_State):
    """Anything else: the ``unknown`` loading state, overlays and screens we do not model yet.

    Other raw fields stay in ``model_extra``. ``overlay`` is the mod's catch-all for an overlay it
    has no builder for (``screen_type`` and a message); ``room_type`` names the room of an
    ``unknown`` state.
    """

    overlay: dict[str, Any] | None = None
    room_type: str | None = None


GameState = (
    CombatState
    | HandSelectState
    | RewardsState
    | CardRewardState
    | MapState
    | EventState
    | RestSiteState
    | ShopState
    | TreasureState
    | FakeMerchantState
    | CrystalSphereState
    | RelicSelectState
    | CardSelectState
    | BundleSelectState
    | GameOverState
    | MenuState
    | UnknownState
)

_BY_STATE_TYPE: dict[str, type[_State]] = {
    "monster": CombatState,
    "elite": CombatState,
    "boss": CombatState,
    "hand_select": HandSelectState,
    "rewards": RewardsState,
    "card_reward": CardRewardState,
    "map": MapState,
    "event": EventState,
    "rest_site": RestSiteState,
    "shop": ShopState,
    "treasure": TreasureState,
    "fake_merchant": FakeMerchantState,
    "crystal_sphere": CrystalSphereState,
    "relic_select": RelicSelectState,
    "card_select": CardSelectState,
    "bundle_select": BundleSelectState,
    "game_over": GameOverState,
    "menu": MenuState,
}


def parse_state(raw: dict[str, Any]) -> GameState:
    """Parse a raw bridge state into the model for its ``state_type``.

    A ``state_type`` we have no model for becomes an ``UnknownState`` instead of an error, so a
    new screen in a patched game stops the agent politely rather than crashing it.
    """
    model = _BY_STATE_TYPE.get(raw.get("state_type", ""), UnknownState)
    return model.model_validate(raw)  # type: ignore[return-value]


def is_victory_event(state: GameState) -> bool:
    """True when ``state`` is the post-victory Architect event (see ``VICTORY_EVENT_ID``)."""
    return isinstance(state, EventState) and (
        state.event is not None and state.event.event_id == VICTORY_EVENT_ID
    )
