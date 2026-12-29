"""Drive the game's menus: from wherever the game is to the first screen of a fresh run.

Sits at the start of the data flow (menu -> ``start_run`` -> first in-run state -> agent). Run
screens are handled by agents through ``bot.bridge.legal``; this module handles everything outside
a run: the main menu, game-mode and character select, profile select, the tutorial prompt, popups
and the game-over screen. Screen names and options come from STS2MCP's ``docs/raw-full.md``
("menu") and what the mod sent live in step 1.3 (docs/BRIDGE.md).

Safety: a bot only ever plays on the disposable profile (CLAUDE.md, "Conventions"), so
``start_run`` checks the loaded profile before clicking anything.
"""

from __future__ import annotations

from bot.bridge.actions import MenuSelect
from bot.bridge.client import BridgeClient, BridgeError, BridgeTimeout
from bot.bridge.state import GameOverState, GameState, MenuState, UnknownState

BOT_PROFILE = 2

# Seconds to wait for a menu click to change the screen. Picking a character leaves the state as
# it was, so a long wait there would only slow every run down.
MENU_TIMEOUT = 3.0

# Popup and unknown-screen buttons, safest first: dismiss without confirming anything.
# ``advance`` and ``proceed`` are the buttons of the mod's generic tutorial popup
# (McpMod.Helpers.cs, ``menu_screen: "tutorial"``).
_DISMISS = ("ignore", "no", "back", "cancel", "close", "advance", "proceed", "confirm")

# Screens that are a popup on top of whatever is behind them, so dismissing is always right.
_POPUP_SCREENS = ("tutorial_prompt", "popup", "timeline", "tutorial")

# A rejected click is retried (the next loop re-reads the screen) this many times in a row.
MAX_REJECTED_CLICKS = 3


class MenuError(Exception):
    """The menus did not lead to a run: an unknown screen, or no progress after many clicks."""


class WrongProfileError(MenuError):
    """The game has a profile other than the bot's loaded; nothing was clicked."""


class _ClickRejected(BridgeError):
    """The mod refused one ``menu_select`` (unknown or disabled option, no character picked)."""


def start_run(
    client: BridgeClient,
    character: str = "IRONCLAD",
    profile: int = BOT_PROFILE,
    max_steps: int = 40,
) -> GameState:
    """Click through the menus until a run is on screen, and return its first stable state.

    Starts from any menu or the game-over screen. A saved run is continued rather than abandoned,
    since the profile is disposable and a second run cannot start over it. Ascension is whatever
    the profile has preferred (0 on a fresh bot profile); the bridge has no action to change it.

    Raises:
        WrongProfileError: The loaded profile is not ``profile``.
        MenuError: A menu screen is not known, or ``max_steps`` clicks did not reach a run.
    """
    loaded = client.current_profile_id()
    if loaded != profile:
        raise WrongProfileError(f"profile {loaded} is loaded; the bot only plays on {profile}")
    picked = False
    rejected = 0
    for _ in range(max_steps):
        state = client.wait_stable()
        try:
            if isinstance(state, GameOverState):
                _click(client, "main_menu")
            elif isinstance(state, MenuState):
                picked = _menu_step(client, state, character, profile, picked)
            elif isinstance(state, UnknownState):
                raise MenuError(f"unrecognised screen {state.state_type!r} while starting a run")
            else:
                return state
            rejected = 0
        except _ClickRejected as error:
            rejected += 1
            if rejected >= MAX_REJECTED_CLICKS:
                raise MenuError(
                    f"menu click rejected {rejected} times in a row: {error}"
                ) from error
    raise MenuError(f"no run after {max_steps} menu clicks")


def dismiss_popup(client: BridgeClient, state: MenuState) -> None:
    """Click away a popup that opened *during* a run (the generic tutorial, a timeline notice).

    The mod reports popups ahead of the run state, so mid-run they arrive as a ``MenuState`` with
    no legal action (McpMod.StateBuilder.cs, ``BuildGameState``). Only popup screens are cleared: a
    main or character-select menu means the run itself is gone, and clicking on would start another.

    Raises:
        MenuError: ``state`` is not a popup, or has no safe button to press.
    """
    if state.menu_screen not in _POPUP_SCREENS and "back" not in state.options:
        raise MenuError(f"menu screen {state.menu_screen!r} during a run is not a popup")
    _dismiss(client, state)


def _menu_step(
    client: BridgeClient, state: MenuState, character: str, profile: int, picked: bool
) -> bool:
    """Click once on a menu screen; returns whether the character is now picked."""
    screen, options = state.menu_screen, state.options
    if screen == "main":
        _click(client, "continue" if "continue" in options else "singleplayer")
    elif screen == "singleplayer":
        _click(client, "standard")
    elif screen == "profile_select":
        _click(client, f"profile_{profile}")
    elif screen == "character_select":
        if not picked:
            _click(client, character)
            return True
        _click(client, "embark" if "embark" in options else "confirm")
        return True
    elif screen in _POPUP_SCREENS or "back" in options:
        _dismiss(client, state)
    else:
        raise MenuError(f"unknown menu screen {screen!r} with options {options}")
    return False


def _dismiss(client: BridgeClient, state: MenuState) -> None:
    """Press the first ``_DISMISS`` button the popup offers."""
    choice = next((o for o in _DISMISS if o in state.options), None)
    if choice is None:
        raise MenuError(f"popup {state.menu_screen!r} has no dismiss button among {state.options}")
    _click(client, choice)


def _click(client: BridgeClient, option: str) -> None:
    """Send one ``menu_select``; the next ``wait_stable`` reads where it led."""
    try:
        client.act(MenuSelect(option=option), timeout=MENU_TIMEOUT)
    except BridgeTimeout:
        # A click that starts a run leaves the game on a loading screen for longer than the menu
        # timeout; the caller's ``wait_stable`` has the full timeout for that.
        pass
    except BridgeError as error:
        # Not a crash: the screen may have moved on, so ``start_run`` re-reads it and counts.
        raise _ClickRejected(str(error)) from error
