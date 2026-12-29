from pathlib import Path

from bot.agents.runner import StuckError
from bot.bridge.actions import ChooseMapNode, ClaimReward, EndTurn, Proceed
from bot.runlog import RunLogger, load_run
from bot.tests.scripted import raw_fixture
from bot.tools.runstats import format_report, summarize

VERSION = "v0.107.1"


def _log(tmp_path: Path, seed: int, steps: list, error: str | None = None) -> Path:
    """Write a run log; each step is (screen fixture, action, changed, choose_s, act_s)."""
    log = RunLogger.create(
        tmp_path, game_version=VERSION, agent="random", seed=seed, character="IRONCLAD"
    )
    try:
        with log:
            for screen, action, changed, choose_s, act_s in steps:
                log.step(raw_fixture(screen), [action], action, changed, None, choose_s, act_s)
            if error:
                raise StuckError(error)
    except StuckError:
        pass
    return log.path


def test_summary_counts_each_action_type_and_screen_reached(tmp_path):
    path = _log(
        tmp_path,
        0,
        [
            ("map", ChooseMapNode(index=0), True, 0.001, 1.0),
            ("rewards", ClaimReward(index=0), True, 0.001, 0.2),
            ("rewards", Proceed(), True, 0.001, 0.4),
        ],
    )
    stats = summarize([load_run(path)])
    assert stats.runs == 1
    assert stats.actions["choose_map_node"].count == 1
    assert stats.actions["claim_reward"].count == 1
    assert stats.screens == {"map": 1, "rewards": 2}


def test_summary_reports_median_and_p90_of_bridge_time_per_action_type(tmp_path):
    steps = [("map", ChooseMapNode(index=0), True, 0.0, float(t)) for t in range(1, 11)]
    stats = summarize([load_run(_log(tmp_path, 0, steps))])
    timing = stats.actions["choose_map_node"]
    assert timing.act_median == 5.5
    assert timing.act_p90 == 9.1


def test_summary_counts_unchanged_actions_and_runs_that_ended_in_error(tmp_path):
    steps = [
        ("map", ChooseMapNode(index=0), False, 0.0, 5.0),
        ("map", ChooseMapNode(index=0), True, 0.0, 1.0),
    ]
    good = _log(tmp_path, 0, steps)
    bad = _log(tmp_path, 1, steps, error="25 actions in a row changed nothing")
    stats = summarize([load_run(good), load_run(bad)])
    assert stats.actions["choose_map_node"].unchanged == 2
    assert stats.errors == ["StuckError: 25 actions in a row changed nothing"]


def test_summary_of_no_runs_is_empty_and_the_report_still_renders():
    stats = summarize([])
    assert stats.runs == 0
    assert "0 runs" in format_report(stats)


def test_report_lists_every_action_type_with_its_timing(tmp_path):
    path = _log(
        tmp_path,
        0,
        [
            ("map", EndTurn(), True, 0.0, 6.0),
            ("map", ChooseMapNode(index=0), True, 0.0, 1.0),
        ],
    )
    report = format_report(summarize([load_run(path)]))
    assert "end_turn" in report
    assert "choose_map_node" in report
    assert "6.00" in report
