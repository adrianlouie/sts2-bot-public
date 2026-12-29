"""Win rates with Wilson intervals, and fight counts read from a run log.

Sits at the end of the data flow (run log -> counts -> report). Step 3.1 uses it to decide whether
the heuristic combat agent beats the random one; step 3.2 adds the run-level bootstrap, because the
fights of one run are not independent (the Wilson interval treats them as if they were), and
the eval harness of later phases builds on both.

The combat win rate is the deciding metric because runs are almost never won (the first win was
seen in step 3.2), so the run win rate is 0 for nearly every agent and cannot tell them apart;
fights give far more trials per run.
"""

from __future__ import annotations

import math
import random
from collections.abc import Callable, Sequence
from dataclasses import dataclass

from bot.bridge.state import is_victory_event
from bot.runlog import LoggedRun

# State types that belong to a fight: the three room types, plus the in-combat card prompt.
_COMBAT_STATES = frozenset({"monster", "elite", "boss", "hand_select"})


@dataclass(frozen=True)
class CombatRecord:
    """Finished fights in one run: how many were entered, how many won, and the last floor."""

    entered: int
    won: int
    floor: int | None = None


def wilson(successes: int, n: int, z: float = 1.96) -> tuple[float, float]:
    """The Wilson score interval for ``successes`` out of ``n`` (95% by default).

    Wilson, not the normal approximation, because it stays inside [0, 1] and behaves at the
    extremes (0 of 10, 10 of 10) that a baseline bot produces; ``CLAUDE.md`` requires it.

    Raises:
        ValueError: ``successes`` is negative or larger than ``n``.
    """
    if not 0 <= successes <= n:
        raise ValueError(f"successes must be between 0 and n, got {successes} of {n}")
    if n == 0:
        return (0.0, 1.0)
    p = successes / n
    denominator = 1 + z * z / n
    centre = (p + z * z / (2 * n)) / denominator
    margin = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / denominator
    return (max(0.0, centre - margin), min(1.0, centre + margin))


def compare_lower_to_upper(
    better: tuple[int, int], baseline: tuple[int, int], z: float = 1.96
) -> bool:
    """True when ``better``'s interval lies wholly above ``baseline``'s.

    Each argument is ``(successes, n)``. Overlapping intervals are not an improvement, so this
    is the only test an agent has to pass to claim it beats a baseline (``CLAUDE.md``).
    """
    return wilson(*better, z=z)[0] > wilson(*baseline, z=z)[1]


def run_won(run: LoggedRun) -> bool:
    """Whether a logged run was won: it reached the post-victory Architect event.

    The log's own ``won`` field is not used, because logs written before step 3.2 took a living
    player at game over for a win and called the first win a loss (``RunResult.won``).
    """
    return any(is_victory_event(step.state) for step in run.steps)


def combat_record(run: LoggedRun) -> CombatRecord:
    """Count the fights a logged run finished, and how many the agent won.

    A fight is a stretch of consecutive combat steps (hand-select prompts included) on one
    act and floor. It was won if any later step exists, because the next screen is rewards or the
    map; if it is the last fight, the run's final state decides (a living player is a win, the same
    rule as ``RunResult.won``). A fight the log stops in the middle of, or whose outcome is
    unknown (no final state, no player), is not counted.
    """
    fights: list[int] = []  # index of the last step of each fight
    last_key: tuple[int | None, int | None] | None = None
    for index, step in enumerate(run.steps):
        if step.raw.get("state_type") not in _COMBAT_STATES:
            last_key = None
            continue
        run_info = step.raw.get("run") or {}
        key = (run_info.get("act"), run_info.get("floor"))
        if key == last_key:
            fights[-1] = index
        else:
            fights.append(index)
        last_key = key

    final = (run.end or {}).get("final_state") or {}
    final_player = final.get("player") or {}
    entered = won = 0
    for last_index in fights:
        if last_index < len(run.steps) - 1:
            entered += 1
            won += 1
        elif "hp" in final_player:
            entered += 1
            won += 1 if final_player["hp"] > 0 else 0

    floor = (final.get("run") or {}).get("floor")
    if floor is None and run.steps:
        floor = (run.steps[-1].raw.get("run") or {}).get("floor")
    return CombatRecord(entered=entered, won=won, floor=floor)


def bootstrap_mean_diff(
    baseline: Sequence[float],
    candidate: Sequence[float],
    resamples: int = 20_000,
    seed: int = 0,
) -> tuple[float, float, float]:
    """Mean of ``candidate`` minus mean of ``baseline`` with a 95% run-level bootstrap interval.

    Each sample is one number per run (a floor reached). Whole runs are resampled with
    replacement, so the interval reflects run-to-run spread. Seeded, so a report can be
    reproduced exactly (``CLAUDE.md``).

    Raises:
        ValueError: either sample is empty.
    """
    return _bootstrap(
        [(x, 1) for x in baseline],
        [(x, 1) for x in candidate],
        lambda sample: sum(v for v, _ in sample) / len(sample),
        resamples,
        seed,
    )


def bootstrap_rate_diff(
    baseline: Sequence[tuple[int, int]],
    candidate: Sequence[tuple[int, int]],
    resamples: int = 20_000,
    seed: int = 0,
) -> tuple[float, float, float]:
    """Candidate's combat win rate minus baseline's, with a 95% run-level bootstrap interval.

    Each sample is ``(fights won, fights entered)`` per run. Resampling whole runs keeps the
    fights of one run together, which the Wilson interval cannot. A resample with no fights has
    no rate and counts as 0.

    Raises:
        ValueError: either sample is empty.
    """

    def rate(sample: Sequence[tuple[float, int]]) -> float:
        won = sum(w for w, _ in sample)
        entered = sum(n for _, n in sample)
        return won / entered if entered else 0.0

    # Pair each run's wins with its fights through the (value, weight) shape _bootstrap resamples.
    return _bootstrap(
        [(float(w), n) for w, n in baseline],
        [(float(w), n) for w, n in candidate],
        rate,
        resamples,
        seed,
    )


def _bootstrap(
    baseline: list[tuple[float, int]],
    candidate: list[tuple[float, int]],
    statistic: Callable[[list[tuple[float, int]]], float],
    resamples: int,
    seed: int,
) -> tuple[float, float, float]:
    """The statistic's candidate-minus-baseline difference, and its percentile interval."""
    if not baseline or not candidate:
        raise ValueError("a bootstrap needs at least one run on each side")
    rng = random.Random(seed)
    observed = statistic(candidate) - statistic(baseline)
    diffs = sorted(
        statistic(rng.choices(candidate, k=len(candidate)))
        - statistic(rng.choices(baseline, k=len(baseline)))
        for _ in range(resamples)
    )
    low = diffs[int(0.025 * (resamples - 1))]
    high = diffs[int(0.975 * (resamples - 1))]
    return observed, low, high
