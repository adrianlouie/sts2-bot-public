"""Step 3.1 acceptance harness: play two agents on the same seeds and compare combat win rates.

The live comparison needs the game; these tests cover the counting, the report and the loop's
failure handling on logs written by ``RunLogger`` and on the scripted game.
"""

import json
from pathlib import Path

import pytest

from bot.agents.compare import (
    AgentSummary,
    Comparison,
    compare_summaries,
    format_comparison,
    play_agent,
    summarize_logs,
)
from bot.agents.random_agent import RandomAgent
from bot.agents.runner import StuckError
from bot.bridge.actions import EndTurn, SelectCardReward
from bot.bridge.legal import legal_actions
from bot.bridge.state import parse_state
from bot.runlog import RunLogger
from bot.tests.scripted import ScriptedGame, raw_fixture, scripted_client

VERSION = "v0.111.1"


def _at(name: str, floor: int) -> dict:
    raw = raw_fixture(name)
    raw["run"]["floor"] = floor
    return raw


def _final(floor: int, hp: int) -> dict:
    raw = raw_fixture("game_over")
    raw["run"]["floor"] = floor
    raw["player"]["hp"] = hp
    return raw


def _write_run(
    root: Path, agent: str, seed: int, screens: list[dict], final: dict | None, invalid=()
) -> Path:
    """Write one run log: the given screens as steps, then a game-over end (or none)."""
    with RunLogger.create(
        root, game_version=VERSION, agent=agent, seed=seed, character="IRONCLAD"
    ) as log:
        for raw in screens:
            log.step(raw, [EndTurn()], EndTurn(), True, None, 0.0, 0.0)
        if final is not None:
            result = {
                "reached_game_over": True,
                "character": "The Ironclad",
                "act": 1,
                "floor": final["run"]["floor"],
                "message": "Run ended.",
                "steps": len(screens),
                "unchanged_actions": 0,
                "invalid_actions": list(invalid),
                "seconds": 1.0,
                "won": final["player"]["hp"] > 0,
            }
            log.end(result, final)
    return log.path


def _two_fights_one_won(root: Path, agent: str, seed: int, invalid=()) -> Path:
    screens = [_at("combat_monster", 2), _at("rewards", 2), _at("combat_monster", 3)]
    return _write_run(root, agent, seed, screens, _final(3, hp=0), invalid)


def test_summarize_logs_counts_fights_floors_and_runs(tmp_path):
    paths = [_two_fights_one_won(tmp_path, "heuristic", s) for s in (1, 2)]
    summary = summarize_logs("heuristic", paths)
    assert (summary.runs, summary.failed_runs) == (2, 0)
    assert (summary.combats_entered, summary.combats_won) == (4, 2)
    assert summary.mean_floor == 3.0
    assert summary.win_rate_interval[0] < 0.5 < summary.win_rate_interval[1]


def test_a_failed_run_is_reported_and_still_counts_its_finished_fights(tmp_path):
    screens = [_at("combat_monster", 2), _at("rewards", 2), _at("combat_monster", 3)]
    with pytest.raises(StuckError):
        with RunLogger.create(
            tmp_path, game_version=VERSION, agent="heuristic", seed=3, character="IRONCLAD"
        ) as log:
            for raw in screens:
                log.step(raw, [EndTurn()], EndTurn(), True, None, 0.0, 0.0)
            raise StuckError("stuck")
    summary = summarize_logs("heuristic", [log.path])
    assert summary.failed_runs == 1
    # The first fight was finished (rewards followed); the second was cut off and is not counted.
    assert (summary.combats_entered, summary.combats_won) == (1, 1)
    assert summary.mean_floor is None


def test_invalid_play_card_and_end_turn_are_counted_apart_from_other_refusals(tmp_path):
    invalid = [
        "{'action': 'play_card', 'card_index': 0}: boom",
        "{'action': 'end_turn'}: boom",
        "{'action': 'use_potion', 'slot': 0}: refused",
    ]
    path = _two_fights_one_won(tmp_path, "heuristic", 1, invalid)
    summary = summarize_logs("heuristic", [path])
    assert (summary.invalid_actions, summary.invalid_plays) == (3, 2)


def test_a_refusal_that_says_the_state_was_out_of_date_is_counted_as_stale_not_as_misuse(tmp_path):
    invalid = [
        "{'action': 'play_card', 'card_index': 0, 'target': 'RAT_1'}: "
        "Target 'RAT_1' not found among alive enemies",
        "{'action': 'play_card', 'card_index': 2}: card_index 2 out of range (hand has 2 cards)",
        "{'action': 'end_turn'}: Not in combat",
        "{'action': 'play_card', 'card_index': 0}: some other refusal",
    ]
    summary = summarize_logs("heuristic", [_two_fights_one_won(tmp_path, "heuristic", 1, invalid)])
    assert summary.invalid_actions == 4
    assert (summary.stale_plays, summary.invalid_plays) == (3, 1)


def test_a_stale_choose_rest_option_is_only_in_the_total(tmp_path):
    invalid = ["{'action': 'choose_rest_option', 'index': 0}: Rest site room is not open"]
    summary = summarize_logs("heuristic", [_two_fights_one_won(tmp_path, "heuristic", 1, invalid)])
    assert (summary.invalid_actions, summary.stale_plays, summary.invalid_plays) == (1, 0, 0)


def _summary(name: str, won: int, entered: int) -> AgentSummary:
    return AgentSummary(
        name=name,
        runs=20,
        failed_runs=0,
        combats_entered=entered,
        combats_won=won,
        floors=[5, 6],
        invalid_actions=0,
        invalid_plays=0,
    )


def test_the_verdict_is_yes_only_when_the_intervals_do_not_overlap():
    clear = compare_summaries(
        baseline=_summary("random", 60, 100), candidate=_summary("h", 95, 100)
    )
    close = compare_summaries(
        baseline=_summary("random", 60, 100), candidate=_summary("h", 68, 100)
    )
    assert clear.candidate_beats_baseline is True
    assert close.candidate_beats_baseline is False


def test_the_report_shows_both_agents_the_interval_and_the_verdict():
    comparison = compare_summaries(
        baseline=_summary("random", 60, 100), candidate=_summary("heuristic", 95, 100)
    )
    text = format_comparison(comparison, game_version=VERSION, seeds=(500, 519))
    assert "random" in text and "heuristic" in text
    assert "60/100" in text and "95/100" in text
    assert "v0.111.1" in text and "500" in text
    assert "stale" in text.lower()
    assert "beats" in text.lower() and "yes" in text.lower()


def test_the_report_says_no_when_the_candidate_does_not_clearly_win():
    comparison = compare_summaries(
        baseline=_summary("random", 60, 100), candidate=_summary("heuristic", 62, 100)
    )
    text = format_comparison(comparison, game_version=VERSION, seeds=(500, 519))
    assert "no" in text.lower().split("beats")[-1]


def test_an_agent_with_no_finished_fights_still_formats():
    empty = AgentSummary("random", 0, 0, 0, 0, [], 0, 0)
    comparison = Comparison(baseline=empty, candidate=empty, candidate_beats_baseline=False)
    assert "random" in format_comparison(comparison, game_version=VERSION, seeds=(0, 0))


def test_play_agent_runs_each_seed_logs_it_under_the_agent_name_and_returns_the_logs(
    tmp_path, monkeypatch
):
    from bot.agents import compare

    monkeypatch.setattr(compare, "start_run", lambda client, character: None)
    client = scripted_client(ScriptedGame())
    client.game_version = lambda: VERSION  # type: ignore[method-assign]
    paths = play_agent(
        client, "random", RandomAgent, runs=2, seed=7, character="IRONCLAD", log_dir=tmp_path
    )
    assert len(paths) == 2
    assert all("-random-seed" in p.name for p in paths)
    summary = summarize_logs("random", paths)
    assert summary.runs == 2 and summary.failed_runs == 0


def _stuck_client():
    """A client whose game ignores every action, so the runner raises ``StuckError``."""
    game = ScriptedGame()
    game.post = lambda path, body: {"status": "ok"}  # type: ignore[method-assign]
    client = scripted_client(game)
    client.game_version = lambda: VERSION  # type: ignore[method-assign]
    return client


def test_a_stuck_run_stops_the_comparison_at_once_with_its_log_kept(tmp_path, monkeypatch):
    """A stuck run leaves the game on a screen the next ``start_run`` would resume (docs/BRIDGE.md),
    so every later seed would be a continuation of it: stop at the first one, not the third."""
    from bot.agents import compare

    monkeypatch.setattr(compare, "start_run", lambda client, character: None)
    client = _stuck_client()
    with pytest.raises(StuckError):
        play_agent(
            client, "random", RandomAgent, runs=5, seed=0, character="IRONCLAD", log_dir=tmp_path
        )
    logs = list((tmp_path / VERSION).glob("*.jsonl"))
    assert len(logs) == 1
    assert summarize_logs("random", logs).failed_runs == 1


def test_results_are_written_under_the_game_version(tmp_path):
    from bot.agents.compare import write_results

    base = _write_run(tmp_path / "b", "random", 0, [_at("combat_monster", 3)], _final(5, 0))
    cand = _write_run(tmp_path / "c", "heuristic", 0, [_at("combat_monster", 3)], _final(9, 0))
    comparison = compare_summaries(
        summarize_logs("random", [base]), summarize_logs("heuristic", [cand])
    )
    out = write_results(
        tmp_path / "results", comparison, VERSION, (0, 0), "IRONCLAD", commit="abc1234"
    )
    assert out.parent == tmp_path / "results" / VERSION
    assert out.name == "IRONCLAD-random-vs-heuristic-seed0-0.json"
    data = json.loads(out.read_text())
    assert data["game_version"] == VERSION
    assert data["commit"] == "abc1234"
    assert data["seeds"] == [0, 0]
    assert data["candidate"]["name"] == "heuristic"
    assert "wilson_95" in data["candidate"]
    assert out.with_suffix(".md").read_text().startswith("Combat win rate, game v0.111.1")


def test_a_bridge_timeout_is_a_failed_run_not_a_crash_and_the_next_seed_plays(
    tmp_path, monkeypatch
):
    from bot.agents import compare
    from bot.bridge.client import BridgeTimeout

    real_play_run = compare.play_run
    calls = []

    def flaky(client, agent, **kwargs):
        calls.append(agent)
        if len(calls) == 1:
            raise BridgeTimeout("no stable state, the bridge kept failing")
        return real_play_run(client, agent, **kwargs)

    monkeypatch.setattr(compare, "start_run", lambda client, character: None)
    monkeypatch.setattr(compare, "play_run", flaky)
    client = scripted_client(ScriptedGame())
    client.game_version = lambda: VERSION  # type: ignore[method-assign]
    paths = play_agent(
        client, "random", RandomAgent, runs=2, seed=0, character="IRONCLAD", log_dir=tmp_path
    )
    summary = summarize_logs("random", paths)
    assert (summary.runs, summary.failed_runs) == (2, 1)


def test_the_report_gives_run_level_bootstrap_intervals_for_the_rate_and_the_mean_floor():
    base = AgentSummary(
        "random", 4, 0, 16, 7, [5, 6, 5, 6], 0, 0, run_fights=[(1, 4), (3, 4), (2, 4), (1, 4)]
    )
    cand = AgentSummary(
        "heuristic-3.2", 4, 0, 20, 16, [13, 14, 12, 15], 0, 0, run_fights=[(4, 5)] * 4
    )
    text = format_comparison(compare_summaries(base, cand), game_version=VERSION, seeds=(0, 3))
    assert "Run-level bootstrap, combat win rate, heuristic-3.2 minus random" in text
    assert "Run-level bootstrap, mean floor, heuristic-3.2 minus random" in text
    assert "floors [" in text and "points [" in text


def test_the_report_leaves_out_a_bootstrap_it_has_no_runs_for():
    empty = AgentSummary("random", 0, 0, 0, 0, [], 0, 0)
    comparison = Comparison(baseline=empty, candidate=empty, candidate_beats_baseline=False)
    assert "bootstrap" not in format_comparison(comparison, game_version=VERSION, seeds=(0, 0))


def test_the_agent_registry_keeps_heuristic_as_the_3_1_agent_and_adds_the_rules_agent():
    from bot.agents.compare import AGENTS

    assert set(AGENTS) == {"random", "heuristic", "heuristic-3.2"}
    state = parse_state(raw_fixture("card_reward"))
    actions = legal_actions(state)
    old = [AGENTS["heuristic"](seed).choose(state, actions) for seed in range(8)]
    assert old == [RandomAgent(seed).choose(state, actions) for seed in range(8)]
    assert all(
        isinstance(a, SelectCardReward)
        for a in (AGENTS["heuristic-3.2"](seed).choose(state, actions) for seed in range(8))
    )


def _report_main(monkeypatch, tmp_path, argv):
    from bot.agents import compare

    monkeypatch.setattr(compare, "read_game_version", lambda: VERSION)
    return compare.main([*argv, "--results-dir", str(tmp_path / "results")])


def test_the_command_line_reports_a_baseline_played_earlier_next_to_a_new_candidate(
    monkeypatch, tmp_path, capsys
):
    old, new = tmp_path / "old", tmp_path / "new"
    for seed in (500, 501):
        _two_fights_one_won(old, "heuristic", seed)
        _two_fights_one_won(new, "heuristic-3.2", seed)
    code = _report_main(
        monkeypatch,
        tmp_path,
        [
            "--report-only",
            "--runs",
            "2",
            "--seed",
            "500",
            "--baseline",
            "heuristic",
            "--candidate",
            "heuristic-3.2",
            "--baseline-log-dir",
            str(old),
            "--log-dir",
            str(new),
        ],
    )
    out = capsys.readouterr().out
    assert code in (0, 1)
    assert "heuristic-3.2 beats heuristic" in out
    assert out.count("2/4") == 2  # one fight of two won per run, two runs, for each agent


def test_the_command_line_refuses_to_compare_an_agent_with_itself(monkeypatch, tmp_path):
    with pytest.raises(SystemExit):
        _report_main(monkeypatch, tmp_path, ["--baseline", "random", "--candidate", "random"])


def test_the_report_counts_runs_won_by_the_architect_event_not_by_hp(tmp_path):
    event = raw_fixture("event")
    event["run"]["floor"] = 3
    event["event"]["event_id"] = "THE_ARCHITECT"
    screens = [_at("combat_monster", 2), _at("rewards", 2), event]
    won = _write_run(tmp_path, "heuristic-3.2", 1, screens, _final(3, hp=0))
    lost = _two_fights_one_won(tmp_path, "heuristic-3.2", 2)
    summary = summarize_logs("heuristic-3.2", [won, lost])
    assert summary.runs_won == 1
    comparison = Comparison(baseline=summary, candidate=summary, candidate_beats_baseline=False)
    assert "runs won" in format_comparison(comparison, game_version=VERSION, seeds=(1, 2))
