"""Typed actions the bridge accepts, one model per ``POST /api/v1/singleplayer`` action.

Sits at the write end of the data flow (agent -> action -> bridge -> game). Payloads follow
STS2MCP's ``docs/raw-full.md`` ("POST - Perform Actions"). ``to_payload`` gives the exact JSON
body and ``parse_action`` is its inverse, so logged actions (step 1.4) reload into the same
objects.

Verified live in step 1.1: menu_select, play_card, end_turn, claim_reward, select_card_reward,
proceed, choose_event_option, advance_dialogue, choose_rest_option, choose_map_node,
combat_select_card, combat_confirm_selection, select_card, confirm_selection, cancel_selection,
select_bundle, confirm_bundle_selection, cancel_bundle_selection, claim_treasure_relic.
Verified live in step 1.5: use_potion, discard_potion, shop_purchase, skip_card_reward.
**Not yet verified live:** undo_end_turn, select_relic, skip_relic_selection and the
crystal-sphere actions.
"""

from __future__ import annotations

from typing import Annotated, Any, Literal

from pydantic import BaseModel, ConfigDict, Field, TypeAdapter

Index = Annotated[int, Field(ge=0)]


class _Action(BaseModel):
    """Base for actions: immutable (so hashable) and strict about unknown fields."""

    model_config = ConfigDict(frozen=True, extra="forbid")

    def to_payload(self) -> dict[str, Any]:
        """The JSON body to POST; optional fields left unset are omitted."""
        return self.model_dump(exclude_none=True)


class MenuSelect(_Action):
    """Pick one of the options a menu state advertises."""

    action: Literal["menu_select"] = "menu_select"
    option: str


class PlayCard(_Action):
    """Play a hand card. Indices shift left after each play, so re-read the state between plays."""

    action: Literal["play_card"] = "play_card"
    card_index: Index
    target: str | None = None


class UsePotion(_Action):
    """Use a potion by belt slot, with a target ``entity_id`` if it needs one."""

    action: Literal["use_potion"] = "use_potion"
    slot: Index
    target: str | None = None


class DiscardPotion(_Action):
    """Throw a potion away to free its slot."""

    action: Literal["discard_potion"] = "discard_potion"
    slot: Index


class EndTurn(_Action):
    """End the player's turn."""

    action: Literal["end_turn"] = "end_turn"


class UndoEndTurn(_Action):
    """Take back an end-turn (multiplayer)."""

    action: Literal["undo_end_turn"] = "undo_end_turn"


class CombatSelectCard(_Action):
    """Pick a card in an in-combat hand-select prompt."""

    action: Literal["combat_select_card"] = "combat_select_card"
    card_index: Index


class CombatConfirmSelection(_Action):
    """Confirm an in-combat hand-select prompt."""

    action: Literal["combat_confirm_selection"] = "combat_confirm_selection"


class ClaimReward(_Action):
    """Claim one entry of the reward list."""

    action: Literal["claim_reward"] = "claim_reward"
    index: Index


class SelectCardReward(_Action):
    """Take one card of a card reward."""

    action: Literal["select_card_reward"] = "select_card_reward"
    card_index: Index


class SkipCardReward(_Action):
    """Skip a card reward."""

    action: Literal["skip_card_reward"] = "skip_card_reward"


class Proceed(_Action):
    """Leave the current screen (rewards, rest site, shop, treasure)."""

    action: Literal["proceed"] = "proceed"


class ChooseEventOption(_Action):
    """Pick an event option."""

    action: Literal["choose_event_option"] = "choose_event_option"
    index: Index


class AdvanceDialogue(_Action):
    """Advance an event's dialogue."""

    action: Literal["advance_dialogue"] = "advance_dialogue"


class ChooseRestOption(_Action):
    """Pick a rest-site option."""

    action: Literal["choose_rest_option"] = "choose_rest_option"
    index: Index


class ShopPurchase(_Action):
    """Buy a shop item (including card removal) by its index."""

    action: Literal["shop_purchase"] = "shop_purchase"
    index: Index


class ChooseMapNode(_Action):
    """Travel to a map node, by its index in ``next_options``."""

    action: Literal["choose_map_node"] = "choose_map_node"
    index: Index


class SelectCard(_Action):
    """Pick a card in a card-select overlay."""

    action: Literal["select_card"] = "select_card"
    index: Index


class ConfirmSelection(_Action):
    """Confirm a card-select overlay."""

    action: Literal["confirm_selection"] = "confirm_selection"


class CancelSelection(_Action):
    """Cancel a card-select overlay."""

    action: Literal["cancel_selection"] = "cancel_selection"


class SelectBundle(_Action):
    """Pick a bundle in a bundle-select overlay."""

    action: Literal["select_bundle"] = "select_bundle"
    index: Index


class ConfirmBundleSelection(_Action):
    """Confirm a bundle choice."""

    action: Literal["confirm_bundle_selection"] = "confirm_bundle_selection"


class CancelBundleSelection(_Action):
    """Cancel a bundle choice."""

    action: Literal["cancel_bundle_selection"] = "cancel_bundle_selection"


class SelectRelic(_Action):
    """Pick a relic on the boss-relic screen."""

    action: Literal["select_relic"] = "select_relic"
    index: Index


class SkipRelicSelection(_Action):
    """Skip the relic choice."""

    action: Literal["skip_relic_selection"] = "skip_relic_selection"


class ClaimTreasureRelic(_Action):
    """Take a relic from an opened chest."""

    action: Literal["claim_treasure_relic"] = "claim_treasure_relic"
    index: Index


class CrystalSphereSetTool(_Action):
    """Choose the crystal-sphere minigame tool (``big`` or ``small``)."""

    action: Literal["crystal_sphere_set_tool"] = "crystal_sphere_set_tool"
    tool: str


class CrystalSphereClickCell(_Action):
    """Click a crystal-sphere grid cell."""

    action: Literal["crystal_sphere_click_cell"] = "crystal_sphere_click_cell"
    x: Index
    y: Index


class CrystalSphereProceed(_Action):
    """Leave the crystal-sphere minigame."""

    action: Literal["crystal_sphere_proceed"] = "crystal_sphere_proceed"


Action = Annotated[
    MenuSelect
    | PlayCard
    | UsePotion
    | DiscardPotion
    | EndTurn
    | UndoEndTurn
    | CombatSelectCard
    | CombatConfirmSelection
    | ClaimReward
    | SelectCardReward
    | SkipCardReward
    | Proceed
    | ChooseEventOption
    | AdvanceDialogue
    | ChooseRestOption
    | ShopPurchase
    | ChooseMapNode
    | SelectCard
    | ConfirmSelection
    | CancelSelection
    | SelectBundle
    | ConfirmBundleSelection
    | CancelBundleSelection
    | SelectRelic
    | SkipRelicSelection
    | ClaimTreasureRelic
    | CrystalSphereSetTool
    | CrystalSphereClickCell
    | CrystalSphereProceed,
    Field(discriminator="action"),
]

_ADAPTER: TypeAdapter[Action] = TypeAdapter(Action)


def parse_action(payload: dict[str, Any]) -> Action:
    """Parse an action payload (as sent to the bridge or read from a log) into its model."""
    return _ADAPTER.validate_python(payload)
