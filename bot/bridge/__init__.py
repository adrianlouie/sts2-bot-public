"""Bridge to the live game: typed states, typed actions and the client that connects them.

This package is the only code that talks to Slay the Spire 2 (through the STS2MCP mod's localhost
REST API). Data flow: game -> ``BridgeClient.get_state`` -> typed state -> agent -> ``Action`` ->
``BridgeClient.act`` -> game.
"""

from bot.bridge.actions import Action, parse_action
from bot.bridge.client import BridgeClient, BridgeError, BridgeTimeout, StepResult, is_stable
from bot.bridge.state import GameState, parse_state

__all__ = [
    "Action",
    "BridgeClient",
    "BridgeError",
    "BridgeTimeout",
    "GameState",
    "StepResult",
    "is_stable",
    "parse_action",
    "parse_state",
]
