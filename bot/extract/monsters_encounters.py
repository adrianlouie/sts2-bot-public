"""Turn a raw ``ModelDump`` into validated ``monsters.json``, ``encounters.json``, ``acts.json``.

Sits in the middle of the offline data flow: ``tools/ModelDump`` (reads ``sts2.dll``) -> **this
module** (collapse Ascension levels, check the graph, join names, validate) -> ``data/<version>/``.
Everything here is a pure function of its inputs, so CI tests it on the small fixture
``bot/tests/fixtures/v0.111.1/extract/model_dump_monsters_sample.json`` with no game installed.

The raw dump (``tools/ModelDump``, ``MonsterDump.cs`` and ``EncounterDump.cs``) has, next to the
existing ``header``, ``cards`` and ``relics``::

    monster:   {class, id, in_act_pool, name_key, overrides, consts,
                levels: [{ascension, min_hp, max_hp, numbers, graph: {initial, states}}] x 11}
    state:     {kind: "move", id, follow_up, must_perform_once, effect, intents: [intent]}
             | {kind: "random", id, branches: [{to, weight, weight_lambda, repeat, max_times,
                                                 cooldown}]}
             | {kind: "conditional", id, branches: [{to, condition}]}
    intent:    {type, class_name, damage, repeats, card_count, computed}
    encounter: {class, id, in_act_pool, room_type, is_weak, tags, slots, possible_monsters,
                gives_rewards, overrides, consts, lineups,
                levels: [{ascension, min_gold, max_gold}] x 11}
    act:       {class, id, number_of_weak_encounters, weak, regular, elite, boss,
                boss_discovery_order}

``levels`` hold one entry per Ascension 0..10, because the game reads its numbers through
``AscensionHelper`` (``GetValueIfAscension``, ``HasAscension``). The output keeps one graph per
monster and collapses the levels into variants that start where a number first changes.

Rules, each from the game's code:
- The move graph has the same shape at every Ascension; only numbers change. A graph that differs
  is an error, not a second graph: the simulator reads one.
- A move's ``follow_up`` of ``None`` means "back to the initial state"
  (``MonsterMoveStateMachine.FindNextMoveState``), so it is legal.
- Monsters outside the act pools (summons, event and test monsters) may have no display name.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from bot.extract.output import build_items, check_unique, source, to_json_text, write_files
from bot.extract.schema import (
    SCHEMA_VERSION,
    Act,
    ActsFile,
    Encounter,
    EncountersFile,
    Monster,
    MonstersFile,
)

_LEVELS = list(range(11))  # AscensionLevel.None .. DoubleBoss


def _check_levels(kind: str, item_id: str, levels: list[dict[str, Any]]) -> None:
    """Raise ``ValueError`` unless ``levels`` is exactly Ascension 0..10 in order."""
    got = [level["ascension"] for level in levels]
    if got != _LEVELS:
        raise ValueError(f"{kind} {item_id}: expected levels for Ascension 0..10, got {got}")


def _split_graph(
    prefixes: list[str], graph: dict[str, Any], loc: dict[str, str]
) -> tuple[dict[str, Any], dict[str, list[dict[str, Any]]]]:
    """Split one level's graph into its shape and the intents of each move.

    Intents change with Ascension, the shape does not, so the shape is kept once and the intents go
    into the variants. A move's title is best effort: the game keys it ``<ID>.moves.<MOVE>.title``
    without the ``_MOVE`` suffix (``MonsterModel.GetBestiaryMoveName``), monsters that share a base
    class key it under the shared name's prefix, and some moves use another name
    (``HESITANT_SLICE``). ``prefixes`` are tried in order.
    """
    states: list[dict[str, Any]] = []
    intents: dict[str, list[dict[str, Any]]] = {}
    for state in sorted(graph["states"], key=lambda s: s["id"]):
        if state["kind"] == "move":
            move_key = state["id"].removesuffix("_MOVE")
            title = next(
                (loc[k] for p in prefixes if (k := f"{p}.moves.{move_key}.title") in loc), None
            )
            states.append(
                {
                    "kind": "move",
                    "id": state["id"],
                    "title": title,
                    "follow_up": state["follow_up"],
                    "must_perform_once": state["must_perform_once"],
                    "effect": state["effect"],
                }
            )
            intents[state["id"]] = state["intents"]
        else:
            states.append(dict(state))
    return {"initial": graph["initial"], "states": states}, intents


def _check_closed(monster_id: str, graph: dict[str, Any]) -> None:
    """Raise ``ValueError`` if the initial state or any transition names a missing state."""
    ids = {state["id"] for state in graph["states"]}
    if graph["initial"] not in ids:
        raise ValueError(f"monster {monster_id}: initial state {graph['initial']!r} is not a state")
    for state in graph["states"]:
        if state["kind"] == "move":
            targets = [state["follow_up"]]
        else:
            targets = [branch["to"] for branch in state["branches"]]
        for target in targets:
            if target is not None and target not in ids:
                raise ValueError(
                    f"monster {monster_id}: {state['id']} points to unknown state {target!r}"
                )


def _collapse(levels: list[dict[str, Any]], start_key: str) -> list[dict[str, Any]]:
    """Keep a level only where its values differ from the previous level's.

    Each level is a dict whose ``start_key`` is the Ascension; everything else is compared.
    """
    kept: list[dict[str, Any]] = []
    previous: str | None = None
    for level in levels:
        body = json.dumps({k: v for k, v in level.items() if k != start_key}, sort_keys=True)
        if body != previous:
            kept.append(level)
            previous = body
    return kept


def _monster(raw: dict[str, Any], loc: dict[str, str]) -> Monster:
    monster_id = raw["id"]
    _check_levels("monster", monster_id, raw["levels"])
    # The key is not always "<ID>.name": monsters that share a base class share its key.
    name_key = raw["name_key"]
    name = loc.get(name_key)
    if name is None and raw["in_act_pool"]:
        raise KeyError(f"no display name for {monster_id}: {name_key} is not in the .pck")
    prefixes = list(dict.fromkeys([monster_id, name_key.removesuffix(".name")]))

    shape: dict[str, Any] | None = None
    levels = []
    for level in raw["levels"]:
        level_shape, intents = _split_graph(prefixes, level["graph"], loc)
        if shape is None:
            shape = level_shape
            _check_closed(monster_id, shape)
        elif level_shape != shape:
            raise ValueError(
                f"monster {monster_id}: move graph at Ascension {level['ascension']} "
                "differs from Ascension 0"
            )
        levels.append(
            {
                "min_ascension": level["ascension"],
                "hp": {"min": level["min_hp"], "max": level["max_hp"]},
                "numbers": level["numbers"],
                "intents": intents,
            }
        )
    return Monster.model_validate(
        {
            "id": monster_id,
            "class_name": raw["class"],
            "in_act_pool": raw["in_act_pool"],
            "graph": shape,
            "variants": _collapse(levels, "min_ascension"),
            "overrides": raw["overrides"],
            "consts": raw["consts"],
            "text": {"name": name, "name_key": name_key},
        }
    )


def _encounter(raw: dict[str, Any], loc: dict[str, str]) -> Encounter:
    encounter_id = raw["id"]
    _check_levels("encounter", encounter_id, raw["levels"])
    title = loc.get(f"{encounter_id}.title")
    if title is None:
        raise KeyError(f"no title for {encounter_id}: {encounter_id}.title is not in the .pck")
    gold = [
        {"min_ascension": lv["ascension"], "min": lv["min_gold"], "max": lv["max_gold"]}
        for lv in raw["levels"]
    ]
    return Encounter.model_validate(
        {
            "id": encounter_id,
            "class_name": raw["class"],
            "in_act_pool": raw["in_act_pool"],
            "room_type": raw["room_type"],
            "is_weak": raw["is_weak"],
            "tags": raw["tags"],
            "slots": raw["slots"],
            "possible_monsters": sorted(raw["possible_monsters"]),
            "gives_rewards": raw["gives_rewards"],
            "gold": _collapse(gold, "min_ascension"),
            "lineups": raw["lineups"],
            "overrides": raw["overrides"],
            "consts": raw["consts"],
            "text": {"title": title, "title_key": f"{encounter_id}.title"},
        }
    )


def _act(raw: dict[str, Any]) -> Act:
    return Act.model_validate(
        {
            "id": raw["id"],
            "class_name": raw["class"],
            "deprecated": raw["class"].startswith("Deprecated"),
            "number_of_weak_encounters": raw["number_of_weak_encounters"],
            "weak": raw["weak"],
            "regular": raw["regular"],
            "elite": raw["elite"],
            "boss": raw["boss"],
            "boss_discovery_order": raw["boss_discovery_order"],
        }
    )


def _file_header(raw: dict[str, Any]) -> dict[str, Any]:
    return {
        "schema_version": SCHEMA_VERSION,
        "game_version": raw["header"]["game_version"],
        "source": source(raw),
    }


def build_monsters(raw: dict[str, Any], loc: dict[str, str]) -> MonstersFile:
    """Build ``monsters.json`` from a raw dump and the ``monsters`` localization table.

    Raises:
        KeyError: A monster in an act pool has no display name in ``loc``.
        ValueError: Duplicate ids; levels are not exactly Ascension 0..10; the move graph differs
            between Ascensions or is not closed.
    """
    check_unique(raw["monsters"], "monster")
    monsters = build_items(raw["monsters"], "monster", lambda m: _monster(m, loc))
    return MonstersFile(**_file_header(raw), monsters=monsters)


def build_encounters(raw: dict[str, Any], loc: dict[str, str]) -> EncountersFile:
    """Build ``encounters.json`` from a raw dump and the ``encounters`` localization table.

    Raises:
        KeyError: An encounter has no title in ``loc``.
        ValueError: Duplicate ids, or levels that are not exactly Ascension 0..10.
    """
    check_unique(raw["encounters"], "encounter")
    encounters = build_items(raw["encounters"], "encounter", lambda e: _encounter(e, loc))
    return EncountersFile(**_file_header(raw), encounters=encounters)


def build_acts(raw: dict[str, Any]) -> ActsFile:
    """Build ``acts.json`` from a raw dump.

    Raises:
        ValueError: The dump has duplicate act ids.
    """
    check_unique(raw["acts"], "act")
    acts = build_items(raw["acts"], "act", _act)
    return ActsFile(**_file_header(raw), acts=acts)


def check_references(monsters: MonstersFile, encounters: EncountersFile, acts: ActsFile) -> None:
    """Raise ``ValueError`` listing every id that names something missing from the three files."""
    monster_ids = {m.id for m in monsters.monsters}
    encounter_ids = {e.id for e in encounters.encounters}
    problems = []
    for encounter in encounters.encounters:
        named = set(encounter.possible_monsters)
        for lineup in encounter.lineups or []:
            named |= {monster for monster, _slot in lineup.monsters}
        problems += [
            f"encounter {encounter.id} -> monster {m}" for m in sorted(named - monster_ids)
        ]
    for act in acts.acts:
        named = {*act.weak, *act.regular, *act.elite, *act.boss, *act.boss_discovery_order}
        problems += [f"act {act.id} -> encounter {e}" for e in sorted(named - encounter_ids)]
    if problems:
        raise ValueError("dangling references: " + "; ".join(problems))


def write_data(
    raw: dict[str, Any],
    monsters_loc: dict[str, str],
    encounters_loc: dict[str, str],
    out_root: Path,
    installed_version: str,
    *,
    check: bool = False,
) -> list[Path]:
    """Write ``monsters.json``, ``encounters.json`` and ``acts.json`` under ``out_root/<version>``.

    Returns the files written, or, with ``check=True``, the files that are missing or differ from
    what the dump would produce (nothing is written). The version comes from the dump and must
    equal ``installed_version``.

    Raises:
        ValueError: The dump's game version is not the installed one, or a reference dangles.
    """
    monsters = build_monsters(raw, monsters_loc)
    encounters = build_encounters(raw, encounters_loc)
    acts = build_acts(raw)
    check_references(monsters, encounters, acts)
    files = {
        "monsters.json": to_json_text(monsters),
        "encounters.json": to_json_text(encounters),
        "acts.json": to_json_text(acts),
    }
    return write_files(
        files, out_root, raw["header"]["game_version"], installed_version, check=check
    )
