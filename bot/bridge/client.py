"""HTTP client for the STS2MCP bridge: read a state, send one action, wait for the next stable one.

This is the only code that talks to the live game (CLAUDE.md, "Conventions"). It sits between the
agents and the mod: ``act`` POSTs an action, then polls the state until it is both *stable* (not a
transitional screen, see ``is_stable``) and *different* from before. A POST answering ``ok`` does
not prove the action worked (docs/BRIDGE.md), so the client re-reads and reports ``changed``.
"""

from __future__ import annotations

import http.client
import json
import time
import urllib.error
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any, Protocol

from bot.bridge.actions import Action, ChooseMapNode, EndTurn, Proceed
from bot.bridge.state import GameState, parse_state
from bot.game_version import read_game_version

BASE_URL = "http://localhost:15526"
STATE_PATH = "/api/v1/singleplayer"
PROFILES_PATH = "/api/v1/profiles"
COMPENDIUM_PATH = "/api/v1/compendium"
PROFILE_PATH = "/api/v1/profile"
COMBAT_SNAPSHOT_PATH = "/api/v1/combat_snapshot"


@dataclass(frozen=True)
class CompendiumIds:
    """The IDs the active profile has discovered, trimmed from ``/api/v1/compendium``.

    The full response carries save-folder paths that include the Steam account ID, so only these
    fields are ever kept, logged or recorded (docs/BRIDGE.md).
    """

    profile_id: int
    card_ids: frozenset[str]
    relic_ids: frozenset[str]
    potion_ids: frozenset[str]  # ``potion_lab``; it includes the mock potion (``ModelDb.cs:229``)


class BridgeError(Exception):
    """The bridge answered an action with ``status: error``."""


class BridgeTimeout(Exception):
    """The game never reached a stable state within the timeout."""


class BridgeUnavailable(BridgeError, ConnectionError):
    """Nothing answers on the bridge's port: the game is closed or starting, or the mod is off.

    Also a ``ConnectionError``, so the live tests and tools that skip or report on "bridge not
    reachable" keep working without knowing this class.
    """


class TransientBridgeError(ConnectionError):
    """A read failed in a way that usually clears by itself, so polling loops try again.

    The mod answers HTTP 500 with ``{"error": ...}`` when building a state throws, for example in
    the middle of a room change (``McpMod.cs:411-424``), and 409 in a multiplayer run
    (``McpMod.cs:202-207``). A timed-out or dropped read is the same kind of hiccup.
    """


class Transport(Protocol):
    """The two HTTP calls the client needs; tests replace it with a fake."""

    def get(self, path: str) -> dict[str, Any]:
        """GET ``path`` and return the parsed JSON body."""
        ...

    def post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        """POST ``body`` as JSON to ``path`` and return the parsed JSON response."""
        ...


class UrllibTransport:
    """``Transport`` over the standard library, so the bridge client adds no HTTP dependency."""

    def __init__(self, base_url: str = BASE_URL, request_timeout: float = 10.0):
        """Create a transport for the bridge at ``base_url``."""
        self.base_url = base_url
        self.request_timeout = request_timeout

    def get(self, path: str) -> dict[str, Any]:
        """GET ``path`` and return the parsed JSON body.

        Raises:
            TransientBridgeError: HTTP 5xx or 409, a timeout, a dropped or cut-off read.
            BridgeUnavailable: The connection was refused or the host is unreachable.
        """
        try:
            with urllib.request.urlopen(self.base_url + path, timeout=self.request_timeout) as resp:
                return json.load(resp)
        except urllib.error.HTTPError as err:
            if err.code >= 500 or err.code == 409:
                raise TransientBridgeError(f"HTTP {err.code} from GET {path}") from err
            raise
        except urllib.error.URLError as err:
            if isinstance(err.reason, TimeoutError):
                raise TransientBridgeError(f"GET {path} timed out") from err
            raise BridgeUnavailable(
                f"cannot reach the bridge at {self.base_url}; is the game running with the mod? "
                f"({err.reason})"
            ) from err
        except (TimeoutError, ConnectionResetError, http.client.HTTPException):
            raise TransientBridgeError(f"GET {path} was cut off") from None
        except json.JSONDecodeError as err:
            raise TransientBridgeError(f"GET {path} returned a partial body") from err

    def post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        """POST ``body`` as JSON. The bridge reports failures in the body, so HTTP 4xx is parsed."""
        request = urllib.request.Request(
            self.base_url + path,
            data=json.dumps(body).encode(),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(request, timeout=self.request_timeout) as resp:
                return json.load(resp)
        except urllib.error.HTTPError as err:
            return json.loads(err.read() or b'{"status": "error", "error": "empty response"}')


def _option_name(option: Any) -> str:
    """Name of a menu option, which the mod sends as a string or as ``{"name", "enabled"}``."""
    return str(option["name"] if isinstance(option, dict) else option)


def _option_enabled(option: Any) -> bool:
    """Whether a menu option is enabled; plain-string options always are."""
    return bool(option.get("enabled", True)) if isinstance(option, dict) else True


def _shop_ready(shop: dict[str, Any]) -> bool:
    """A shop body the agent may act on: loaded and not busy (a mod without ``busy`` is fine)."""
    return "error" not in shop and not shop.get("busy")


def is_stable(raw: dict[str, Any]) -> bool:
    """Whether a raw state is a settled screen the agent may act on.

    Encodes the transitional states listed in docs/BRIDGE.md: ``unknown``; combat with no
    ``battle`` section or outside the play phase (enemy turn, animations); a map with no next
    options; an event with no options; a rest site with neither options nor a way to proceed; a
    treasure chest with no relics and no way to proceed (still opening); a character select
    whose ``embark`` button is not enabled (picking a character or loading a run); a main menu
    whose buttons are not there yet; a shop or Fake Merchant whose inventory is not ready (the mod
    sends ``error`` and a bare ``can_proceed``, and leaving then would skip the shop) or busy
    (Lord's Parasol is buying the whole stock with the inventory's input blocked, and ``proceed``
    is refused until it ends: live, step 3.2, 26 refusals in 2 s); a hand
    select whose combat state is unavailable; a state the game's action executor is still working
    on (``actions_running``: a played card's effects, a potion's power or a draw can land after the
    bridge already answered, step 4.5c); and a body with no ``state_type`` (the mod's error reply).
    A choice screen counts as idle: an action paused for a player choice leaves the executor
    with nothing ready. A mod that does not send ``actions_running`` is treated as idle.
    """
    state_type = raw.get("state_type")
    if state_type is None or state_type == "unknown":
        return False
    if raw.get("actions_running"):
        return False
    if state_type in ("monster", "elite", "boss"):
        battle = raw.get("battle")
        return bool(battle) and bool(battle.get("is_play_phase"))
    if state_type == "menu" and raw.get("menu_screen") == "character_select":
        enabled = {_option_name(o) for o in raw.get("options") or [] if _option_enabled(o)}
        return bool(enabled & {"embark", "confirm"})
    if state_type == "menu" and raw.get("menu_screen") == "main":
        return bool(raw.get("options"))
    if state_type == "shop":
        return _shop_ready(raw.get("shop") or {})
    if state_type == "fake_merchant":
        return _shop_ready((raw.get("fake_merchant") or {}).get("shop") or {})
    if state_type == "hand_select":
        return "error" not in (raw.get("battle") or {})
    if state_type == "map":
        return bool((raw.get("map") or {}).get("next_options"))
    if state_type == "event":
        return bool((raw.get("event") or {}).get("options"))
    if state_type == "rest_site":
        site = raw.get("rest_site") or {}
        return bool(site.get("options")) or bool(site.get("can_proceed"))
    if state_type == "treasure":
        chest = raw.get("treasure") or {}
        return bool(chest.get("relics")) or bool(chest.get("can_proceed"))
    return True


# Actions that always move the game on, but right after them the game can still report the old
# screen or round, slightly changed (found live in step 1.2). A change alone does not mean the
# action has finished, so these must also advance: leave the screen, or start a new combat round.
_LEAVES_SCREEN = (ChooseMapNode, Proceed)


def _advanced(action: Action, before: dict[str, Any], raw: dict[str, Any]) -> bool:
    """Whether ``raw`` is past ``before`` in the way ``action`` must cause.

    Actions that stay on the same screen (play_card, claim_reward, ...) have no such condition.
    """
    left = raw.get("state_type") != before.get("state_type")
    if isinstance(action, _LEAVES_SCREEN):
        return left
    if isinstance(action, EndTurn):
        round_before = (before.get("battle") or {}).get("round", 0)
        round_after = (raw.get("battle") or {}).get("round", 0)
        return left or round_after > round_before
    return True


@dataclass(frozen=True)
class StepResult:
    """Outcome of one action: the bridge's reply, the state after it, and whether it changed."""

    response: dict[str, Any]
    state: GameState
    changed: bool


class BridgeClient:
    """Reads state and performs actions against a running game."""

    def __init__(
        self,
        transport: Transport | None = None,
        poll_interval: float = 0.1,
        timeout: float = 30.0,
        clock: Callable[[], float] = time.monotonic,
        sleep: Callable[[float], None] = time.sleep,
    ):
        """Create a client. ``clock`` and ``sleep`` are injectable so tests need no real waiting."""
        self.transport = transport or UrllibTransport()
        self.poll_interval = poll_interval
        self.timeout = timeout
        self._clock = clock
        self._sleep = sleep

    def now(self) -> float:
        """The client clock in seconds; loops outside the client use it so tests can fake time."""
        return self._clock()

    def pause(self, seconds: float) -> None:
        """Sleep through the client's injectable ``sleep``."""
        self._sleep(seconds)

    def get_raw_state(self) -> dict[str, Any]:
        """The current state as raw JSON, for logging."""
        return self.transport.get(STATE_PATH)

    def get_state(self) -> GameState:
        """The current state, typed. It may be transitional; use ``wait_stable`` to settle."""
        return parse_state(self.get_raw_state())

    def game_version(self) -> str:
        """The installed game version, to tag logs and results with."""
        return read_game_version()

    def wait_stable(self) -> GameState:
        """Poll until the state is stable. Raises ``BridgeTimeout`` if it never is."""
        return parse_state(self.wait_stable_raw())

    def wait_stable_raw(self) -> dict[str, Any]:
        """Like ``wait_stable`` but return the raw JSON.

        The run logger (step 1.4) keeps exactly what the agent was shown. Raises
        ``BridgeTimeout`` if the game never settles.
        """
        deadline = self._clock() + self.timeout
        while True:
            raw, failure = self._try_get_raw()
            if raw is not None and is_stable(raw):
                return raw
            if self._clock() >= deadline:
                raise BridgeTimeout(self._no_stable_message(raw, failure))
            self._sleep(self.poll_interval)

    def _try_get_raw(self) -> tuple[dict[str, Any] | None, TransientBridgeError | None]:
        """One read that turns a transient failure into a value, so loops can keep polling."""
        try:
            return self.get_raw_state(), None
        except TransientBridgeError as failure:
            return None, failure

    @staticmethod
    def _no_stable_message(raw: dict[str, Any] | None, failure: TransientBridgeError | None) -> str:
        """The ``BridgeTimeout`` text: the last screen seen, or the read error if none was."""
        if raw is None:
            return f"no stable state, the bridge kept failing: {failure}"
        return f"no stable state, last state_type={raw.get('state_type')!r}"

    def current_profile_id(self) -> int:
        """The profile slot the game has loaded, so a bot never plays on the user's own save."""
        return int(self.transport.get(PROFILES_PATH)["current_profile_id"])

    def act(self, action: Action, timeout: float | None = None) -> StepResult:
        """Send one action and return the next stable state.

        The state counts as the result once it is stable, differs from before, has advanced as the
        action requires (see ``_advanced``) and has been read twice in a row without changing.
        Raises ``BridgeError`` if the bridge rejects the action and ``BridgeTimeout`` if the game
        never settles. If the bridge says ``ok`` but nothing settled differently by the deadline,
        returns ``changed=False`` and lets the agent decide (a full-potion claim and a stuck card
        selection behave this way). ``timeout`` overrides the client's for this call: menu clicks
        that leave the state as it was (picking a character) should not wait the full default.
        """
        deadline = self._clock() + (self.timeout if timeout is None else timeout)
        before = self._read_before(deadline)
        response = self.transport.post(STATE_PATH, action.to_payload())
        if response.get("status") != "ok":
            raise BridgeError(response.get("error") or response.get("message") or str(response))
        previous: dict[str, Any] | None = None
        while True:
            raw, failure = self._try_get_raw()
            if raw is None:
                if self._clock() >= deadline:
                    raise BridgeTimeout(self._no_stable_message(raw, failure))
                previous = None
                self._sleep(self.poll_interval)
                continue
            stable = is_stable(raw)
            moved = raw != before and _advanced(action, before, raw)
            if stable and moved and raw == previous:
                return StepResult(response, parse_state(raw), changed=True)
            if self._clock() >= deadline:
                if stable:
                    return StepResult(response, parse_state(raw), changed=moved)
                raise BridgeTimeout(self._no_stable_message(raw, None))
            previous = raw
            self._sleep(self.poll_interval)

    def _read_before(self, deadline: float) -> dict[str, Any]:
        """The state to compare an action's result with, retrying transient read errors."""
        while True:
            raw, failure = self._try_get_raw()
            if raw is not None:
                return raw
            if self._clock() >= deadline:
                raise BridgeTimeout(self._no_stable_message(raw, failure))
            self._sleep(self.poll_interval)

    def get_discovered_event_ids(self) -> frozenset[str]:
        """The event and ancient IDs the active profile has *seen* (read only).

        This is what the profile has met, not the whole game: ``unlock all`` does not discover
        events, so a profile that played little lists few. Extractor tests use it as a subset check
        (step 2.3c). The response also carries save-folder paths that include the Steam account ID,
        so only the ID list is ever returned.

        Raises:
            BridgeError: The bridge answered with an error instead of a profile.
        """
        raw = self.transport.get(PROFILE_PATH)
        if "error" in raw:
            raise BridgeError(f"profile unavailable: {raw['error']}")
        return frozenset(raw["discovered_events"])

    def get_compendium(self) -> CompendiumIds:
        """The card, relic and potion IDs the active profile has discovered (read only).

        On a profile where ``unlock all`` was used this is every card, relic and potion in the game,
        which the extractor tests compare against (steps 2.2 and 2.3b). IDs have no ``CARD.``,
        ``RELIC.`` or ``POTION.`` prefix.

        Raises:
            BridgeError: The bridge answered with an error instead of a compendium.
        """
        raw = self.transport.get(COMPENDIUM_PATH)
        if "error" in raw:
            raise BridgeError(f"compendium unavailable: {raw['error']}")
        sections = raw.get("sections")
        if not isinstance(sections, dict):
            raise BridgeError(
                "compendium response has no 'sections'; did a patch change its shape?"
            )
        return CompendiumIds(
            profile_id=int(raw["profile_id"]),
            card_ids=frozenset(sections["card_library"]["discovered_ids"]),
            relic_ids=frozenset(sections["relic_collection"]["discovered_ids"]),
            potion_ids=frozenset(sections["potion_lab"]["discovered_ids"]),
        )

    def combat_snapshot(self) -> dict[str, Any] | None:
        """What the mod captured when the current fight was set up (step 4.5a), or ``None``.

        The snapshot holds the run's RNG streams, the deck in order, the relics and the monsters,
        which the state never shows; the simulator's differential test replays a fight from it.
        ``None`` means the mod has no snapshot: it is an older build (HTTP 404) or no fight has
        started since the game did. The caller compares ``combat_seq`` with the state's
        ``player.debug.combat_seq`` to be sure it is the fight it is looking at.
        """
        try:
            raw = self.transport.get(COMBAT_SNAPSHOT_PATH)
        except urllib.error.HTTPError as err:
            if err.code == 404:
                return None
            raise
        return None if "error" in raw else raw
