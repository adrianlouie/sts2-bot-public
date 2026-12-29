"""List the actions that are legal on a given game state.

Sits between the typed state and the agents (data flow: state -> ``legal_actions`` -> agent ->
action). Every agent, random or not, chooses from this list, so it is the one place that knows
which actions each screen accepts and which arguments they need.

Legality comes from what the bridge reports (``can_play``, ``is_enabled``, ``can_afford``, ...),
not from our own rules: the live game decides. A state that is not settled (combat outside the
play phase, a menu, an unknown screen) has no legal in-run action, so the list is empty and the
caller waits (``BridgeClient.wait_stable``) or drives the menus (``bot.bridge.menu``).
"""

from __future__ import annotations

from bot.bridge.actions import (
    Action,
    AdvanceDialogue,
    CancelBundleSelection,
    CancelSelection,
    ChooseEventOption,
    ChooseMapNode,
    ChooseRestOption,
    ClaimReward,
    ClaimTreasureRelic,
    CombatConfirmSelection,
    CombatSelectCard,
    ConfirmBundleSelection,
    ConfirmSelection,
    CrystalSphereClickCell,
    CrystalSphereProceed,
    CrystalSphereSetTool,
    DiscardPotion,
    EndTurn,
    MenuSelect,
    PlayCard,
    Proceed,
    SelectBundle,
    SelectCard,
    SelectCardReward,
    SelectRelic,
    ShopPurchase,
    SkipCardReward,
    SkipRelicSelection,
    UsePotion,
)
from bot.bridge.state import (
    BundleSelectState,
    CardRewardState,
    CardSelectState,
    CombatState,
    CrystalSphereState,
    EventState,
    FakeMerchantState,
    GameOverState,
    GameState,
    HandSelectState,
    MapState,
    RelicSelectState,
    RestSiteState,
    RewardsState,
    Shop,
    ShopState,
    TreasureState,
)

# Only this target type needs an explicit enemy; the others ("Self", "AllEnemies", "RandomEnemy",
# ...) are resolved by the game (STS2MCP docs/raw-full.md, ``play_card`` and ``use_potion``).
_NEEDS_ENEMY = "AnyEnemy"


def legal_actions(state: GameState) -> list[Action]:
    """Every action the game accepts on ``state``, without duplicates.

    Returns an empty list when nothing can be done yet (not the player's turn, a loading screen)
    or when the screen is outside a run (menus, see ``bot.bridge.menu``).
    """
    handler = _HANDLERS.get(type(state))
    return handler(state) if handler else []  # type: ignore[arg-type]


def _combat(state: CombatState) -> list[Action]:
    battle, player = state.battle, state.player
    if battle is None or not battle.is_play_phase or player is None:
        return []
    enemies = [e.entity_id for e in battle.enemies if e.hp > 0]
    actions: list[Action] = []
    for card in player.hand:
        if card.can_play is False or card.index is None:
            continue
        if card.target_type == _NEEDS_ENEMY:
            actions += [PlayCard(card_index=card.index, target=enemy) for enemy in enemies]
        else:
            actions.append(PlayCard(card_index=card.index))
    for potion in player.potions:
        if potion.can_use_in_combat:
            if potion.target_type == _NEEDS_ENEMY:
                actions += [UsePotion(slot=potion.slot, target=enemy) for enemy in enemies]
            else:
                actions.append(UsePotion(slot=potion.slot))
        actions.append(DiscardPotion(slot=potion.slot))
    actions.append(EndTurn())
    return actions


def _hand_select(state: HandSelectState) -> list[Action]:
    prompt = state.hand_select
    if prompt is None:
        return []
    actions: list[Action] = [
        CombatSelectCard(card_index=card.index if card.index is not None else i)
        for i, card in enumerate(prompt.cards)
    ]
    if prompt.can_confirm:
        actions.append(CombatConfirmSelection())
    return actions


def _rewards(state: RewardsState) -> list[Action]:
    rewards = state.rewards
    if rewards is None:
        return []
    player = state.player
    belt_full = player is not None and len(player.potions) >= player.max_potion_slots
    # A potion claim with a full belt gets ``status: ok`` and changes nothing (docs/BRIDGE.md).
    actions: list[Action] = [
        ClaimReward(index=item.index)
        for item in rewards.items
        if not (item.type == "potion" and belt_full)
    ]
    # ``discard_potion`` works outside combat too (McpMod.Actions.cs, ``ExecuteDiscardPotion``), so
    # a full belt can make room for an offered potion instead of skipping it for the whole run.
    if belt_full and player is not None and any(i.type == "potion" for i in rewards.items):
        actions += [DiscardPotion(slot=potion.slot) for potion in player.potions]
    if rewards.can_proceed:
        actions.append(Proceed())
    return actions


def _card_reward(state: CardRewardState) -> list[Action]:
    reward = state.card_reward
    if reward is None:
        return []
    actions: list[Action] = [SelectCardReward(card_index=i) for i in range(len(reward.cards))]
    if reward.can_skip:
        actions.append(SkipCardReward())
    return actions


def _map(state: MapState) -> list[Action]:
    graph = state.map
    if graph is None:
        return []
    return [ChooseMapNode(index=option.index) for option in graph.next_options]


def _event(state: EventState) -> list[Action]:
    event = state.event
    if event is None:
        return []
    actions: list[Action] = [
        ChooseEventOption(index=option.index) for option in event.options if not option.is_locked
    ]
    if event.in_dialogue:
        actions.append(AdvanceDialogue())
    return actions


def _rest_site(state: RestSiteState) -> list[Action]:
    site = state.rest_site
    if site is None:
        return []
    actions: list[Action] = [
        ChooseRestOption(index=option.index) for option in site.options if option.is_enabled
    ]
    if site.can_proceed:
        actions.append(Proceed())
    return actions


def _shop(state: ShopState) -> list[Action]:
    return _shop_actions(state.shop) if state.shop is not None else []


def _shop_actions(shop: Shop) -> list[Action]:
    """Purchases the player can afford, plus leaving. Shared by the shop and the Fake Merchant."""
    actions: list[Action] = [
        ShopPurchase(index=item.index) for item in shop.items if item.is_stocked and item.can_afford
    ]
    # Leaving is always possible in a shop, even when ``can_proceed`` lags (the fixture says
    # false while the shop is open), so never leave the agent without an exit.
    actions.append(Proceed())
    return actions


def _fake_merchant(state: FakeMerchantState) -> list[Action]:
    merchant = state.fake_merchant
    if merchant is None or merchant.shop is None:
        return []
    return _shop_actions(merchant.shop)


def _crystal_sphere(state: CrystalSphereState) -> list[Action]:
    sphere = state.crystal_sphere
    if sphere is None:
        return []
    actions: list[Action] = [CrystalSphereClickCell(x=c.x, y=c.y) for c in sphere.clickable_cells]
    if sphere.can_use_big_tool and sphere.tool != "big":
        actions.append(CrystalSphereSetTool(tool="big"))
    if sphere.can_use_small_tool and sphere.tool != "small":
        actions.append(CrystalSphereSetTool(tool="small"))
    if sphere.can_proceed:
        actions.append(CrystalSphereProceed())
    return actions


def _treasure(state: TreasureState) -> list[Action]:
    chest = state.treasure
    if chest is None:
        return []
    actions: list[Action] = [ClaimTreasureRelic(index=relic.index) for relic in chest.relics]
    if chest.can_proceed:
        actions.append(Proceed())
    return actions


def _relic_select(state: RelicSelectState) -> list[Action]:
    screen = state.relic_select
    if screen is None:
        return []
    actions: list[Action] = [SelectRelic(index=relic.index) for relic in screen.relics]
    if screen.can_skip:
        actions.append(SkipRelicSelection())
    return actions


def _card_select(state: CardSelectState) -> list[Action]:
    screen = state.card_select
    if screen is None:
        return []
    actions: list[Action] = [SelectCard(index=i) for i in range(len(screen.cards))]
    if screen.can_confirm:
        actions.append(ConfirmSelection())
    if screen.can_cancel:
        actions.append(CancelSelection())
    return actions


def _bundle_select(state: BundleSelectState) -> list[Action]:
    screen = state.bundle_select
    if screen is None:
        return []
    # While a preview is open the mod rejects a pick ("A bundle preview is already open",
    # McpMod.Actions.cs, ``ExecuteSelectBundle``); only confirm or cancel move on.
    actions: list[Action] = (
        []
        if screen.preview_showing
        else [SelectBundle(index=bundle.index) for bundle in screen.bundles]
    )
    if screen.can_confirm:
        actions.append(ConfirmBundleSelection())
    if screen.can_cancel:
        actions.append(CancelBundleSelection())
    return actions


def _game_over(state: GameOverState) -> list[Action]:
    return [MenuSelect(option="main_menu")]


_HANDLERS = {
    CombatState: _combat,
    HandSelectState: _hand_select,
    RewardsState: _rewards,
    CardRewardState: _card_reward,
    MapState: _map,
    EventState: _event,
    RestSiteState: _rest_site,
    ShopState: _shop,
    TreasureState: _treasure,
    FakeMerchantState: _fake_merchant,
    CrystalSphereState: _crystal_sphere,
    RelicSelectState: _relic_select,
    CardSelectState: _card_select,
    BundleSelectState: _bundle_select,
    GameOverState: _game_over,
}
