"""Step 3.1 evaluation helpers: the Wilson interval and counting fights from a run log.

The combat win rate is the metric that separates the heuristic agent from the random one (no run
has been won, so the run win rate cannot). These tests pin the counting rules on scripted logs.
"""

import pytest

from bot.bridge.actions import EndTurn, Proceed
from bot.bridge.state import parse_state
from bot.eval.stats import (
    CombatRecord,
    bootstrap_mean_diff,
    bootstrap_rate_diff,
    combat_record,
    compare_lower_to_upper,
    run_won,
    wilson,
)
from bot.runlog import LoggedRun, LoggedStep
from bot.tests.scripted import raw_fixture


def _step(raw: dict, number: int = 1, floor: int | None = None) -> LoggedStep:
    """A logged step that saw ``raw`` (optionally moved to ``floor``) and ended the turn."""
    raw = {**raw, "run": {**raw["run"], "floor": floor}} if floor is not None else raw
    return LoggedStep(
        step=number,
        state=parse_state(raw),
        raw=raw,
        legal=[EndTurn(), Proceed()],
        action=EndTurn(),
        changed=True,
        error=None,
        choose_s=0.0,
        act_s=0.0,
    )


def _run(steps: list[LoggedStep], final: dict | None) -> LoggedRun:
    header = {"kind": "run_start", "game_version": "v0.111.1", "agent": "test", "seed": 0}
    end = None if final is None else {"kind": "run_end", "error": None, "final_state": final}
    return LoggedRun(header=header, steps=steps, end=end)


def _dead(floor: int) -> dict:
    raw = raw_fixture("game_over")
    raw["run"]["floor"] = floor
    raw["player"]["hp"] = 0
    return raw


def test_combat_record_counts_a_won_fight_then_a_lost_fight():
    steps = [
        _step(raw_fixture("combat_monster"), 1, floor=2),
        _step(raw_fixture("combat_monster"), 2, floor=2),
        _step(raw_fixture("rewards"), 3, floor=2),
        _step(raw_fixture("map"), 4, floor=2),
        _step(raw_fixture("combat_monster"), 5, floor=3),
    ]
    record = combat_record(_run(steps, _dead(floor=3)))
    assert record == CombatRecord(entered=2, won=1, floor=3)


def test_hand_select_inside_a_fight_does_not_split_it_into_two_combats():
    steps = [
        _step(raw_fixture("combat_monster"), 1, floor=4),
        _step(raw_fixture("hand_select"), 2, floor=4),
        _step(raw_fixture("combat_monster"), 3, floor=4),
        _step(raw_fixture("rewards"), 4, floor=4),
    ]
    record = combat_record(_run(steps, _dead(floor=5)))
    assert (record.entered, record.won) == (1, 1)


def test_two_fights_on_different_floors_with_no_screen_between_are_two_combats():
    steps = [
        _step(raw_fixture("combat_monster"), 1, floor=2),
        _step(raw_fixture("combat_monster"), 2, floor=3),
    ]
    record = combat_record(_run(steps, _dead(floor=3)))
    assert (record.entered, record.won) == (2, 1)


def test_a_living_player_at_game_over_means_the_last_fight_was_won():
    final = raw_fixture("game_over")
    final["player"]["hp"] = 12
    record = combat_record(_run([_step(raw_fixture("combat_boss"), 1, floor=16)], final))
    assert (record.entered, record.won) == (1, 1)


def test_a_fight_still_going_when_the_log_stops_is_not_counted():
    steps = [_step(raw_fixture("combat_monster"), 1, floor=2)]
    record = combat_record(_run(steps, None))
    assert (record.entered, record.won) == (0, 0)


def test_a_run_with_no_fights_has_an_empty_record():
    record = combat_record(_run([_step(raw_fixture("map"), 1, floor=1)], _dead(floor=1)))
    assert (record.entered, record.won) == (0, 0)


@pytest.mark.parametrize(
    ("successes", "n", "low", "high"),
    [
        (0, 10, 0.0, 0.2775),
        (5, 10, 0.2366, 0.7634),
        (10, 10, 0.7225, 1.0),
        (50, 100, 0.4038, 0.5962),
    ],
)
def test_wilson_interval_matches_known_values(successes, n, low, high):
    got_low, got_high = wilson(successes, n)
    assert got_low == pytest.approx(low, abs=1e-3)
    assert got_high == pytest.approx(high, abs=1e-3)


def test_wilson_with_no_trials_is_the_whole_range():
    assert wilson(0, 0) == (0.0, 1.0)


def test_wilson_rejects_impossible_counts():
    with pytest.raises(ValueError, match="successes"):
        wilson(11, 10)


def test_heuristic_beats_random_compares_lower_bound_to_upper_bound():
    assert compare_lower_to_upper(better=(90, 100), baseline=(50, 100)) is True
    # 6/10 against 5/10: the intervals overlap, so no claim of improvement.
    assert compare_lower_to_upper(better=(6, 10), baseline=(5, 10)) is False


def test_a_bootstrap_of_a_clear_gap_has_an_interval_wholly_above_zero():
    diff, low, high = bootstrap_mean_diff([5, 6, 5, 7, 6, 5], [14, 13, 15, 14, 16, 13])
    assert diff == pytest.approx(8.5) and 0 < low <= diff <= high


def test_a_bootstrap_of_identical_samples_has_an_interval_around_zero():
    diff, low, high = bootstrap_mean_diff([5, 8, 11, 6, 9], [5, 8, 11, 6, 9])
    assert diff == 0 and low < 0 < high


def test_a_bootstrap_is_repeatable_for_a_seed_and_differs_between_seeds():
    a, b = [5, 9, 12, 7, 3, 18, 6, 11], [8, 14, 10, 15, 2, 19, 9, 13]
    assert bootstrap_mean_diff(a, b, seed=1) == bootstrap_mean_diff(a, b, seed=1)
    # few resamples, so the interval ends move with the seed (at 20,000 they settle on the grid)
    assert bootstrap_mean_diff(a, b, 30, seed=1) != bootstrap_mean_diff(a, b, 30, seed=2)


def test_a_bootstrap_needs_runs_on_both_sides():
    with pytest.raises(ValueError, match="at least one run"):
        bootstrap_mean_diff([], [1.0])
    with pytest.raises(ValueError, match="at least one run"):
        bootstrap_rate_diff([(1, 2)], [])


def test_the_rate_bootstrap_resamples_whole_runs_and_pools_their_fights():
    baseline = [(1, 4), (3, 4), (2, 4), (1, 4)]  # 7 of 16
    candidate = [(4, 5), (5, 5), (3, 5), (4, 5)]  # 16 of 20
    diff, low, high = bootstrap_rate_diff(baseline, candidate)
    assert diff == pytest.approx(16 / 20 - 7 / 16)
    assert low < diff < high


def test_the_rate_bootstrap_counts_a_resample_with_no_fights_as_zero():
    diff, low, high = bootstrap_rate_diff([(0, 0)], [(0, 0)])
    assert (diff, low, high) == (0.0, 0.0, 0.0)


def _architect(floor: int) -> dict:
    raw = raw_fixture("event")
    raw["run"]["floor"] = floor
    raw["event"]["event_id"] = "THE_ARCHITECT"
    return raw


def test_a_run_that_reached_the_architect_event_is_won_even_when_it_ends_at_0_hp():
    steps = [_step(raw_fixture("combat_boss"), 1, floor=48), _step(_architect(48), 2)]
    assert run_won(_run(steps, _dead(48)))


def test_a_run_that_died_in_a_fight_is_not_won():
    assert not run_won(_run([_step(raw_fixture("combat_boss"), 1, floor=48)], _dead(48)))


def test_an_ordinary_event_is_not_a_win():
    assert not run_won(_run([_step(raw_fixture("event"), 1)], _dead(2)))
