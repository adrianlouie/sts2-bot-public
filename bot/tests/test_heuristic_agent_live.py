"""Live smoke test (steps 3.1, 3.2): the heuristic agent, rules included, plays whole runs.

Takes over the running game, so it only runs when asked: ``STS2_LIVE_RUNS=3 uv run pytest -m live
bot/tests/test_heuristic_agent_live.py``. The game must be running with the bridge on the bot
profile, with Instant Mode on. The win-rate comparison itself is ``bot.agents.compare``.
"""

import os
import urllib.error

import pytest

from bot.agents.compare import play_agent, summarize_logs
from bot.agents.heuristic import HeuristicAgent
from bot.bridge.client import BridgeClient, UrllibTransport
from bot.runlog import load_run

pytestmark = pytest.mark.live

RUNS = int(os.environ.get("STS2_LIVE_RUNS", "0"))


@pytest.mark.skipif(RUNS == 0, reason="set STS2_LIVE_RUNS=3 to play live runs")
def test_heuristic_agent_plays_whole_ironclad_runs_with_no_refused_play_or_end_turn(tmp_path):
    client = BridgeClient(transport=UrllibTransport(request_timeout=30.0))
    try:
        client.get_state()
    except (urllib.error.URLError, ConnectionError, TimeoutError):
        pytest.skip("game not running with the STS2MCP bridge")
    paths = play_agent(
        client,
        "heuristic-3.2",
        HeuristicAgent,
        RUNS,
        seed=0,
        character="IRONCLAD",
        log_dir=tmp_path,
    )
    assert len(paths) == RUNS
    for path in paths:
        run = load_run(path)
        assert run.complete and run.end["error"] is None
        assert run.end["final_state"]["state_type"] == "game_over"
        assert len(run.steps) == run.end["steps"]
    summary = summarize_logs("heuristic-3.2", paths)
    # A refused card play or end turn is the agent misusing the legal list; a refused potion is
    # only reported, since the state cannot say whether a potion works.
    assert summary.invalid_plays == 0
    assert summary.failed_runs == 0
