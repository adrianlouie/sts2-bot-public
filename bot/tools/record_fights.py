"""Record live fights and export them as fixtures for the simulator's differential test.

A developer tool at the start of the offline data flow for the sim (game -> bridge -> run log ->
this tool -> ``sim/tests/fixtures/<version>/fights/*.json`` -> Rust replay, plan step 4.5a).
``record`` plays runs of any character (the 3.2 heuristic agent by default, which reaches Acts 2 and
3) on the disposable profile; each fight's run log holds the mod's snapshot (RNG streams, deck in
order, relics, monsters) and every step the agent took. ``export`` turns the logs into one compact
fixture per fight, of any character and act: the snapshot, the act, the steps with the bulky rules
text dropped, and how the fight ended (step 4.7a; until then only Ironclad Act 1 was exported).

Usage::

    uv run python -m bot.tools.record_fights record --runs 15 --seed 4700 --character SILENT
    uv run python -m bot.tools.record_fights export --log-dir runs/fights-4.7
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections.abc import Collection, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from bot.runlog import LoggedFight, LoggedRun, load_run

TARGET_VERSION = "v0.111.1"
# Schema 2 (step 4.5c): every state carries ``actions_running``, and a fight is exported only when
# each state was read with the game's action queue idle. Schema 3 (step 4.7a) adds ``act``; the
# sim reads a schema 2 file as Act 1, the only act the 4.5c exporter let through.
FIXTURE_SCHEMA = 3
DATA_ROOT = Path("data")
FIXTURE_ROOT = Path("sim/tests/fixtures")
# A 64-bit Steam ID starts like this; the bridge's /profiles answer holds one, so no fixture may.
_STEAM_ID = re.compile(r"7656119\d{10}")


class ModTooOldError(RuntimeError):
    """The installed bridge mod does not report ``actions_running`` (older than step 4.5c)."""


def require_actions_running(raw: dict[str, Any]) -> None:
    """Refuse a mod whose state lacks ``actions_running``.

    Without it the client may read a state while the played card's effects are still landing, and
    every fixture recorded that way would show the sim wrong (found in step 4.5b).

    Raises:
        ModTooOldError: The field is missing; rebuild and install the mod, then restart the game.
    """
    if "actions_running" not in raw:
        raise ModTooOldError(
            "the bridge state has no actions_running: install the mod built for step 4.5c "
            "(`dotnet build -c Release` in mod/) and restart the game"
        )


@dataclass(frozen=True)
class Skipped:
    """A fight that was not exported, and why."""

    run: str
    combat_seq: int
    reason: str


def characters_in_data(version: str = TARGET_VERSION) -> list[str]:
    """The playable characters of a game version, as the bridge names them (``IRONCLAD``).

    Read from the ``character`` field of ``data/<version>/cards.json``, so a patch that adds a
    character needs no edit here.
    """
    cards = json.loads((DATA_ROOT / version / "cards.json").read_text(encoding="utf-8"))["cards"]
    return sorted({c["character"].upper() for c in cards if c.get("character")})


def _powers(raw: list[dict[str, Any]] | None) -> list[dict[str, Any]]:
    """A power list as id and amount; the descriptions are bulk the replay does not read."""
    return [{"id": p.get("id"), "amount": p.get("amount")} for p in raw or []]


def _compact_enemy(enemy: dict[str, Any]) -> dict[str, Any]:
    """An enemy without its text: ids, numbers, intent type and label, and the debug block."""
    return {
        "entity_id": enemy.get("entity_id"),
        "combat_id": enemy.get("combat_id"),
        "hp": enemy.get("hp"),
        "max_hp": enemy.get("max_hp"),
        "block": enemy.get("block"),
        "status": _powers(enemy.get("status")),
        "intents": [
            {"type": i.get("type"), "label": i.get("label")} for i in enemy.get("intents", [])
        ],
        "debug": enemy.get("debug"),
    }


def _compact_card(card: dict[str, Any]) -> dict[str, Any]:
    """A hand card as the replay compares it: id, upgrade, cost and whether it can be played."""
    return {
        "id": card.get("id"),
        "upgraded": card.get("is_upgraded"),
        "cost": card.get("cost"),
        "star_cost": card.get("star_cost"),
        "can_play": card.get("can_play"),
    }


def compact_state(raw: dict[str, Any]) -> dict[str, Any]:
    """The part of a raw combat state the differential test reads.

    Kept: the battle (enemies by slot, intents), the player's numbers, hand, relics, potions and
    debug block, and the choice prompt of a ``hand_select`` or ``card_select`` screen. Dropped: card
    and power descriptions, keywords and the sorted pile lists the debug block replaces.
    """
    player = raw.get("player") or {}
    battle = raw.get("battle") or {}
    out: dict[str, Any] = {
        "state_type": raw.get("state_type"),
        "actions_running": raw.get("actions_running"),
    }
    if battle:
        out["battle"] = {
            "round": battle.get("round"),
            "turn": battle.get("turn"),
            "is_play_phase": battle.get("is_play_phase"),
            "enemies": [_compact_enemy(e) for e in battle.get("enemies", [])],
        }
    out["player"] = {
        "hp": player.get("hp"),
        "max_hp": player.get("max_hp"),
        "block": player.get("block"),
        "energy": player.get("energy"),
        "max_energy": player.get("max_energy"),
        "gold": player.get("gold"),
        "status": _powers(player.get("status")),
        "hand": [_compact_card(c) for c in player.get("hand", [])],
        "draw_pile_count": player.get("draw_pile_count"),
        "discard_pile_count": player.get("discard_pile_count"),
        "exhaust_pile_count": player.get("exhaust_pile_count"),
        "relics": [
            {"id": r.get("id"), "counter": r.get("counter")} for r in player.get("relics", [])
        ],
        "potions": [{"id": p.get("id"), "slot": p.get("slot")} for p in player.get("potions", [])],
        "debug": player.get("debug"),
    }
    # Character resources appear only for the characters that have them (mod: StateBuilder).
    # Kept as ids and numbers so a fixture records them before the sim models them (step 4.7a).
    for key in ("stars", "orb_slots", "orb_empty_slots"):
        if player.get(key) is not None:
            out["player"][key] = player[key]
    if player.get("orbs") is not None:
        out["player"]["orbs"] = [
            {
                "id": o.get("id"),
                "passive_val": o.get("passive_val"),
                "evoke_val": o.get("evoke_val"),
            }
            for o in player["orbs"]
        ]
    if player.get("pets") is not None:
        out["player"]["pets"] = [
            {
                "id": p.get("id"),
                "alive": p.get("alive"),
                "hp": p.get("hp"),
                "max_hp": p.get("max_hp"),
                "block": p.get("block"),
                "status": _powers(p.get("status")),
            }
            for p in player["pets"]
        ]
    for prompt in ("hand_select", "card_select", "bundle_select"):
        if prompt in raw:
            out[prompt] = raw[prompt]
    return out


def _outcome(run: LoggedRun, fight: LoggedFight) -> str:
    """How a fight ended: ``won`` if the run moved on to rewards, ``lost`` on game over."""
    last = fight.steps[-1]
    later = [s for s in run.steps if s.step > last.step]
    after = later[0].raw.get("state_type") if later else None
    if after is None and run.end and run.end.get("final_state"):
        after = run.end["final_state"].get("state_type")
    if after == "game_over":
        return "lost"
    if after in ("rewards", "card_reward", "map", "event", "rest_site", "treasure", "shop"):
        return "won"
    return "unknown"


def fixture_of(run: LoggedRun, fight: LoggedFight, run_id: str, act: int) -> dict[str, Any]:
    """One fight of act ``act`` as a fixture. ``fight.snapshot`` must not be ``None``."""
    assert fight.snapshot is not None
    return {
        "schema": FIXTURE_SCHEMA,
        "game_version": run.header["game_version"],
        "character": run.header["character"],
        "act": act,
        "source": run_id,
        "combat_seq": fight.combat_seq,
        "encounter_id": fight.snapshot.get("encounter_id"),
        "snapshot": fight.snapshot,
        "steps": [
            {
                "step": s.step,
                "state": compact_state(s.raw),
                "action": s.action.to_payload(),
                "changed": s.changed,
                "error": s.error,
            }
            for s in fight.steps
        ],
        "outcome": _outcome(run, fight),
    }


def export(
    log_dir: Path,
    out_dir: Path,
    version: str = TARGET_VERSION,
    acts: Collection[int] | None = None,
) -> tuple[list[Path], list[Skipped]]:
    """Write one fixture per recorded fight under ``out_dir``; return the files and the skips.

    A log of another game version is refused outright (a fixture of the wrong version would make
    every sim divergence meaningless). Every character is exported, and every act unless ``acts``
    names the ones to keep. A fight is skipped, with its reason, when it has no snapshot, the
    snapshot names another version or another character than the log, the state has no act or an
    act not in ``acts``, or a file already exists.

    Raises:
        ValueError: A log is from another game version, or a fixture holds a Steam ID.
    """
    written: list[Path] = []
    skipped: list[Skipped] = []
    out_dir.mkdir(parents=True, exist_ok=True)
    for path in sorted(log_dir.glob(f"{version}/*.jsonl")):
        run = load_run(path)
        if run.header.get("game_version") != version:
            raise ValueError(f"{path}: log is from {run.header.get('game_version')}, not {version}")
        for fight in run.fights():
            if fight.snapshot is None:
                skipped.append(Skipped(path.stem, fight.combat_seq, "no snapshot from the mod"))
                continue
            if fight.snapshot.get("game_version") != version:
                skipped.append(
                    Skipped(
                        path.stem,
                        fight.combat_seq,
                        f"snapshot is {fight.snapshot.get('game_version')}",
                    )
                )
                continue
            snap_character = (fight.snapshot.get("player") or {}).get("character")
            if snap_character != run.header.get("character"):
                skipped.append(
                    Skipped(
                        path.stem,
                        fight.combat_seq,
                        f"snapshot character {snap_character} but the log is "
                        f"{run.header.get('character')}",
                    )
                )
                continue
            act = (fight.steps[0].raw.get("run") or {}).get("act")
            if not isinstance(act, int) or isinstance(act, bool) or act < 1:
                skipped.append(Skipped(path.stem, fight.combat_seq, "no act in the state"))
                continue
            if acts is not None and act not in acts:
                skipped.append(
                    Skipped(
                        path.stem,
                        fight.combat_seq,
                        f"act {act} is not one of the acts asked for",
                    )
                )
                continue
            running = [s.raw.get("actions_running") for s in fight.steps]
            if any(r is None for r in running):
                skipped.append(
                    Skipped(
                        path.stem,
                        fight.combat_seq,
                        "state without actions_running (older mod)",
                    )
                )
                continue
            if any(running):
                skipped.append(
                    Skipped(
                        path.stem,
                        fight.combat_seq,
                        "state logged while actions were running",
                    )
                )
                continue
            target = (
                out_dir / f"{path.stem}-f{fight.combat_seq}-{fight.snapshot['encounter_id']}.json"
            )
            text = json.dumps(fixture_of(run, fight, path.stem, act), separators=(",", ":"))
            if _STEAM_ID.search(text):
                raise ValueError(f"{target.name}: looks like it holds a Steam ID; not written")
            if target.exists():
                skipped.append(Skipped(path.stem, fight.combat_seq, "fixture already exists"))
                continue
            target.write_text(text + "\n", encoding="utf-8")
            written.append(target)
    return written, skipped


def record(
    runs: int,
    seed: int,
    log_dir: Path,
    agent: str = "heuristic-3.2",
    character: str = "IRONCLAD",
) -> list[Path]:
    """Play ``runs`` live ``character`` runs; log them and each fight's snapshot to ``log_dir``.

    The default agent is the 3.2 one: it reaches Acts 2 and 3, where the 3.1 combat-only agent
    seldom leaves Act 1.

    Raises:
        ValueError: ``character`` is not playable in the data; raised before the game is touched.
    """
    from bot.agents.compare import AGENTS, play_agent
    from bot.bridge.client import BridgeClient

    known = characters_in_data()
    if character not in known:
        raise ValueError(f"unknown character {character}; the data has {', '.join(known)}")
    client = BridgeClient()
    require_actions_running(client.get_raw_state())
    return play_agent(client, agent, AGENTS[agent], runs, seed, character, log_dir, print)


def main(argv: Sequence[str] | None = None) -> int:
    """Command line entry: ``record`` plays live, ``export`` writes the fixtures."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    rec = sub.add_parser("record", help="play live runs and log them")
    rec.add_argument("--runs", type=int, default=15)
    rec.add_argument("--seed", type=int, default=4500, help="first agent seed")
    rec.add_argument("--agent", default="heuristic-3.2")
    rec.add_argument("--character", default="IRONCLAD")
    rec.add_argument("--log-dir", type=Path, default=Path("runs/fights-4.7"))
    exp = sub.add_parser("export", help="write one fixture per recorded fight")
    exp.add_argument("--log-dir", type=Path, default=Path("runs/fights-4.7"))
    exp.add_argument("--version", default=TARGET_VERSION)
    exp.add_argument("--out", type=Path, default=None, help="default sim/tests/fixtures/<v>/fights")
    exp.add_argument(
        "--act",
        type=int,
        action="append",
        default=None,
        help="keep only this act (repeat for several); default every act",
    )
    args = parser.parse_args(argv)
    if args.command == "record":
        record(args.runs, args.seed, args.log_dir, args.agent, args.character)
        return 0
    out = args.out or FIXTURE_ROOT / args.version / "fights"
    written, skipped = export(args.log_dir, out, args.version, set(args.act) if args.act else None)
    print(f"wrote {len(written)} fixtures to {out}")
    for item in skipped:
        print(f"skipped {item.run} fight {item.combat_seq}: {item.reason}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
