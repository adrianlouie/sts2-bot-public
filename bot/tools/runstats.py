"""Summarise run logs: which screens and actions runs reached, and where the time went.

A developer tool beside the data flow, not part of it: it reads the JSONL logs that
``bot.runlog`` writes (step 1.4) and answers the Phase 1 audit questions (step 1.5): which screens
and action types did runs reach, and how long did each action type take. ``act_s`` is the bridge
send plus settle time, ``choose_s`` the agent's time, so the two split latency we own from the
game's own animation time. Use it with ``uv run python -m bot.tools.runstats runs/<game version>``.
"""

from __future__ import annotations

import argparse
import statistics
import sys
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from pathlib import Path

from bot.runlog import LoggedRun, load_run


@dataclass
class ActionTiming:
    """Count and timing of one action type across all runs."""

    count: int = 0
    unchanged: int = 0
    act_median: float = 0.0
    act_p90: float = 0.0
    choose_median: float = 0.0


@dataclass
class RunStats:
    """What a set of runs reached and how long its actions took."""

    runs: int = 0
    steps: int = 0
    actions: dict[str, ActionTiming] = field(default_factory=dict)
    screens: dict[str, int] = field(default_factory=dict)
    errors: list[str] = field(default_factory=list)
    versions: dict[str, int] = field(default_factory=dict)  # game version -> number of runs


def _percentile(values: list[float], fraction: float) -> float:
    """Linear-interpolated percentile (the same rule as numpy's default), 0.0 when empty."""
    if not values:
        return 0.0
    ordered = sorted(values)
    position = (len(ordered) - 1) * fraction
    low = int(position)
    high = min(low + 1, len(ordered) - 1)
    return round(ordered[low] + (ordered[high] - ordered[low]) * (position - low), 6)


def summarize(runs: list[LoggedRun]) -> RunStats:
    """Count screens and action types over ``runs`` and time each action type."""
    act_times: dict[str, list[float]] = defaultdict(list)
    choose_times: dict[str, list[float]] = defaultdict(list)
    counts: Counter[str] = Counter()
    unchanged: Counter[str] = Counter()
    screens: Counter[str] = Counter()
    errors: list[str] = []
    versions: Counter[str] = Counter()
    steps = 0
    for run in runs:
        versions[str(run.header.get("game_version"))] += 1
        if run.end and run.end.get("error"):
            errors.append(run.end["error"])
        final = (run.end or {}).get("final_state")
        if final:  # the game-over screen is only in ``run_end``, not in a step
            screens[str(final.get("state_type"))] += 1
        for step in run.steps:
            steps += 1
            name = step.action.action
            counts[name] += 1
            unchanged[name] += 0 if step.changed else 1
            act_times[name].append(step.act_s)
            choose_times[name].append(step.choose_s)
            screens[step.state.state_type] += 1
    actions = {
        name: ActionTiming(
            count=counts[name],
            unchanged=unchanged[name],
            act_median=round(statistics.median(act_times[name]), 6),
            act_p90=_percentile(act_times[name], 0.9),
            choose_median=round(statistics.median(choose_times[name]), 6),
        )
        for name in sorted(counts)
    }
    return RunStats(
        runs=len(runs),
        steps=steps,
        actions=actions,
        screens=dict(sorted(screens.items())),
        errors=errors,
        versions=dict(sorted(versions.items())),
    )


def format_report(stats: RunStats) -> str:
    """A plain-text table of ``stats`` for the terminal and for pasting into docs."""
    lines = [f"{stats.runs} runs, {stats.steps} steps, {len(stats.errors)} ended in an error"]
    if len(stats.versions) > 1:
        spread = ", ".join(f"{v} ({n})" for v, n in stats.versions.items())
        lines.append(f"warning: logs span several game versions: {spread}; timings are mixed")
    lines.append("")
    header = f"{'action':<28}{'count':>7}{'no-op':>7}{'act med s':>11}{'act p90 s':>11}"
    lines.append(header + f"{'choose med s':>14}")
    for name, timing in stats.actions.items():
        lines.append(
            f"{name:<28}{timing.count:>7}{timing.unchanged:>7}"
            f"{timing.act_median:>11.2f}{timing.act_p90:>11.2f}{timing.choose_median:>14.4f}"
        )
    lines.append("")
    lines.append("screens: " + ", ".join(f"{k}={v}" for k, v in stats.screens.items()))
    lines.extend(f"error: {e}" for e in stats.errors)
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    """Command line entry: summarise every ``*.jsonl`` log under the given files or folders."""
    parser = argparse.ArgumentParser(description="Summarise run logs.")
    parser.add_argument("paths", nargs="+", type=Path)
    args = parser.parse_args(argv)
    files = sorted(f for p in args.paths for f in ([p] if p.is_file() else p.rglob("*.jsonl")))
    runs: list[LoggedRun] = []
    for file in files:
        try:
            runs.append(load_run(file))
        except ValueError as error:
            print(f"skipped {file}: {error}", file=sys.stderr)
    if not runs:
        print("error: no readable run logs", file=sys.stderr)
        return 1
    print(format_report(summarize(runs)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
