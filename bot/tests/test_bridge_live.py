"""Read-only smoke test against the running game. Skipped when the bridge does not answer."""

import urllib.error

import pytest

from bot.bridge.client import BridgeClient, UrllibTransport

pytestmark = pytest.mark.live


def test_live_state_parses_into_a_typed_state():
    client = BridgeClient(transport=UrllibTransport())
    try:
        state = client.get_state()
    except (urllib.error.URLError, ConnectionError, TimeoutError):
        pytest.skip("game not running with the STS2MCP bridge")
    assert state.state_type
