"""Record one raw game state from the live bridge as a test fixture.

Sits at the edge of the data flow (game -> bridge -> state): it only reads. A human drives the
game to a screen, then runs this to save the STS2MCP state JSON, unmodified, under
``bot/tests/fixtures/<game-version>/<screen>.json``. Step 1.2 builds typed models from these.

This is a developer tool, so it talks to the REST API directly. Live-game *actions* still go only
through ``bot/bridge/`` (CLAUDE.md, "Conventions"); this tool never sends one.

Usage: ``uv run python -m bot.tools.record_fixture <screen>``
"""

import argparse
import json
import sys
import urllib.error
import urllib.request
from pathlib import Path

from bot.game_version import read_game_version

STATE_URL = "http://localhost:15526/api/v1/singleplayer"

FIXTURES_ROOT = Path(__file__).resolve().parent.parent / "tests" / "fixtures"

# Fixture name -> the ``state_type`` values STS2MCP may report for it. Combat has three because
# the mod names the room type (STS2MCP ``McpMod.StateBuilder.cs``, combat branch).
REQUIRED_SCREENS: dict[str, set[str]] = {
    "combat_monster": {"monster"},
    "combat_elite": {"elite"},
    "combat_boss": {"boss"},
    "hand_select": {"hand_select"},
    "rewards": {"rewards"},
    "card_reward": {"card_reward"},
    "map": {"map"},
    "event": {"event"},
    "rest_site": {"rest_site"},
    "shop": {"shop"},
    "treasure": {"treasure"},
    "game_over": {"game_over"},
}

# Screens the API has that the plan did not list. Recorded when we happen to reach them.
OPTIONAL_SCREENS: dict[str, set[str]] = {
    # Not seen in a full Act 1 on v0.107.1: the boss reward is a rare card choice and Act 2 opens
    # with an Ancient event (docs/BRIDGE.md). The API still defines the state, so keep it optional.
    "relic_select": {"relic_select"},
    "card_select": {"card_select"},
    "bundle_select": {"bundle_select"},
    "crystal_sphere": {"crystal_sphere"},
    "fake_merchant": {"fake_merchant"},
    "overlay": {"overlay"},
}

ALL_SCREENS = {**REQUIRED_SCREENS, **OPTIONAL_SCREENS}


def fetch_state(url: str = STATE_URL, timeout: float = 10.0) -> dict:
    """Fetch the current game state as parsed JSON.

    Raises:
        ConnectionError: The bridge is not reachable (game closed or mod not loaded), or it
            answered with an HTTP error status.
    """
    try:
        with urllib.request.urlopen(url, timeout=timeout) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        raise ConnectionError(f"the bridge at {url} answered HTTP {error.code}") from error
    except (urllib.error.URLError, TimeoutError) as error:
        raise ConnectionError(f"cannot reach the bridge at {url}: {error}") from error


def record(screen: str, state: dict, version: str, root: Path = FIXTURES_ROOT) -> Path:
    """Write ``state`` as the fixture for ``screen`` and return its path.

    Raises:
        ValueError: ``screen`` is unknown, or the state's ``state_type`` is not the one that
            screen should have (the game is on a different screen than the user said).
    """
    if screen not in ALL_SCREENS:
        raise ValueError(f"unknown screen {screen!r}; choose from {sorted(ALL_SCREENS)}")
    actual = state.get("state_type")
    if actual not in ALL_SCREENS[screen]:
        expected = sorted(ALL_SCREENS[screen])
        raise ValueError(f"game is on state_type {actual!r}, but {screen!r} expects {expected}")
    path = root / version / f"{screen}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(state, indent=2, ensure_ascii=False) + "\n")
    return path


def main(argv: list[str] | None = None) -> int:
    """Command-line entry point. Returns the process exit code."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("screen", nargs="?", help="fixture name, for example combat_monster")
    parser.add_argument("--list", action="store_true", help="list screens and which are recorded")
    args = parser.parse_args(argv)

    try:
        version = read_game_version()
    except FileNotFoundError as error:
        print(f"error: cannot read the game version: {error}", file=sys.stderr)
        return 1
    if args.list or args.screen is None:
        for name in ALL_SCREENS:
            done = (FIXTURES_ROOT / version / f"{name}.json").is_file()
            kind = "required" if name in REQUIRED_SCREENS else "optional"
            print(f"[{'x' if done else ' '}] {name} ({kind})")
        return 0

    try:
        state = fetch_state()
        path = record(args.screen, state, version)
    except (ConnectionError, ValueError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    print(f"saved {path} (state_type={state['state_type']})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
