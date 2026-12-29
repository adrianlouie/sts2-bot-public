"""Acceptance test for step 2.2: extracted cards and relics match the game's own compendium.

The compendium (bridge ``/api/v1/compendium``) lists every card and relic the active profile has
discovered. On the bot's profile (``unlock all``) that is the whole game, so the extracted ID sets
must equal it exactly. Set equality is stronger than the plan's "counts match".
"""

import json
import urllib.error
from pathlib import Path

import pytest

from bot.bridge.client import BridgeClient, UrllibTransport
from bot.tools.record_fixture import FIXTURES_ROOT

# Hard-coded: the data and fixture were made on this version. A game patch must not silently
# retarget these tests (the same rule as test_fixtures_present.py).
TARGET_VERSION = "v0.111.1"
DATA_DIR = Path(__file__).resolve().parents[2] / "data" / TARGET_VERSION
FIXTURE = FIXTURES_ROOT / TARGET_VERSION / "extract" / "compendium_ids.json"
EXPECTED_CARDS = 596
EXPECTED_RELICS = 299
EXPECTED_POTIONS = 66  # the 65 real classes (one is DEPRECATED_POTION) plus the mock below
# ModelDb.AllPotionPools includes MockPotionPool (ModelDb.cs:229), so the compendium lists the mock
# potion. Mocks are test content and stay out of data/, so this is the one expected difference.
MOCK_POTION_IDS = {"MOCK_DISCARD_AND_ADD_SHIVS_POTION"}
EXPECTED_DISCOVERED_EVENTS = 59  # 57 act and shared events plus the ancients NEOW and TEZCATARA


def _extracted_ids(name: str, key: str) -> list[str]:
    return [item["id"] for item in json.loads((DATA_DIR / name).read_text())[key]]


def _assert_same(extracted: list[str], expected: set[str], kind: str, count: int) -> None:
    assert len(extracted) == len(set(extracted)), f"duplicate {kind} ids in extracted data"
    missing = sorted(expected - set(extracted))
    extra = sorted(set(extracted) - expected)
    assert not missing and not extra, f"{kind}: missing from data {missing}, not in game {extra}"
    assert len(extracted) == count


def test_extracted_card_ids_equal_compendium_discovered_cards():
    expected = set(json.loads(FIXTURE.read_text())["card_ids"])
    _assert_same(_extracted_ids("cards.json", "cards"), expected, "card", EXPECTED_CARDS)


def test_extracted_potion_ids_equal_compendium_discovered_potions():
    expected = set(json.loads(FIXTURE.read_text())["potion_ids"])
    extracted = _extracted_ids("potions.json", "potions")
    assert len(extracted) == len(set(extracted)), "duplicate potion ids in extracted data"
    missing = sorted(expected - set(extracted) - MOCK_POTION_IDS)
    extra = sorted(set(extracted) - expected)
    assert not missing and not extra, f"potion: missing from data {missing}, not in game {extra}"
    assert MOCK_POTION_IDS <= expected, "the compendium no longer lists the mock potion: update"
    assert len(extracted) == EXPECTED_POTIONS - len(MOCK_POTION_IDS)


def test_every_discovered_event_exists_in_the_data():
    """The profile lists the events and ancients it has *seen*, not the whole game: a subset check.

    ``/api/v1/profile`` ``discovered_events`` on the bot's profile is the 57 events of
    ``ModelDb.AllEvents`` plus NEOW and TEZCATARA, so a patch that adds an event the profile has not
    met does not fail this; one that renames or removes a discovered event does.
    """
    discovered = set(json.loads(FIXTURE.read_text())["event_ids"])
    extracted = set(_extracted_ids("events.json", "events"))
    assert len(discovered) == EXPECTED_DISCOVERED_EVENTS
    assert discovered <= extracted, (
        f"discovered but not extracted: {sorted(discovered - extracted)}"
    )


def test_extracted_relic_ids_equal_compendium_discovered_relics():
    expected = set(json.loads(FIXTURE.read_text())["relic_ids"])
    _assert_same(_extracted_ids("relics.json", "relics"), expected, "relic", EXPECTED_RELICS)


@pytest.mark.live
def test_live_compendium_matches_extracted_data():
    try:
        ids = BridgeClient(transport=UrllibTransport()).get_compendium()
    except (urllib.error.URLError, ConnectionError, TimeoutError):
        pytest.skip("game not running with the STS2MCP bridge")
    if ids.profile_id != 2:
        pytest.skip("not the bot's profile 2: only it has `unlock all`, others discover fewer")
    _assert_same(_extracted_ids("cards.json", "cards"), set(ids.card_ids), "card", EXPECTED_CARDS)
    _assert_same(
        _extracted_ids("relics.json", "relics"), set(ids.relic_ids), "relic", EXPECTED_RELICS
    )
    live_potions = set(ids.potion_ids) - MOCK_POTION_IDS
    assert live_potions == set(_extracted_ids("potions.json", "potions"))


@pytest.mark.live
def test_live_discovered_events_exist_in_the_data():
    try:
        discovered = BridgeClient(transport=UrllibTransport()).get_discovered_event_ids()
    except (urllib.error.URLError, ConnectionError, TimeoutError):
        pytest.skip("game not running with the STS2MCP bridge")
    extracted = set(_extracted_ids("events.json", "events"))
    assert set(discovered) <= extracted, f"not extracted: {sorted(set(discovered) - extracted)}"


def test_compendium_fixture_is_tagged_and_not_empty():
    body = json.loads(FIXTURE.read_text())
    assert body["game_version"] == TARGET_VERSION
    assert len(body["card_ids"]) == EXPECTED_CARDS
    assert len(body["relic_ids"]) == EXPECTED_RELICS
    assert len(body["potion_ids"]) == EXPECTED_POTIONS
    assert len(body["event_ids"]) == EXPECTED_DISCOVERED_EVENTS
    assert set(body) == {
        "game_version",
        "profile_id",
        "card_ids",
        "relic_ids",
        "potion_ids",
        "event_ids",
    }, "fixture must hold only IDs: the raw compendium contains the Steam account ID"
