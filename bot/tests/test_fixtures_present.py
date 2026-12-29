import json

import pytest

from bot.game_version import read_game_version
from bot.tools.record_fixture import FIXTURES_ROOT, OPTIONAL_SCREENS, REQUIRED_SCREENS

# The version the fixtures were recorded on. Hard-coded on purpose: when the game patches, the
# fixtures are stale until re-recorded, and this test must not silently follow the new version.
TARGET_VERSION = "v0.111.1"
FIXTURE_DIR = FIXTURES_ROOT / TARGET_VERSION


def _load(screen: str) -> dict:
    return json.loads((FIXTURE_DIR / f"{screen}.json").read_text())


@pytest.mark.parametrize("screen", sorted(REQUIRED_SCREENS))
def test_every_screen_type_has_a_fixture(screen):
    path = FIXTURE_DIR / f"{screen}.json"
    assert path.is_file(), f"missing fixture {path}: record it with bot.tools.record_fixture"
    assert _load(screen)["state_type"] in REQUIRED_SCREENS[screen]


@pytest.mark.parametrize("screen", sorted(OPTIONAL_SCREENS))
def test_optional_fixture_if_present_has_matching_state_type(screen):
    if not (FIXTURE_DIR / f"{screen}.json").is_file():
        pytest.skip(f"no optional fixture for {screen}")
    assert _load(screen)["state_type"] in OPTIONAL_SCREENS[screen]


def test_fixtures_contain_no_steam_account_identifiers():
    """Fixtures are committed; a Steam ID or profile path in one would leak the user's account."""
    for path in FIXTURE_DIR.glob("*.json"):
        text = path.read_text()
        assert "7656119" not in text, f"Steam ID in {path.name}"
        assert "/Users/" not in text, f"home path in {path.name}"


def test_fixture_folder_matches_installed_game_when_available():
    try:
        installed = read_game_version()
    except FileNotFoundError:
        pytest.skip("game not installed (CI)")
    assert installed == TARGET_VERSION, "game patched: re-record fixtures and bump TARGET_VERSION"
