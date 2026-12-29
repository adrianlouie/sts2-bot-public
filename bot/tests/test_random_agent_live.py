"""Step 1.3 acceptance test: live Ironclad runs reach game over, nothing stuck or invalid.

Step 1.4 adds that each run leaves a log that reloads and ends at the game-over screen.

Takes over the running game, so it only runs when asked: ``STS2_LIVE_RUNS=10 uv run pytest -m live
bot/tests/test_random_agent_live.py``. The game must be running with the bridge on the bot profile,
with Instant Mode on.
"""

import os
import urllib.error
from pathlib import Path

import pytest

from bot.agents.random_agent import run_many
from bot.bridge.client import BridgeClient, UrllibTransport
from bot.runlog import load_run

pytestmark = pytest.mark.live

RUNS = int(os.environ.get("STS2_LIVE_RUNS", "0"))


@pytest.mark.skipif(RUNS == 0, reason="set STS2_LIVE_RUNS=10 to play live runs")
def test_random_agent_plays_whole_ironclad_runs_with_no_stuck_state_or_invalid_action(tmp_path):
    client = BridgeClient(transport=UrllibTransport(request_timeout=30.0))
    try:
        client.get_state()
    except (urllib.error.URLError, ConnectionError, TimeoutError):
        pytest.skip("game not running with the STS2MCP bridge")
    results = run_many(client, runs=RUNS, seed=0, character="IRONCLAD", log_dir=tmp_path)
    assert len(results) == RUNS
    for result in results:
        assert result.reached_game_over
        assert result.character == "The Ironclad"
        assert result.invalid_actions == []
        run = load_run(Path(result.log_path))  # step 1.4: every run leaves a reloadable log
        assert run.complete and run.end["error"] is None
        assert run.end["final_state"]["state_type"] == "game_over"
        assert run.end["act"] is not None and run.end["floor"] is not None
        assert len(run.steps) == result.steps
