"""Run logs: one JSONL file per run, written as the run happens and reloadable into typed states.

Sits beside the agents in the data flow (game -> bridge -> state -> agent -> action): the runner
hands each step to a ``RunLogger``, and later steps read the files back with ``load_run``: the
Phase 1 audit (which screens and actions did runs reach, where did time go), the eval harness
(3.3), the simulator differential test (4.5) and training (6.3).

Every line is tagged with the game version (CLAUDE.md, "Patch resilience"). States are stored as the
*raw* bridge JSON, never as a dump of our models: ``parse_state`` is deterministic, so reloading
the raw JSON gives an equal typed state, while re-validating a dump is not safe (the menu option
flattening in ``bot.bridge.state.MenuState`` would lose ``disabled_options``). Raw JSON also keeps
screens we do not model yet whole.

Format, ``schema`` 2 (schema 1 files have no ``combat_start`` line and still load), one file per
run at ``<root>/<game_version>/<UTC stamp>-<character>-<agent>-
seed<N>.jsonl`` (``-2``, ``-3`` ... before the extension if that name is taken; a log is never
overwritten):

- ``run_start``: schema, game_version, run_id, agent, seed, character, started_at.
- ``combat_start``: game_version, combat_seq, snapshot. Written by the runner before the first step
  of each fight (step 4.5a): ``snapshot`` is the mod's ``/api/v1/combat_snapshot`` (RNG streams,
  deck in order, relics, monsters), or ``None`` when the mod has none for that fight.
- ``step``: game_version, step, state_type, act, floor, state (raw), legal (action payloads),
  action (payload), changed, error, choose_s (agent time), act_s (bridge send plus settle time).
- ``run_end``: game_version, error, final_state (raw game-over state or ``None``) and every
  ``RunResult`` field (``reached_game_over``, ``character``, ``act``, ``floor``, ``message``,
  ``steps``, ``unchanged_actions``, ``invalid_actions``, ``seconds``, ``won``). A run that raised
  has the same keys, with ``error`` set, ``reached_game_over`` false and what was known so far.

``load_run`` checks that every line carries the header's game version.
"""

from __future__ import annotations

import json
import time
from dataclasses import asdict, dataclass, field, is_dataclass
from datetime import UTC, datetime
from pathlib import Path
from types import TracebackType
from typing import Any

from bot.bridge.actions import Action, parse_action
from bot.bridge.state import GameState, parse_state

SCHEMA = 2
SUPPORTED_SCHEMAS = (1, 2)
# Screens a card can open in the middle of a fight that have no ``battle`` section.
COMBAT_OVERLAYS = ("card_select", "bundle_select")


@dataclass(frozen=True)
class LoggedStep:
    """One decision as reloaded from a log: what the agent saw, was offered and chose."""

    step: int
    state: GameState
    raw: dict[str, Any]
    legal: list[Action]
    action: Action
    changed: bool
    error: str | None
    choose_s: float
    act_s: float


@dataclass(frozen=True)
class LoggedRun:
    """A reloaded run. ``complete`` is false when the log stops before its ``run_end`` line."""

    header: dict[str, Any]
    steps: list[LoggedStep] = field(default_factory=list)
    end: dict[str, Any] | None = None
    # ``combat_seq`` -> the mod's snapshot of that fight (``None`` if it had none).
    combat_starts: dict[int, dict[str, Any] | None] = field(default_factory=dict)

    @property
    def complete(self) -> bool:
        """Whether the run wrote its ``run_end`` line (a crash mid-run leaves it out)."""
        return self.end is not None

    def fights(self) -> list[LoggedFight]:
        """The run's fights in order: each ``combat_seq`` with its snapshot and combat steps.

        A step belongs to a fight by the ``player.debug.combat_seq`` of the state the agent saw. An
        overlay with no battle section (``card_select``, ``bundle_select``: Headbutt's pick from
        the discard pile) belongs to the fight whose step came just before it; any other screen
        ends the fight. A step of a mod without the debug block belongs to none.
        """
        by_seq: dict[int, list[LoggedStep]] = {}
        current: int | None = None
        for step in self.steps:
            seq = combat_seq_of(step.raw)
            if seq is None and step.raw.get("state_type") not in COMBAT_OVERLAYS:
                current = None
            elif seq is not None:
                current = seq
            if current is not None:
                by_seq.setdefault(current, []).append(step)
        return [
            LoggedFight(combat_seq=seq, snapshot=self.combat_starts.get(seq), steps=steps)
            for seq, steps in sorted(by_seq.items())
        ]


@dataclass(frozen=True)
class LoggedFight:
    """One fight of a run: the snapshot taken as it was set up and the steps played in it."""

    combat_seq: int
    snapshot: dict[str, Any] | None
    steps: list[LoggedStep]


def combat_seq_of(raw: dict[str, Any]) -> int | None:
    """The fight number a raw state is in (``player.debug.combat_seq``), or ``None`` outside one."""
    debug = (raw.get("player") or {}).get("debug")
    if not isinstance(debug, dict) or not (raw.get("battle") or {}).get("enemies"):
        return None
    seq = debug.get("combat_seq")
    return seq if isinstance(seq, int) else None


class RunLogger:
    """Appends one run's steps to a JSONL file, flushing each line so a crash loses nothing.

    Use it as a context manager around ``play_run``. A normal finish calls ``end``; if the body
    raises, ``__exit__`` writes a ``run_end`` carrying the error, then lets the error propagate.
    """

    def __init__(
        self,
        path: Path,
        *,
        game_version: str,
        agent: str,
        seed: int,
        character: str,
        started_at: datetime | None = None,
    ):
        """Create ``path`` and write the ``run_start`` line.

        Raises:
            FileExistsError: ``path`` already exists.
        """
        self.path = path
        self.game_version = game_version
        self._steps = 0
        self._ended = False
        self._unchanged = 0
        self._invalid: list[str] = []
        self._started = time.monotonic()
        self._last: dict[str, Any] = {"act": None, "floor": None, "character": None}
        path.parent.mkdir(parents=True, exist_ok=True)
        # "x": a log is evidence of a run, so a name clash is an error, never an overwrite.
        self._file = path.open("x", encoding="utf-8")
        started = started_at or datetime.now(UTC)
        self._write(
            {
                "kind": "run_start",
                "schema": SCHEMA,
                "run_id": path.stem,
                "agent": agent,
                "seed": seed,
                "character": character,
                "started_at": started.isoformat(),
            }
        )

    @classmethod
    def create(
        cls, root: Path, *, game_version: str, agent: str, seed: int, character: str
    ) -> RunLogger:
        """Start a log at ``root/<game_version>/<UTC stamp>-<character>-<agent>-seed<N>.jsonl``.

        The stamp is only precise to the second, so a taken name gets ``-2``, ``-3`` ... instead of
        being overwritten.
        """
        now = datetime.now(UTC)
        stem = f"{now:%Y%m%dT%H%M%S}-{character}-{agent}-seed{seed}"
        attempt = 1
        while True:
            suffix = "" if attempt == 1 else f"-{attempt}"
            try:
                return cls(
                    root / game_version / f"{stem}{suffix}.jsonl",
                    game_version=game_version,
                    agent=agent,
                    seed=seed,
                    character=character,
                    started_at=now,
                )
            except FileExistsError:
                attempt += 1

    def step(
        self,
        raw: dict[str, Any],
        legal: list[Action],
        action: Action,
        changed: bool,
        error: str | None,
        choose_s: float,
        act_s: float,
    ) -> None:
        """Record one decision: the raw state, the legal set, the action and how it went."""
        self._steps += 1
        if not changed:
            self._unchanged += 1
        if error is not None:
            self._invalid.append(f"{action.to_payload()}: {error}")
        run = raw.get("run") or {}
        player = raw.get("player") or {}
        self._last = {
            "act": run.get("act"),
            "floor": run.get("floor"),
            "character": player.get("character"),
        }
        self._write(
            {
                "kind": "step",
                "step": self._steps,
                "state_type": raw.get("state_type"),
                "act": self._last["act"],
                "floor": self._last["floor"],
                "state": raw,
                "legal": [a.to_payload() for a in legal],
                "action": action.to_payload(),
                "changed": changed,
                "error": error,
                "choose_s": round(choose_s, 4),
                "act_s": round(act_s, 4),
            }
        )

    def combat_start(self, combat_seq: int, snapshot: dict[str, Any] | None) -> None:
        """Record the mod's snapshot of fight ``combat_seq`` (``None`` if the mod had none)."""
        self._write({"kind": "combat_start", "combat_seq": combat_seq, "snapshot": snapshot})

    def end(self, result: Any, final_raw: dict[str, Any] | None) -> None:
        """Write the ``run_end`` line for a run that reached game over."""
        fields = asdict(result) if is_dataclass(result) else dict(result)
        fields.pop("log_path", None)
        self._write({"kind": "run_end", "error": None, "final_state": final_raw, **fields})
        self._ended = True

    def close(self) -> None:
        """Close the file. Safe to call twice."""
        if not self._file.closed:
            self._file.close()

    def __enter__(self) -> RunLogger:
        """Enter the run's logging context."""
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        """Close the log; if the run raised and never ended, write a ``run_end`` with the error."""
        if exc is not None and not self._ended:
            self._write(
                {
                    "kind": "run_end",
                    "error": f"{exc_type.__name__ if exc_type else 'Error'}: {exc}",
                    "final_state": None,
                    "reached_game_over": False,
                    "message": "",
                    "steps": self._steps,
                    "unchanged_actions": self._unchanged,
                    "invalid_actions": self._invalid,
                    "seconds": round(time.monotonic() - self._started, 1),
                    "won": None,
                    **self._last,
                }
            )
            self._ended = True
        self.close()

    def _write(self, line: dict[str, Any]) -> None:
        """Write one JSON line tagged with the game version, and flush it to disk."""
        line = {"kind": line.pop("kind"), "game_version": self.game_version, **line}
        self._file.write(json.dumps(line, separators=(",", ":")) + "\n")
        self._file.flush()


def load_run(path: Path) -> LoggedRun:
    """Reload a run log, parsing each state and action into its typed model.

    A truncated *last* line (a crash mid-write) is dropped and the run reads as incomplete.

    Raises:
        ValueError: The file has no ``run_start`` first line, an unknown ``schema``, a line from
            another game version than the header's, a step missing a field, or a malformed line
            anywhere but the end; the message names the line number.
    """
    lines = path.read_text(encoding="utf-8").splitlines()
    records: list[tuple[int, dict[str, Any]]] = []
    for number, text in enumerate(lines, start=1):
        try:
            records.append((number, json.loads(text)))
        except json.JSONDecodeError as error:
            if number == len(lines):
                break
            raise ValueError(f"{path}: line {number} is not valid JSON: {error}") from error
    if not records or records[0][1].get("kind") != "run_start":
        raise ValueError(f"{path}: first line must be a run_start record")
    header = records[0][1]
    if header.get("schema") not in SUPPORTED_SCHEMAS:
        raise ValueError(
            f"{path}: unsupported schema {header.get('schema')!r}, "
            f"expected one of {SUPPORTED_SCHEMAS}"
        )
    steps: list[LoggedStep] = []
    combat_starts: dict[int, dict[str, Any] | None] = {}
    end: dict[str, Any] | None = None
    for number, record in records[1:]:
        if record.get("game_version") != header.get("game_version"):
            raise ValueError(
                f"{path}: line {number} has game_version {record.get('game_version')!r}, "
                f"the header says {header.get('game_version')!r}"
            )
        if record.get("kind") == "step":
            try:
                steps.append(_logged_step(record))
            except KeyError as missing:
                raise ValueError(f"{path}: line {number} is missing {missing.args[0]!r}") from None
        elif record.get("kind") == "combat_start":
            try:
                combat_starts[record["combat_seq"]] = record["snapshot"]
            except KeyError as missing:
                raise ValueError(f"{path}: line {number} is missing {missing.args[0]!r}") from None
        elif record.get("kind") == "run_end":
            end = record
    return LoggedRun(header=header, steps=steps, end=end, combat_starts=combat_starts)


def _logged_step(record: dict[str, Any]) -> LoggedStep:
    """Rebuild one ``step`` record. Raises ``KeyError`` naming a missing field."""
    return LoggedStep(
        step=record["step"],
        state=parse_state(record["state"]),
        raw=record["state"],
        legal=[parse_action(p) for p in record["legal"]],
        action=parse_action(record["action"]),
        changed=record["changed"],
        error=record["error"],
        choose_s=record["choose_s"],
        act_s=record["act_s"],
    )
