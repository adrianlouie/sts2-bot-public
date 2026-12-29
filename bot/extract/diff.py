"""Compare two ``data/<version>/`` folders and report what a patch changed.

Sits at the end of the offline data flow (game -> extract -> ``data/<version>/`` -> **this diff**).
It is the first step of the patch pipeline (plan Phase 7): after a Steam update the extractors write
a new version folder, and this report says which items are new or removed, which numbers moved, and
which mechanics are new, so the simulator, the differential test and the models know what to redo.

It compares *semantic views*, not raw JSON. A raw recursive diff reports every shifted list index
and every compiler-generated name as a change (the v0.107.1 to v0.111.1 prototype showed 221 such
"changes" in monster move hints alone). Instead each item is normalised to a flat dict of keyed
values: vars by name, upgrades by level, monster numbers per Ascension, sets as sets. Each key
belongs to one category:

- ``numbers``    values the simulator reads (a var, a cost, HP, gold)
- ``properties`` classification and flags (rarity, type, keywords, tags)
- ``hooks``      which code runs (``overrides``, a monster's moves, an ancient's offers)
- ``text``       rules text only
- ``code_hints`` IL hints that are informational (a monster move's reads, ``IsAllowed``)

The data is read as raw JSON, not through the pydantic models, so a file from an older schema
version still loads. The ``normalize_*`` functions index the fields they need directly, so a file
that lacks one fails with the field's name (``load_version`` names the file); re-extract it.
"""

from __future__ import annotations

import json
import re
from collections.abc import Callable, Iterator
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Literal

from pydantic import BaseModel, ConfigDict

Category = Literal["numbers", "properties", "hooks", "text", "code_hints"]
CATEGORIES: tuple[Category, ...] = ("numbers", "properties", "hooks", "text", "code_hints")

# One view value: its category and the value. A value is a scalar, a ``frozenset`` (compared as a
# set) or a ``list`` (compared in order).
Entry = tuple[Category, Any]
View = dict[str, Entry]

# ``A3.hp.max``: a value that depends on the Ascension (monster HP and numbers, encounter gold).
_ASCENSION_KEY = re.compile(r"^A(\d+)\.(.+)$")


class _Model(BaseModel):
    """Base: reject unknown fields, like the data models in ``bot.extract.schema``."""

    model_config = ConfigDict(extra="forbid")


class Change(_Model):
    """One value that differs between the two versions. ``None`` means "absent on that side"."""

    field: str
    old: Any
    new: Any


def _out(value: Any) -> Any:
    """A view value as it appears in a report: sets and tuples become sorted or plain lists."""
    if isinstance(value, frozenset):
        return sorted(value)
    if isinstance(value, tuple):
        return list(value)
    return value


def _same(old: Any, new: Any) -> bool:
    """Equal values. ``8`` and ``8.0`` are the same number, but ``True`` is not ``1``."""
    if isinstance(old, bool) != isinstance(new, bool):
        return False
    return bool(old == new)


def collapse_ascensions(changes: list[Change]) -> list[Change]:
    """Merge the same change at consecutive Ascensions into one ranged change.

    ``A0.hp.max`` through ``A3.hp.max`` with the same old and new value becomes ``hp.max@A0-A3``.
    Changes that do not depend on the Ascension pass through. The result is sorted by field.
    """
    plain: list[Change] = []
    groups: dict[tuple[str, str], list[int]] = {}
    values: dict[tuple[str, str], tuple[Any, Any]] = {}
    for change in changes:
        match = _ASCENSION_KEY.match(change.field)
        if match is None:
            plain.append(change)
            continue
        key = (match[2], json.dumps([change.old, change.new], sort_keys=True, default=str))
        groups.setdefault(key, []).append(int(match[1]))
        values[key] = (change.old, change.new)

    ranged: list[tuple[str, int, Change]] = []
    for (rest, _), levels in groups.items():
        old, new = values[(rest, _)]
        for low, high in _runs(sorted(levels)):
            label = f"A{low}" if low == high else f"A{low}-A{high}"
            ranged.append((rest, low, Change(field=f"{rest}@{label}", old=old, new=new)))
    merged = [(c.field, -1, c) for c in plain] + [(rest, low, c) for rest, low, c in ranged]
    return [c for _, _, c in sorted(merged, key=lambda t: (t[0], t[1]))]


def _runs(levels: list[int]) -> list[tuple[int, int]]:
    """Group sorted integers into runs of consecutive values: ``[0,1,2,5]`` -> ``[(0,2),(5,5)]``."""
    runs: list[tuple[int, int]] = []
    for level in levels:
        if runs and level == runs[-1][1] + 1:
            runs[-1] = (runs[-1][0], level)
        else:
            runs.append((level, level))
    return runs


def compare_views(old: View, new: View) -> dict[Category, list[Change]]:
    """The differences between two views, grouped by category in the fixed category order.

    A key on one side only is a change from or to ``None``. Categories with no change are left out.
    """
    found: dict[Category, list[Change]] = {c: [] for c in CATEGORIES}
    for key in sorted(set(old) | set(new)):
        old_category, old_value = old.get(key, (None, None))
        new_category, new_value = new.get(key, (None, None))
        if _same(old_value, new_value):
            continue
        category = new_category or old_category
        if category is None:  # unreachable: every key came from one of the two views
            raise KeyError(key)
        found[category].append(Change(field=key, old=_out(old_value), new=_out(new_value)))
    return {c: collapse_ascensions(changes) for c, changes in found.items() if changes}


class ItemChange(_Model):
    """What changed in one item that exists in both versions, by category."""

    id: str
    numbers: list[Change] = []
    properties: list[Change] = []
    hooks: list[Change] = []
    text: list[Change] = []
    code_hints: list[Change] = []


class KindDiff(_Model):
    """The new, removed and changed items of one content kind (cards, relics, ...)."""

    kind: str
    new: list[str]
    removed: list[str]
    changed: list[ItemChange]


class NewMechanic(_Model):
    """A value that exists in the new version and never appeared in the old one."""

    vocabulary: str  # for example "cards.override" or "encounters.tag"
    value: str
    introduced_by: list[str]  # the ids of the items that use it


class PatchReport(_Model):
    """Everything a patch changed between two ``data/<version>/`` folders."""

    old_version: str
    new_version: str
    kinds_compared: list[str]
    only_in_old: list[str]  # a kind with a data file in the old folder only: not compared
    only_in_new: list[str]
    kinds: list[KindDiff]
    new_mechanics: list[NewMechanic]


# ---- views: one small normaliser per kind ------------------------------------------------------


def _put(view: View, category: Category, key: str, value: Any) -> None:
    view[key] = (category, value)


def _set(view: View, category: Category, key: str, values: Any) -> None:
    view[key] = (category, frozenset(values))


def _vars(view: View, prefix: str, raw_vars: list[dict[str, Any]]) -> None:
    """Vars by name. A ``StringVar`` carries text, not a number (``Dumper.DumpVars``)."""
    for var in raw_vars:
        if var["kind"] == "StringVar":
            _put(view, "properties", f"{prefix}vars.{var['name']}", var["text"])
        else:
            _put(view, "numbers", f"{prefix}vars.{var['name']}", var["base"])


def _consts(view: View, consts: dict[str, Any]) -> None:
    for name, value in consts.items():
        _put(view, "numbers", f"consts.{name}", value)


def _text(view: View, text: dict[str, Any], fields: tuple[str, ...]) -> None:
    for name in fields:
        if name in text:
            _put(view, "text", f"text.{name}", text[name])


def _flags(view: View, item: dict[str, Any], names: tuple[str, ...]) -> None:
    """Classification fields copied as they are into ``properties``."""
    for name in names:
        if name in item:
            _put(view, "properties", name, item[name])


def _cost(view: View, prefix: str, name: str, cost: dict[str, Any] | None) -> None:
    if cost is not None:
        _put(view, "numbers", f"{prefix}{name}.energy", cost["energy"])
        _put(view, "properties", f"{prefix}{name}.x", cost["x"])


def normalize_card(card: dict[str, Any]) -> View:
    """A card's view: cost and vars (also per upgrade level), flags, hooks and rules text."""
    view: View = {}
    _cost(view, "", "cost", card["cost"])
    _cost(view, "", "star_cost", card["star_cost"])
    _vars(view, "", card["vars"])
    _consts(view, card["consts"])
    for upgrade in card["upgrades"]:
        prefix = f"upgrade{upgrade['level']}."
        _cost(view, prefix, "cost", upgrade["cost"])
        _cost(view, prefix, "star_cost", upgrade["star_cost"])
        _vars(view, prefix, upgrade["vars"])
        _set(view, "properties", f"{prefix}keywords", upgrade["keywords"])
    _flags(
        view,
        card,
        (
            "type", "rarity", "target", "pool", "character", "multiplayer", "generated_in_combat",
            "generated_by_modifiers", "gains_block", "orb_evoke_type", "upgrade_in_effect_code",
            "deprecated",
        ),
    )  # fmt: skip
    _set(view, "properties", "keywords", card["keywords"])
    _set(view, "properties", "tags", card["tags"])
    _set(view, "hooks", "overrides", card["overrides"])
    _text(view, card["text"], ("title", "description"))
    return view


def normalize_relic(relic: dict[str, Any]) -> View:
    """A relic's view: vars, consts, price, flags, hooks and rules text."""
    view: View = {}
    _vars(view, "", relic["vars"])
    _consts(view, relic["consts"])
    _put(view, "numbers", "merchant_cost", relic["merchant_cost"])
    _flags(
        view,
        relic,
        (
            "rarity", "pool", "character", "allowed_in_shops", "stackable", "used_up",
            "show_counter", "has_upon_pickup_effect", "spawns_pets", "adds_pet", "deprecated",
        ),
    )  # fmt: skip
    _set(view, "hooks", "overrides", relic["overrides"])
    _text(view, relic["text"], ("title", "description", "flavor"))
    return view


def normalize_potion(potion: dict[str, Any]) -> View:
    """A potion's view: vars, consts, flags, hooks and rules text."""
    view: View = {}
    _vars(view, "", potion["vars"])
    _consts(view, potion["consts"])
    _flags(
        view,
        potion,
        (
            "rarity",
            "usage",
            "target",
            "pool",
            "character",
            "can_be_generated_in_combat",
            "deprecated",
        ),
    )
    _set(view, "hooks", "overrides", potion["overrides"])
    _text(view, potion["text"], ("title", "description"))
    return view


def normalize_power(power: dict[str, Any]) -> View:
    """A power's view: vars, consts, flags, hooks and rules text (with the amount templates)."""
    view: View = {}
    _vars(view, "", power["vars"])
    _consts(view, power["consts"])
    _flags(
        view,
        power,
        ("type", "stack_type", "instance_type", "allow_negative", "scale_in_multiplayer"),
    )
    _set(view, "hooks", "overrides", power["overrides"])
    _text(view, power["text"], ("title", "description", "smart_description", "remote_description"))
    return view


# ``AscensionLevel.None`` through ``DoubleBoss`` (``MegaCrit.Sts2.Core.Entities.Ascension``).
_ASCENSIONS = range(11)


def _variant_at(variants: list[dict[str, Any]], ascension: int) -> dict[str, Any]:
    """The variant in force at ``ascension``: the last one that starts at or below it."""
    chosen = variants[0]
    for variant in variants:
        if variant["min_ascension"] <= ascension:
            chosen = variant
    return chosen


def _hint(view: View, key: str, lambda_ref: dict[str, Any] | None) -> None:
    """What a lambda or method reads and the literals it uses, as informational ``code_hints``."""
    if lambda_ref is not None:
        _set(view, "code_hints", f"{key}.reads", lambda_ref["reads"])
        _set(view, "code_hints", f"{key}.literals", (str(x) for x in lambda_ref["literals"]))


def _random_branches(view: View, state: dict[str, Any]) -> None:
    """A ``RandomBranchState``: each branch's weight and limits. A repeated target gets ``#n``."""
    seen: dict[str, int] = {}
    for branch in state["branches"]:
        target = branch["to"]
        seen[target] = seen.get(target, 0) + 1
        tag = target if seen[target] == 1 else f"{target}#{seen[target]}"
        base = f"branch.{state['id']}->{tag}"
        _put(view, "numbers", f"{base}.weight", branch["weight"])
        _put(view, "numbers", f"{base}.max_times", branch["max_times"])
        _put(view, "numbers", f"{base}.cooldown", branch["cooldown"])
        _put(view, "properties", f"{base}.repeat", branch["repeat"])
        _hint(view, f"{base}.weight_lambda", branch["weight_lambda"])


def _graph(view: View, graph: dict[str, Any]) -> None:
    """A monster's move graph: its shape, branch weights and (as hints) what the code reads."""
    _put(view, "properties", "graph.initial", graph["initial"])
    _set(view, "hooks", "graph.states", (s["id"] for s in graph["states"]))
    for state in graph["states"]:
        sid = state["id"]
        if state["kind"] == "move":
            _put(view, "properties", f"follow_up.{sid}", state["follow_up"])
            _put(view, "properties", f"must_perform_once.{sid}", state["must_perform_once"])
            _hint(view, f"effect.{sid}", state["effect"])
        elif state["kind"] == "random":
            _random_branches(view, state)
        else:
            targets = [b["to"] for b in state["branches"]]
            _put(view, "properties", f"conditions.{sid}.targets", targets)
            for index, branch in enumerate(state["branches"]):
                _hint(view, f"condition.{sid}.{index}", branch["condition"])


def normalize_monster(monster: dict[str, Any]) -> View:
    """A monster's view: the move graph, and per Ascension its HP, numbers and move intents.

    Ascension variants are expanded to one value per level, so a patch that moves a variant
    boundary without changing a value is not a change (``MonsterVariant`` in ``schema.py``).
    """
    view: View = {}
    _flags(view, monster, ("in_act_pool",))
    _set(view, "hooks", "overrides", monster["overrides"])
    _consts(view, monster["consts"])
    _graph(view, monster["graph"])
    _text(view, monster["text"], ("name",))
    for ascension in _ASCENSIONS:
        variant = _variant_at(monster["variants"], ascension)
        prefix = f"A{ascension}."
        _put(view, "numbers", f"{prefix}hp.min", variant["hp"]["min"])
        _put(view, "numbers", f"{prefix}hp.max", variant["hp"]["max"])
        for name, value in variant["numbers"].items():
            _put(view, "numbers", f"{prefix}numbers.{name}", value)
        for move, intents in variant["intents"].items():
            for index, intent in enumerate(intents):
                base = f"{prefix}intent.{move}.{index}"
                for number in ("damage", "repeats", "card_count"):
                    _put(view, "numbers", f"{base}.{number}", intent[number])
                _put(view, "properties", f"{base}.type", intent["type"])
                _set(view, "properties", f"{base}.computed", intent["computed"])
    return view


def normalize_encounter(encounter: dict[str, Any]) -> View:
    """An encounter's view: flags, which monsters it can field, and gold per Ascension."""
    view: View = {}
    _flags(view, encounter, ("room_type", "is_weak", "in_act_pool", "gives_rewards"))
    _set(view, "properties", "tags", encounter["tags"])
    _set(view, "properties", "possible_monsters", encounter["possible_monsters"])
    _put(view, "properties", "slots", list(encounter["slots"]))
    lineups = encounter["lineups"]
    _put(
        view,
        "properties",
        "lineups",
        None
        if lineups is None
        else frozenset("+".join(f"{m}@{slot}" for m, slot in x["monsters"]) for x in lineups),
    )
    for ascension in _ASCENSIONS:
        gold = _variant_at(encounter["gold"], ascension)
        _put(view, "numbers", f"A{ascension}.gold.min", gold["min"])
        _put(view, "numbers", f"A{ascension}.gold.max", gold["max"])
    _set(view, "hooks", "overrides", encounter["overrides"])
    _consts(view, encounter["consts"])
    _text(view, encounter["text"], ("title",))
    return view


def normalize_act(act: dict[str, Any]) -> View:
    """An act's view: how many weak fights it rolls and which encounters it can pick."""
    view: View = {}
    _put(view, "numbers", "number_of_weak_encounters", act["number_of_weak_encounters"])
    _flags(view, act, ("deprecated",))
    for name in ("weak", "regular", "elite", "boss"):
        _set(view, "properties", name, act[name])
    _put(view, "properties", "boss_discovery_order", list(act["boss_discovery_order"]))
    return view


def normalize_event(event: dict[str, Any]) -> View:
    """An event's view: flags, pages and options, handlers, commands, offers and the hints."""
    view: View = {}
    _vars(view, "", event["vars"])
    _consts(view, event["consts"])
    _flags(
        view,
        event,
        (
            "kind", "loc_table", "is_shared", "layout_type", "in_pool", "canonical_encounter",
            "deprecated",
        ),
    )  # fmt: skip
    _set(view, "hooks", "overrides", event["overrides"])
    _set(view, "hooks", "commands", event["commands"])
    _set(view, "hooks", "offers", event["offers"])
    _set(view, "hooks", "handlers", (h["name"] for h in event["handlers"]))
    for kind, ids in event["references"].items():
        _set(view, "hooks", f"references.{kind}", ids)
    _set(view, "properties", "pages", (p["id"] for p in event["pages"]))
    for page in event["pages"]:
        base = f"page.{page['id']}"
        _put(view, "text", f"{base}.description", page["description"])
        _set(view, "properties", f"{base}.options", (o["id"] for o in page["options"]))
        for option in page["options"]:
            key = f"{base}.option.{option['id']}"
            _put(view, "text", f"{key}.title", option["title"])
            _put(view, "text", f"{key}.description", option["description"])
            _put(view, "hooks", f"{key}.handler", option["handler"])
    _hint(view, "is_allowed", event["is_allowed"])
    _text(view, event["text"], ("title", "epithet"))
    return view


def normalize_event_pools(pools: dict[str, Any]) -> View:
    """Where events can appear: each act's events and ancients, and the shared lists."""
    view: View = {}
    for act in pools["acts"]:
        _set(view, "properties", f"acts.{act['act']}.events", act["events"])
        _set(view, "properties", f"acts.{act['act']}.ancients", act["ancients"])
    _set(view, "properties", "shared_events", pools["shared_events"])
    _set(view, "properties", "shared_ancients", pools["shared_ancients"])
    return view


@dataclass(frozen=True)
class _Kind:
    """A content kind: how to view one item, and optionally a second block beside the items."""

    name: str
    normalize: Callable[[dict[str, Any]], View]
    extra_key: str | None = None  # a file key compared as one pseudo-item: events.json "pools"
    normalize_extra: Callable[[dict[str, Any]], View] | None = None


# Report order. The data file is ``<name>.json`` and holds its items under the same key.
KINDS: tuple[_Kind, ...] = (
    _Kind("cards", normalize_card),
    _Kind("relics", normalize_relic),
    _Kind("potions", normalize_potion),
    _Kind("powers", normalize_power),
    _Kind("events", normalize_event, "pools", normalize_event_pools),
    _Kind("monsters", normalize_monster),
    _Kind("encounters", normalize_encounter),
    _Kind("acts", normalize_act),
)


# ---- loading and comparing ---------------------------------------------------------------------


@dataclass(frozen=True)
class VersionData:
    """One ``data/<version>/`` folder, read as raw JSON."""

    version: str
    schema_version: int
    kinds: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    extras: dict[str, dict[str, Any]] = field(default_factory=dict)  # kind -> its extra block


def load_version(data_root: Path, version: str) -> VersionData:
    """Read the data files of ``data_root/<version>``, checking that they belong to it.

    A kind whose file is missing is simply absent from the result (a patch may add a kind).

    Raises:
        FileNotFoundError: The folder does not exist.
        ValueError: A file's ``game_version`` is not the folder's name, the files disagree on
            ``schema_version``, or the folder has no data file we know.
    """
    folder = data_root / version
    if not folder.is_dir():
        raise FileNotFoundError(f"no data folder {folder}")
    kinds: dict[str, list[dict[str, Any]]] = {}
    extras: dict[str, dict[str, Any]] = {}
    schemas: set[int] = set()
    for kind in KINDS:
        path = folder / f"{kind.name}.json"
        if not path.is_file():
            continue
        try:
            body = json.loads(path.read_text(encoding="utf-8"))
            if body["game_version"] != version:
                raise ValueError(
                    f"{path} is for {body['game_version']} but the folder is {version}"
                )
            schemas.add(body["schema_version"])
            kinds[kind.name] = body[kind.name]
            if kind.extra_key is not None:
                extras[kind.name] = body[kind.extra_key]
        except json.JSONDecodeError as error:
            raise ValueError(f"{path} is not valid JSON: {error}") from error
        except (KeyError, TypeError) as error:
            raise ValueError(f"{path} is missing or has a wrong {error}: re-extract it") from error
    if not kinds:
        raise ValueError(f"{folder} has no data files we know")
    if len(schemas) > 1:
        raise ValueError(f"{folder} mixes schema versions {sorted(schemas)}: re-extract it")
    return VersionData(version=version, schema_version=schemas.pop(), kinds=kinds, extras=extras)


def _item_change(item_id: str, old: View, new: View) -> ItemChange | None:
    changes = compare_views(old, new)
    if not changes:
        return None
    return ItemChange(id=item_id, **changes)


# Enum-valued fields whose values are mechanics: a new value is a new rarity or stacking rule.
_ENUM_FIELDS: dict[str, tuple[str, ...]] = {
    "cards": ("type", "rarity", "target", "pool", "orb_evoke_type", "multiplayer"),
    "relics": ("rarity", "pool"),
    "potions": ("rarity", "usage", "target", "pool"),
    "powers": ("type", "stack_type", "instance_type"),
    "events": ("kind", "layout_type", "loc_table"),
    "encounters": ("room_type",),
}


def _vocabulary(kind: str, item: dict[str, Any]) -> Iterator[tuple[str, str]]:
    """The ``(vocabulary, value)`` pairs an item uses: hooks, var kinds, keywords, enum values, ...

    Names are namespaced by kind where the same word means something different per kind
    (``cards.override`` is not ``relics.override``) and shared where it does not (``var_kind``).
    """
    upgrades = item.get("upgrades", [])
    for var in [*item.get("vars", []), *(v for u in upgrades for v in u["vars"])]:
        yield "var_kind", var["kind"]
        if var["power"]:
            yield "var_power", var["power"]
    for name in item.get("overrides", []):
        yield f"{kind}.override", name
    for name in _ENUM_FIELDS.get(kind, ()):
        if item.get(name) is not None:
            yield f"{kind}.{name}", str(item[name])
    if kind == "cards":
        for keyword in [*item["keywords"], *(k for u in upgrades for k in u["keywords"])]:
            yield "keyword", keyword
        for tag in item["tags"]:
            yield "tag", tag
    elif kind == "events":
        for command in item["commands"]:
            yield "event.command", command
    elif kind == "monsters":
        for variant in item["variants"]:
            for intents in variant["intents"].values():
                for intent in intents:
                    yield "intent_type", intent["type"]
                    yield "intent_class", intent["class_name"]
    elif kind == "encounters":
        for tag in item["tags"]:
            yield "encounters.tag", tag


def new_mechanics(old: VersionData, new: VersionData, kinds: list[str]) -> list[NewMechanic]:
    """Values the new data uses that the old data never did, for the given kinds.

    Only kinds present on both sides are passed in: a kind that is new would make all of its
    vocabulary look new, so it is reported as "only in new" instead. A value that merely moved to
    another item is not new, and one that only disappeared is not reported.
    """
    seen = {pair for k in kinds for item in old.kinds[k] for pair in _vocabulary(k, item)}
    users: dict[tuple[str, str], set[str]] = {}
    for k in kinds:
        for item in new.kinds[k]:
            for pair in _vocabulary(k, item):
                if pair not in seen:
                    users.setdefault(pair, set()).add(f"{k}:{item['id']}")
    return [
        NewMechanic(vocabulary=vocabulary, value=value, introduced_by=sorted(ids))
        for (vocabulary, value), ids in sorted(users.items())
    ]


def _diff_kind(kind: _Kind, old_data: VersionData, new_data: VersionData) -> KindDiff:
    """New, removed and changed items of one kind, plus its extra block as a ``(pools)`` item."""
    old = {item["id"]: item for item in old_data.kinds[kind.name]}
    new = {item["id"]: item for item in new_data.kinds[kind.name]}
    changed = [
        change
        for item_id in sorted(old.keys() & new.keys())
        if (
            change := _item_change(
                item_id, kind.normalize(old[item_id]), kind.normalize(new[item_id])
            )
        )
    ]
    if kind.normalize_extra is not None:
        pools = _item_change(
            "(pools)",
            kind.normalize_extra(old_data.extras[kind.name]),
            kind.normalize_extra(new_data.extras[kind.name]),
        )
        changed = [pools, *changed] if pools else changed
    return KindDiff(
        kind=kind.name,
        new=sorted(new.keys() - old.keys()),
        removed=sorted(old.keys() - new.keys()),
        changed=changed,
    )


def diff_versions(old: VersionData, new: VersionData) -> PatchReport:
    """Report what changed from ``old`` to ``new``, for the kinds both folders have.

    Raises:
        ValueError: The two folders use different ``schema_version`` values.
    """
    if old.schema_version != new.schema_version:
        raise ValueError(
            f"{old.version} has schema_version {old.schema_version} but {new.version} has "
            f"{new.schema_version}: re-extract the older one before comparing"
        )
    both = [k for k in KINDS if k.name in old.kinds and k.name in new.kinds]
    return PatchReport(
        old_version=old.version,
        new_version=new.version,
        kinds_compared=[k.name for k in both],
        only_in_old=[k.name for k in KINDS if k.name in old.kinds and k.name not in new.kinds],
        only_in_new=[k.name for k in KINDS if k.name in new.kinds and k.name not in old.kinds],
        kinds=[_diff_kind(k, old, new) for k in both],
        new_mechanics=new_mechanics(old, new, [k.name for k in both]),
    )


# ---- the plain-text report ---------------------------------------------------------------------


def _value(value: Any) -> str:
    return "-" if value is None else str(value)


def _describe(change: Change, category: str) -> str:
    """One change as a short phrase. Text changes name the field only; lists show what moved."""
    if category == "text":
        return f"{change.field} changed"
    if isinstance(change.old, list) or isinstance(change.new, list):
        before, after = list(change.old or []), list(change.new or [])
        added = [x for x in after if x not in before]
        removed = [x for x in before if x not in after]
        if not added and not removed:
            return f"{change.field} reordered"
        if category == "code_hints":
            return f"{change.field} (+{len(added)} -{len(removed)})"
        parts = [f"+[{', '.join(map(str, added))}]"] if added else []
        parts += [f"-[{', '.join(map(str, removed))}]"] if removed else []
        return f"{change.field} {' '.join(parts)}"
    return f"{change.field} {_value(change.old)} -> {_value(change.new)}"


def render_text(report: PatchReport) -> str:
    """The report for a person: new mechanics first, then each kind's new, removed, changed items.

    Rules text is not printed (a changed description is only named), and a changed list shows what
    was added and removed. The output is deterministic, like the JSON form.
    """
    lines = [
        f"Patch report: {report.old_version} -> {report.new_version}",
        f"Compared: {', '.join(report.kinds_compared) or '(nothing)'}",
    ]
    if report.only_in_old:
        lines.append(
            f"Only in {report.old_version} (not compared): {', '.join(report.only_in_old)}"
        )
    if report.only_in_new:
        lines.append(
            f"Only in {report.new_version} (not compared): {', '.join(report.only_in_new)}"
        )
    if report.new_mechanics:
        lines += ["", f"NEW MECHANICS ({len(report.new_mechanics)})"]
        for m in report.new_mechanics:
            lines.append(f"  {m.vocabulary}: {m.value}  ({', '.join(m.introduced_by)})")
    for kind in report.kinds:
        lines += [
            "",
            f"{kind.kind.upper()}: {len(kind.new)} new, {len(kind.removed)} removed, "
            f"{len(kind.changed)} changed",
        ]
        if kind.new:
            lines.append(f"  new: {', '.join(kind.new)}")
        if kind.removed:
            lines.append(f"  removed: {', '.join(kind.removed)}")
        if kind.changed:
            lines.append("  changed:")
        for item in kind.changed:
            lines.append(f"    {item.id}")
            for category in CATEGORIES:
                changes = getattr(item, category)
                if changes:
                    phrases = "; ".join(_describe(c, category) for c in changes)
                    lines.append(f"      {category}: {phrases}")
    return "\n".join(lines) + "\n"
