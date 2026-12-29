"""Record the discovered card, relic, potion and event IDs from the live bridge as a fixture.

Sits at the edge of the data flow (game -> bridge -> fixture): it only reads. The extractor tests
(step 2.2) compare ``data/<version>/cards.json`` and ``relics.json`` against what the game's own
compendium reports. The full ``/api/v1/compendium`` response contains save-folder paths with the
Steam account ID, so this keeps **only** the profile ID and the four ID lists
(``BridgeClient.get_compendium``), never the raw response.

Use a profile where ``unlock all`` was run (the bot's profile 2, docs/BRIDGE.md); a partly unlocked
profile discovers fewer items than exist, so the tool refuses a profile with no discoveries.

It goes in the ``extract/`` subfolder because the bridge tests treat every JSON file directly in
``fixtures/<version>/`` as a recorded game state.

Usage: ``uv run python -m bot.tools.record_compendium``
"""

import json
import sys
import urllib.error
from pathlib import Path

from bot.bridge.client import BridgeClient, BridgeError, CompendiumIds, UrllibTransport
from bot.game_version import read_game_version
from bot.tools.record_fixture import FIXTURES_ROOT

FIXTURE_NAME = "compendium_ids.json"


def record(
    ids: CompendiumIds, event_ids: frozenset[str], version: str, root: Path = FIXTURES_ROOT
) -> Path:
    """Write ``ids`` as ``<root>/<version>/extract/compendium_ids.json`` and return the path.

    Raises:
        ValueError: The profile has discovered no cards, relics, potions or events, so the
            fixture would be useless as a reference.
    """
    if not ids.card_ids or not ids.relic_ids or not ids.potion_ids:
        raise ValueError("profile has discovered no cards, relics or potions; run `unlock all`")
    if not event_ids:
        raise ValueError("profile has discovered no events; play a run on it first")
    path = root / version / "extract" / FIXTURE_NAME
    path.parent.mkdir(parents=True, exist_ok=True)
    body = {
        "game_version": version,
        "profile_id": ids.profile_id,
        "card_ids": sorted(ids.card_ids),
        "relic_ids": sorted(ids.relic_ids),
        "potion_ids": sorted(ids.potion_ids),
        "event_ids": sorted(event_ids),
    }
    path.write_text(json.dumps(body, indent=1) + "\n")
    return path


def main() -> int:
    """Command-line entry point. Returns the process exit code."""
    try:
        client = BridgeClient(transport=UrllibTransport())
        ids = client.get_compendium()
        events = client.get_discovered_event_ids()
        path = record(ids, events, read_game_version())
    except urllib.error.HTTPError as error:
        print(f"error: the bridge answered HTTP {error.code}", file=sys.stderr)
        return 1
    except (urllib.error.URLError, ConnectionError, TimeoutError) as error:
        print(f"error: cannot reach the bridge: {error}", file=sys.stderr)
        return 1
    except (BridgeError, ValueError, FileNotFoundError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    print(
        f"saved {path} ({len(ids.card_ids)} cards, {len(ids.relic_ids)} relics, "
        f"{len(ids.potion_ids)} potions, {len(events)} events)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
