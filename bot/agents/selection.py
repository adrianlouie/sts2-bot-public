"""The pick-until-confirm sequence of card-selection screens, shared by every agent (step 3.2).

Sits in the agent layer (state -> legal actions -> agent -> action). ``select_card`` is a toggle
and ``card_select`` does not report which cards are selected, so clicking freely wedged an enchant
screen live (step 1.3, docs/BRIDGE.md): the preview was open and extra toggles left confirm doing
nothing. ``SelectionDriver`` therefore remembers its own picks on a screen: it picks cards (never
one twice) until it has as many as the prompt asks for and confirm is offered, confirms, and if
that changed nothing re-toggles its first pick before confirming again, the sequence that
unwedged the live game.

What differs between agents is only *which* card to pick, so that is a callback: the random agent
passes a seeded ``rng.choice``, the heuristic one a scorer.
"""

from __future__ import annotations

import re
from collections.abc import Callable

from bot.bridge.actions import (
    Action,
    CombatConfirmSelection,
    CombatSelectCard,
    ConfirmBundleSelection,
    ConfirmSelection,
    SelectBundle,
    SelectCard,
)
from bot.bridge.state import GameState

PICKS = (SelectCard, CombatSelectCard, SelectBundle)
CONFIRMS = (ConfirmSelection, CombatConfirmSelection, ConfirmBundleSelection)

Picker = Callable[[GameState, list[Action]], Action]

# "Choose 3 cards to Enchant." needs exactly three toggles, and the screen shows confirm as enabled
# before the first (live, step 3.2): confirming early does nothing, forever. "Choose up to 3 cards"
# and "Choose a card" need one pick, so only "Choose <number>" counts.
_REQUIRED = re.compile(r"\bchoose (\d+)\b", re.IGNORECASE)


def required_picks(prompt: str) -> int:
    """How many cards the screen with this ``prompt`` needs toggled before confirm works (>= 1)."""
    match = _REQUIRED.search(prompt)
    return max(1, int(match.group(1))) if match else 1


def is_selection(actions: list[Action]) -> bool:
    """Whether ``actions`` belong to a card-selection screen (they offer a card to toggle)."""
    return any(isinstance(a, PICKS) for a in actions)


def prompt_of(state: GameState) -> str:
    """The prompt text of a selection screen, to tell one selection from the next."""
    for name in ("card_select", "hand_select", "bundle_select"):
        screen = getattr(state, name, None)
        if screen is not None:
            return screen.prompt or ""
    return ""


def _preview_showing(state: GameState) -> bool:
    """Whether the selection screen is already showing its confirm preview."""
    for name in ("card_select", "bundle_select"):
        screen = getattr(state, name, None)
        if screen is not None:
            return bool(screen.preview_showing)
    return False


class SelectionDriver:
    """Drives one selection screen at a time; create one per agent and call ``choose``."""

    def __init__(self) -> None:
        """Start with no screen in progress."""
        self._screen: tuple[str, str] | None = None
        self._picked: list[Action] = []
        self._just_confirmed = False

    def reset(self) -> None:
        """Forget the screen in progress (the agent left the selection screens)."""
        self._screen = None

    def choose(self, state: GameState, actions: list[Action], pick: Picker) -> Action:
        """The next action on a selection screen; ``actions`` must hold a pick (``is_selection``).

        ``pick`` is called with only the picks not made yet (all of them if every one has been
        made) and returns one of them.
        """
        key = (state.state_type, prompt_of(state))
        if key != self._screen:
            self._screen, self._picked, self._just_confirmed = key, [], False
        picks = [a for a in actions if isinstance(a, PICKS)]
        confirms = [a for a in actions if isinstance(a, CONFIRMS)]
        required = min(required_picks(key[1]), len(picks))
        # The game shows its own preview once the last card is picked; only the preview's confirm
        # works, and toggling now would deselect (docs/BRIDGE.md, enchant wedge).
        if _preview_showing(state) and confirms and not self._just_confirmed:
            self._just_confirmed = True
            return confirms[0]
        if len(self._picked) >= required and confirms:
            if self._just_confirmed:  # we are still here, so the last confirm did nothing
                self._just_confirmed = False
                if required == 1:  # the sequence that unwedged the 1.3 enchant screen
                    return self._picked[0]
                # With several picks needed a re-toggle would deselect one: pick another card.
            else:
                self._just_confirmed = True
                return confirms[0]
        fresh = [a for a in picks if a not in self._picked] or picks
        choice = pick(state, fresh)
        self._picked.append(choice)
        return choice
