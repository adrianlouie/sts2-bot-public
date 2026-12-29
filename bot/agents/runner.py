"""Play one run: read the state, ask an agent for an action, send it, repeat until game over.

Sits in the middle of the data flow (bridge <-> agent): it is the loop every agent shares. It
holds no policy. It enforces the step 1.3 contract: no stuck state and no invalid action. An
action the bridge rejects is recorded and the run goes on; a run that stops making progress
raises ``StuckError`` so a caller never hangs on a live game. Two things that are not decisions are
handled here, not by the agent: a screen that is settled but has no action yet (a list that is
still filling in) is re-read for a grace period, and a popup that opens mid-run is dismissed
(``bot.bridge.menu.dismiss_popup``).
"""

from __future__ import annotations

import time
from dataclasses import dataclass, field
from typing import Any, Protocol

from bot.bridge.actions import (
    Action,
    CancelBundleSelection,
    CancelSelection,
    CombatConfirmSelection,
    CombatSelectCard,
    ConfirmBundleSelection,
    ConfirmSelection,
    SelectBundle,
    SelectCard,
)
from bot.bridge.client import BridgeClient, BridgeError
from bot.bridge.legal import legal_actions
from bot.bridge.menu import MenuError, dismiss_popup
from bot.bridge.state import GameOverState, GameState, MenuState, is_victory_event, parse_state
from bot.runlog import RunLogger, combat_seq_of

# Selection screens answer within a second or two or not at all (a wedged screen, docs/BRIDGE.md),
# so an action there should not wait out the client's 30 s, which an enemy turn needs.
_SELECTION_ACTIONS = (
    SelectCard,
    CombatSelectCard,
    SelectBundle,
    ConfirmSelection,
    CombatConfirmSelection,
    ConfirmBundleSelection,
    CancelSelection,
    CancelBundleSelection,
)
SELECTION_TIMEOUT = 5.0

# Seconds a settled screen may offer no action before the run is called stuck. Rewards, shop and
# select screens can report an empty list for a moment while the game fills it in.
EMPTY_GRACE = 5.0


class Agent(Protocol):
    """Anything that can pick one of the legal actions."""

    def choose(self, state: GameState, actions: list[Action]) -> Action:
        """Return one element of ``actions``."""
        ...


class StuckError(Exception):
    """The run stopped making progress: no legal action, too many no-ops, or too many steps."""


@dataclass
class RunResult:
    """What one run did: how far it got, and every action the game refused or ignored."""

    reached_game_over: bool
    character: str | None
    act: int | None
    floor: int | None
    message: str
    steps: int
    unchanged_actions: int
    invalid_actions: list[str] = field(default_factory=list)
    seconds: float = 0.0
    log_path: str | None = None
    # The mod's game-over message is always "Run ended." and a won run also ends at 0 HP: after
    # the Act 3 boss the game shows the Architect event and kills the player (a feature in
    # development). So a win is "the Architect event was seen" (``bot.bridge.state.
    # is_victory_event``), not the player's HP. The earlier rule, a living player at game over,
    # called the first win a loss (step 3.2, seed 516).
    won: bool | None = None


def play_run(
    client: BridgeClient,
    agent: Agent,
    max_steps: int = 5000,
    max_stuck: int = 25,
    log: RunLogger | None = None,
    empty_grace: float = EMPTY_GRACE,
) -> RunResult:
    """Play from the current in-run state to the game-over screen.

    ``max_stuck`` counts consecutive actions that were rejected or changed nothing; any action
    that moves the game resets it. The game-over screen is not clicked away: ``start_run`` does
    that, so the caller sees the final state. With ``log``, every step is recorded with the raw
    state the agent saw (step 1.4); the caller owns the logger's context, which writes the
    ``run_end`` line if this raises. A screen with no legal action is re-read for ``empty_grace``
    seconds before it counts as stuck. A popup that opens mid-run is dismissed and counted as a
    step, but is not logged because no agent chose it.

    Raises:
        StuckError: No legal action on a settled screen for ``empty_grace`` seconds, a menu
            screen that is not a popup, ``max_stuck`` consecutive no-ops, or ``max_steps`` actions
            without reaching game over.
        BridgeTimeout: The game never settled (from ``BridgeClient``).
    """
    started = time.monotonic()
    steps = unchanged = stuck = 0
    invalid: list[str] = []
    empty_since: float | None = None
    victory = False
    logged_fights: set[int] = set()
    while steps < max_steps:
        raw = client.wait_stable_raw()
        state = parse_state(raw)
        if log is not None:
            _log_new_fight(client, log, raw, logged_fights)
        victory = victory or is_victory_event(state)
        if isinstance(state, GameOverState):
            result = _result(state, steps, unchanged, invalid, started, victory)
            if log is not None:
                result.log_path = str(log.path)
                log.end(result, raw)
            return result
        actions = legal_actions(state)
        if not actions and isinstance(state, MenuState):
            try:
                dismiss_popup(client, state)
            except MenuError as error:
                raise StuckError(f"{error} (after {steps} steps)") from error
            steps += 1
            continue
        if not actions:
            empty_since = client.now() if empty_since is None else empty_since
            if client.now() - empty_since >= empty_grace:
                raise StuckError(f"no legal action on {state.state_type!r} after {steps} steps")
            client.pause(client.poll_interval)
            continue
        empty_since = None
        chosen_at = time.monotonic()
        action = agent.choose(state, actions)
        acting_at = time.monotonic()
        steps += 1
        error_text: str | None = None
        try:
            timeout = SELECTION_TIMEOUT if isinstance(action, _SELECTION_ACTIONS) else None
            changed = client.act(action, timeout=timeout).changed
        except BridgeError as error:
            error_text = str(error)
            invalid.append(f"{action.to_payload()}: {error}")
            changed = False
        if log is not None:
            done = time.monotonic()
            log.step(
                raw, actions, action, changed, error_text, acting_at - chosen_at, done - acting_at
            )
        if changed:
            stuck = 0
        else:
            unchanged += 1
            stuck += 1
            if stuck >= max_stuck:
                raise StuckError(f"{stuck} actions in a row changed nothing, last {action!r}")
    raise StuckError(f"no game over after {max_steps} steps")


def _log_new_fight(
    client: BridgeClient, log: RunLogger, raw: dict[str, Any], logged: set[int]
) -> None:
    """On the first state of a fight, log the mod's snapshot of it (step 4.5a).

    The snapshot is only the right one if its ``combat_seq`` is the state's; any other (an older
    mod, or a fight that already ended) is logged as ``None`` so the exporter skips that fight
    with a reason instead of replaying the wrong one.
    """
    seq = combat_seq_of(raw)
    if seq is None or seq in logged:
        return
    logged.add(seq)
    snapshot = client.combat_snapshot()
    if snapshot is not None and snapshot.get("combat_seq") != seq:
        snapshot = None
    log.combat_start(seq, snapshot)


def _result(
    state: GameOverState,
    steps: int,
    unchanged: int,
    invalid: list[str],
    started: float,
    victory: bool,
) -> RunResult:
    """Summarise a finished run from its game-over state."""
    player = state.player
    return RunResult(
        reached_game_over=True,
        character=player.character if player else None,
        act=state.run.act if state.run else None,
        floor=state.run.floor if state.run else None,
        message=state.game_over.message if state.game_over else "",
        steps=steps,
        unchanged_actions=unchanged,
        invalid_actions=invalid,
        seconds=round(time.monotonic() - started, 1),
        won=victory,
    )
