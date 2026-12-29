"""Play two agents on the same seeds and compare their combat win rates (steps 3.1 and 3.2).

Sits at the end of the data flow: agents play live runs through ``bot.bridge``, each run leaves a
log (``bot.runlog``), and this module turns the logs into counts and a verdict. The report is built
from the logs alone, so a crashed comparison can be re-reported (``--report-only``) and a finished
one can be audited later.

Why the *combat* win rate: no run has ever been won, so the run win rate is 0 for every agent and
cannot tell them apart, while each run holds many fights. "Same seeds" means the agents' own
seeds (``seed + i``): the bridge cannot seed the game itself, so the fights differ between agents
and the comparison needs many fights and an interval (``bot.eval.stats``; ``CLAUDE.md``).

Run it live with ``uv run python -m bot.agents.compare --runs 20 --seed 500``. It exits 0 when the
candidate's interval is wholly above the baseline's, 1 when it is not. The default pair is the
random agent against ``heuristic``, the combat-only agent of step 3.1; ``--baseline`` and
``--candidate`` pick from ``AGENTS`` (``heuristic-3.2`` adds the out-of-combat rules).
``--baseline-log-dir`` reuses a baseline that was already played, so it is not played twice. Besides
the Wilson interval of the combat win rate the report gives run-level bootstrap intervals
(``bot.eval.stats``) for the win rate and the mean floor, since fights within a run are not
independent.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path

from bot.agents.heuristic import HeuristicAgent
from bot.agents.random_agent import RandomAgent
from bot.agents.runner import StuckError, play_run
from bot.bridge.client import BridgeClient, BridgeError, BridgeTimeout
from bot.bridge.menu import MenuError, start_run
from bot.eval.stats import (
    bootstrap_mean_diff,
    bootstrap_rate_diff,
    combat_record,
    compare_lower_to_upper,
    run_won,
    wilson,
)
from bot.game_version import read_game_version
from bot.runlog import RunLogger, load_run

# The agents a comparison can play. The log file name carries the key, so ``heuristic`` stays the
# name of the 3.1 agent (combat only) to keep its saved logs findable.
AGENTS: dict[str, Callable[[int], object]] = {
    "random": RandomAgent,
    "heuristic": lambda seed: HeuristicAgent(seed, out_of_combat=False),
    "heuristic-3.2": HeuristicAgent,
}

# Runs that fail (menu or bridge error) one after another mean the game is wedged, not that a seed
# was unlucky: stop instead of burning hours on logs that say nothing. A *stuck* run stops at once:
# it leaves the game on a screen that ``start_run`` resumes, so the next seeds would be
# continuations of it, not new runs.
MAX_CONSECUTIVE_FAILURES = 3

_SEED_IN_NAME = re.compile(r"-seed(\d+)(?:-\d+)?\.jsonl$")

# Refusals that say the state the agent acted on was already out of date. The bridge sometimes
# calls a state stable a moment before the game has finished applying the last action (v0.111.1
# logs: an enemy killed by the previous card still listed, a played card still in the hand, a won
# fight still "in combat"), so a legal action chosen from it is refused once and the next read is
# right. These are the bridge's timing, not the agent's choices, and are counted apart.
_STALE_STATE_ERRORS = (
    "not found among alive enemies",
    "out of range",
    "Not in combat",
    "room is not open",
)


@dataclass(frozen=True)
class AgentSummary:
    """What one agent's runs add up to: fights won of fights finished, floors, refused actions.

    ``invalid_plays`` counts refused ``play_card`` and ``end_turn`` actions that are not stale
    (see ``_STALE_STATE_ERRORS``): a bug in the agent's use of the legal list. ``stale_plays``
    counts the stale ones. Other refusals (a potion the game declined) are only in
    ``invalid_actions``, the total of every refusal.
    """

    name: str
    runs: int
    failed_runs: int
    combats_entered: int
    combats_won: int
    floors: list[int]
    invalid_actions: int
    invalid_plays: int
    stale_plays: int = 0
    # Per finished-or-not run: (fights won, fights entered), for the run-level bootstrap.
    run_fights: list[tuple[int, int]] = field(default_factory=list)
    runs_won: int = 0  # runs that beat the Act 3 boss (``bot.eval.stats.run_won``)

    @property
    def win_rate_interval(self) -> tuple[float, float]:
        """The 95% Wilson interval of the combat win rate."""
        return wilson(self.combats_won, self.combats_entered)

    @property
    def mean_floor(self) -> float | None:
        """Mean floor reached over the runs that finished, or ``None`` if none did."""
        return sum(self.floors) / len(self.floors) if self.floors else None


@dataclass(frozen=True)
class Comparison:
    """A baseline and a candidate, and whether the candidate clearly beats the baseline."""

    baseline: AgentSummary
    candidate: AgentSummary
    candidate_beats_baseline: bool


def summarize_logs(name: str, paths: list[Path]) -> AgentSummary:
    """Add up the run logs ``paths`` of one agent.

    A run is failed when its log has no ``run_end`` or one carrying an error; its finished fights
    still count (see ``bot.eval.stats.combat_record``), its floor does not.
    """
    entered = won = failed = invalid = invalid_plays = stale_plays = runs_won = 0
    floors: list[int] = []
    run_fights: list[tuple[int, int]] = []
    for path in paths:
        run = load_run(path)
        record = combat_record(run)
        entered, won = entered + record.entered, won + record.won
        run_fights.append((record.won, record.entered))
        runs_won += run_won(run)
        end = run.end or {}
        if run.end is None or end.get("error") is not None:
            failed += 1
        elif end.get("floor") is not None:
            floors.append(end["floor"])
        for text in end.get("invalid_actions") or []:
            invalid += 1
            if "'action': 'play_card'" not in text and "'action': 'end_turn'" not in text:
                continue
            if any(known in text for known in _STALE_STATE_ERRORS):
                stale_plays += 1
            else:
                invalid_plays += 1
    return AgentSummary(
        name=name,
        runs=len(paths),
        failed_runs=failed,
        combats_entered=entered,
        combats_won=won,
        floors=floors,
        invalid_actions=invalid,
        invalid_plays=invalid_plays,
        stale_plays=stale_plays,
        run_fights=run_fights,
        runs_won=runs_won,
    )


def compare_summaries(baseline: AgentSummary, candidate: AgentSummary) -> Comparison:
    """Compare two summaries: the candidate wins only if its interval is wholly above."""
    beats = compare_lower_to_upper(
        better=(candidate.combats_won, candidate.combats_entered),
        baseline=(baseline.combats_won, baseline.combats_entered),
    )
    return Comparison(baseline, candidate, beats)


def format_comparison(comparison: Comparison, game_version: str, seeds: tuple[int, int]) -> str:
    """The report: one row per agent, then the verdict. ``seeds`` is the first and last seed."""
    rows = [
        (
            "agent",
            "runs",
            "failed",
            "runs won",
            "won/entered",
            "win rate",
            "95% Wilson",
            "mean floor",
            "refused (misuse/stale)",
        )
    ]
    for s in (comparison.baseline, comparison.candidate):
        low, high = s.win_rate_interval
        rate = f"{100 * s.combats_won / s.combats_entered:.1f}%" if s.combats_entered else "n/a"
        floor = f"{s.mean_floor:.1f}" if s.mean_floor is not None else "n/a"
        rows.append(
            (
                s.name,
                str(s.runs),
                str(s.failed_runs),
                str(s.runs_won),
                f"{s.combats_won}/{s.combats_entered}",
                rate,
                f"[{100 * low:.1f}%, {100 * high:.1f}%]",
                floor,
                f"{s.invalid_actions} ({s.invalid_plays}/{s.stale_plays})",
            )
        )
    widths = [max(len(row[i]) for row in rows) for i in range(len(rows[0]))]
    table = "\n".join(
        "  ".join(cell.ljust(w) for cell, w in zip(row, widths, strict=True)).rstrip()
        for row in rows
    )
    base, cand = comparison.baseline, comparison.candidate
    cand_low, base_high = cand.win_rate_interval[0], base.win_rate_interval[1]
    verdict = "YES" if comparison.candidate_beats_baseline else "NO"
    return (
        f"Combat win rate, game {game_version}, agent seeds {seeds[0]} to {seeds[1]}\n"
        f"{table}\n"
        f"{cand.name} beats {base.name}: {verdict} "
        f"(lower bound {100 * cand_low:.1f}% against upper bound {100 * base_high:.1f}%)"
        f"{_bootstrap_lines(base, cand)}"
    )


def _bootstrap_lines(base: AgentSummary, cand: AgentSummary) -> str:
    """The run-level bootstrap lines of the report, or nothing if a side has no run to resample."""
    lines = ""
    if base.run_fights and cand.run_fights:
        diff, low, high = bootstrap_rate_diff(base.run_fights, cand.run_fights)
        lines += (
            f"\nRun-level bootstrap, combat win rate, {cand.name} minus {base.name}: "
            f"{100 * diff:+.1f} points [{100 * low:+.1f}, {100 * high:+.1f}]"
        )
    if base.floors and cand.floors:
        diff, low, high = bootstrap_mean_diff(base.floors, cand.floors)
        lines += (
            f"\nRun-level bootstrap, mean floor, {cand.name} minus {base.name}: "
            f"{diff:+.1f} floors [{low:+.1f}, {high:+.1f}]"
        )
    return lines


def play_agent(
    client: BridgeClient,
    name: str,
    factory: Callable[[int], object],
    runs: int,
    seed: int,
    character: str,
    log_dir: Path,
    echo: Callable[[str], None] = lambda _message: None,
) -> list[Path]:
    """Play ``runs`` live runs with agent seeds ``seed + i``; return every run's log path.

    A run that gets stuck, times out, or whose menus or bridge fail is recorded (its log ends in
    the error) and the next seed plays. A ``StuckError`` re-raises at once, and
    ``MAX_CONSECUTIVE_FAILURES`` other failures in a row re-raise the last error; leave the saved
    run by hand before the next comparison. A game that is gone (``BridgeUnavailable``) is not
    caught.
    """
    version = client.game_version()
    paths: list[Path] = []
    failures = 0
    for i in range(runs):
        log: RunLogger | None = None
        try:
            start_run(client, character=character)
            with RunLogger.create(
                log_dir, game_version=version, agent=name, seed=seed + i, character=character
            ) as log:
                result = play_run(client, factory(seed + i), log=log)  # type: ignore[arg-type]
            failures = 0
            echo(f"{name} seed {seed + i}: floor {result.floor}, {result.steps} steps")
        except (StuckError, BridgeError, BridgeTimeout, MenuError) as error:
            failures += 1
            echo(f"{name} seed {seed + i}: FAILED ({error})")
            if log is not None:
                paths.append(log.path)
            if isinstance(error, StuckError) or failures >= MAX_CONSECUTIVE_FAILURES:
                raise
        else:
            paths.append(log.path)
    return paths


def _summary_json(s: AgentSummary) -> dict[str, object]:
    """One agent's numbers as plain JSON, the Wilson interval included."""
    low, high = s.win_rate_interval
    return {
        "name": s.name,
        "runs": s.runs,
        "failed_runs": s.failed_runs,
        "runs_won": s.runs_won,
        "combats_won": s.combats_won,
        "combats_entered": s.combats_entered,
        "wilson_95": [low, high],
        "mean_floor": s.mean_floor,
        "floors": s.floors,
        "invalid_plays": s.invalid_plays,
        "stale_plays": s.stale_plays,
    }


def write_results(
    results_dir: Path,
    comparison: Comparison,
    game_version: str,
    seeds: tuple[int, int],
    character: str,
    commit: str,
) -> Path:
    """Save a comparison under ``results_dir/<game-version>/`` as JSON plus the text report.

    ``commit`` is the code that played it (a comparison measures one commit).
    Returns the JSON path; the report sits beside it with a ``.md`` suffix.
    """
    folder = results_dir / game_version
    folder.mkdir(parents=True, exist_ok=True)
    base, cand = comparison.baseline, comparison.candidate
    path = folder / f"{character}-{base.name}-vs-{cand.name}-seed{seeds[0]}-{seeds[1]}.json"
    payload = {
        "game_version": game_version,
        "commit": commit,
        "character": character,
        "ascension": 0,
        "seeds": list(seeds),
        "baseline": _summary_json(base),
        "candidate": _summary_json(cand),
        "candidate_beats_baseline": comparison.candidate_beats_baseline,
    }
    path.write_text(json.dumps(payload, indent=2) + "\n")
    path.with_suffix(".md").write_text(format_comparison(comparison, game_version, seeds) + "\n")
    return path


def find_logs(
    log_dir: Path, game_version: str, agent: str, character: str, first_seed: int, runs: int
) -> list[Path]:
    """The logs of ``agent`` under ``log_dir/<version>`` whose seed is in the compared range."""
    found = []
    for path in sorted((log_dir / game_version).glob(f"*-{character}-{agent}-seed*.jsonl")):
        match = _SEED_IN_NAME.search(path.name)
        if match and first_seed <= int(match.group(1)) < first_seed + runs:
            found.append(path)
    return found


def _echo(message: str) -> None:
    """Progress goes to stderr so the report on stdout can be piped."""
    print(message, file=sys.stderr, flush=True)


def main(argv: list[str] | None = None) -> int:
    """Command line entry: play both agents live (or re-report saved logs) and print the report."""
    parser = argparse.ArgumentParser(description="Compare two agents on the same seeds.")
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--seed", type=int, default=500)
    parser.add_argument("--character", default="IRONCLAD")
    parser.add_argument("--baseline", choices=sorted(AGENTS), default="random")
    parser.add_argument("--candidate", choices=sorted(AGENTS), default="heuristic")
    parser.add_argument(
        "--log-dir",
        type=Path,
        default=Path("runs"),
        help="where run logs go; the report counts every log with a seed in range, so a rerun of "
        "the same seeds should use a fresh directory",
    )
    parser.add_argument(
        "--baseline-log-dir",
        type=Path,
        default=None,
        help="logs of a baseline that was already played: it is reported from there, not played",
    )
    parser.add_argument(
        "--results-dir",
        type=Path,
        default=Path("results"),
        help="where the report is saved, under <dir>/<game version>/ (default: results)",
    )
    parser.add_argument(
        "--commit",
        default=None,
        help="the commit that played the runs, for the saved report (default: git HEAD; pass it "
        "with --report-only when the logs are older than HEAD)",
    )
    parser.add_argument(
        "--report-only", action="store_true", help="do not play: report the logs already saved"
    )
    args = parser.parse_args(argv)
    if args.baseline == args.candidate:
        parser.error("--baseline and --candidate must differ (their logs are told apart by name)")
    version = read_game_version()
    dirs = {args.baseline: args.baseline_log_dir or args.log_dir, args.candidate: args.log_dir}
    if not args.report_only:
        client = BridgeClient()
        for name in (args.baseline, args.candidate):
            if name == args.baseline and args.baseline_log_dir is not None:
                continue
            play_agent(
                client, name, AGENTS[name], args.runs, args.seed, args.character, dirs[name], _echo
            )
    summaries = {
        name: summarize_logs(
            name, find_logs(dirs[name], version, name, args.character, args.seed, args.runs)
        )
        for name in (args.baseline, args.candidate)
    }
    comparison = compare_summaries(summaries[args.baseline], summaries[args.candidate])
    seeds = (args.seed, args.seed + args.runs - 1)
    print(format_comparison(comparison, version, seeds))
    commit = (
        args.commit
        or subprocess.run(
            ["git", "rev-parse", "--short", "HEAD"], capture_output=True, text=True, check=False
        ).stdout.strip()
    )
    saved = write_results(args.results_dir, comparison, version, seeds, args.character, commit)
    _echo(f"saved {saved}")
    return 0 if comparison.candidate_beats_baseline else 1


if __name__ == "__main__":
    sys.exit(main())
