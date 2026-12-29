"""Turn a raw ``ModelDump`` into the validated ``events.json`` contents.

Sits in the middle of the offline data flow: ``tools/ModelDump`` (reads ``sts2.dll``) -> **this
module** (join rules text, build pages, check the pools, validate) -> ``data/<version>/``.
Everything here is a pure function of its inputs, so CI tests it on the small fixture
``bot/tests/fixtures/v0.111.1/extract/model_dump_events_sample.json`` with no game installed.

The raw dump (``EventDump.cs``) has, next to the other kinds::

    event: {class, id, kind, loc_table, is_shared, layout_type, in_pool, canonical_encounter, vars,
            overrides, consts, is_allowed, commands, references,
            option_handlers: {option key: handler or null},
            handlers: [{name, commands, references}], offers}
    event_pools: {acts: [{act, events, ancients}], shared_events, shared_ancients}

An event cannot be run without a game (its options need a run, an Rng and the loc tables), so the
data is *described*: the pages and options come from the rules text, and the dump adds which handler
method each option runs and what that method touches.

Rules, each from the game's code:
- Pages come from the keys ``<ID>.pages.<PAGE>.description`` and ``<ID>.pages.<PAGE>.options.<OPT>.
  title|description`` (``EventModel.OptionKey``), so later pages that exist only inside handlers are
  included. A page or option the code names but the text lacks is kept with empty text.
- Which table holds an event's text is its own ``LocTable`` (``EventModel.cs:60``): ``events``, or
  ``ancients`` for an ancient and for ``TheArchitect``.
- ``in_pool`` must agree with the pool lists, or the dump and the pools came from different code.
- The deprecated classes stay and are flagged; they may have no title.
"""

from __future__ import annotations

import re
from pathlib import Path
from typing import Any

from bot.extract.output import build_items, check_unique, source, to_json_text, write_files
from bot.extract.schema import (
    SCHEMA_VERSION,
    ActEventPool,
    Event,
    EventHandler,
    EventPage,
    EventPageOption,
    EventPools,
    EventRefs,
    EventsFile,
    EventText,
    LambdaRef,
    Var,
)

# ``ID.pages.PAGE.description`` or ``ID.pages.PAGE.options.OPT.title|description``. A page id may
# itself contain a dot (none does in v0.111.1, but the pattern allows it), hence the non-greedy
# group.
_KEY = re.compile(
    r"^(?P<page>.+?)\.(?:description|options\.(?P<opt>[A-Z0-9_]+)\.(?P<field>title|description))$"
)
_INITIAL = "INITIAL"


class _PageBuilder:
    """Collects the text and options of one event's pages before they are validated."""

    def __init__(self) -> None:
        self.descriptions: dict[str, str] = {}
        self.options: dict[str, dict[str, dict[str, str | None]]] = {}

    def page(self, page: str) -> dict[str, dict[str, str | None]]:
        return self.options.setdefault(page, {})

    def option(self, page: str, opt: str) -> dict[str, str | None]:
        return self.page(page).setdefault(opt, {"title": None, "description": None})


def _pages(raw: dict[str, Any], loc: dict[str, str]) -> list[EventPage]:
    """The event's pages from the rules text, plus any option key the code names."""
    event_id = raw["id"]
    prefix = f"{event_id}.pages."
    builder = _PageBuilder()
    for key, text in loc.items():
        if not key.startswith(prefix):
            continue
        match = _KEY.match(key[len(prefix) :])
        if match is None:
            continue
        page = match["page"]
        if match["opt"] is None:
            builder.descriptions[page] = text
            builder.page(page)
        else:
            builder.option(page, match["opt"])[match["field"]] = text
    for key in raw["option_handlers"]:
        if not key.startswith(prefix):
            raise ValueError(
                f"event {event_id}: option handler key {key!r} is not under {prefix!r}"
            )
        page, _, opt = key[len(prefix) :].partition(".options.")
        builder.option(page, opt)

    names = sorted(builder.options, key=lambda p: (p != _INITIAL, p))
    return [
        EventPage(
            id=page,
            description_key=f"{prefix}{page}.description",
            description=builder.descriptions.get(page),
            options=[
                EventPageOption(
                    id=opt,
                    key=f"{prefix}{page}.options.{opt}",
                    title=fields["title"],
                    description=fields["description"],
                    locked=opt.endswith("_LOCKED"),
                    handler=raw["option_handlers"].get(f"{prefix}{page}.options.{opt}"),
                )
                for opt, fields in sorted(builder.options[page].items())
            ],
        )
        for page in names
    ]


def _refs(raw_refs: dict[str, list[str]]) -> EventRefs:
    return EventRefs(**raw_refs)


def _event(raw: dict[str, Any], tables: dict[str, dict[str, str]]) -> Event:
    event_id = raw["id"]
    if raw["loc_table"] not in tables:
        raise KeyError(f"event {event_id} uses the unknown loc table {raw['loc_table']!r}")
    loc = tables[raw["loc_table"]]
    deprecated = raw["class"].startswith("Deprecated")
    title = loc.get(f"{event_id}.title")
    if title is None and not deprecated:
        raise KeyError(f"no title for event {event_id}: key {event_id}.title in {raw['loc_table']}")
    return Event(
        id=event_id,
        class_name=raw["class"],
        kind=raw["kind"],
        loc_table=raw["loc_table"],
        is_shared=raw["is_shared"],
        layout_type=raw["layout_type"],
        deprecated=deprecated,
        in_pool=raw["in_pool"],
        canonical_encounter=raw["canonical_encounter"],
        vars=[Var(**v) for v in raw["vars"]],
        overrides=raw["overrides"],
        consts=raw["consts"],
        is_allowed=LambdaRef(**raw["is_allowed"]) if raw["is_allowed"] else None,
        commands=sorted(set(raw["commands"])),
        references=_refs(raw["references"]),
        pages=_pages(raw, loc),
        handlers=[
            EventHandler(name=h["name"], commands=h["commands"], references=_refs(h["references"]))
            for h in sorted(raw["handlers"], key=lambda h: h["name"])
        ],
        offers=sorted(set(raw["offers"])),
        text=EventText(
            title=title, title_key=f"{event_id}.title", epithet=loc.get(f"{event_id}.epithet")
        ),
    )


def _pools(raw_pools: dict[str, Any]) -> EventPools:
    return EventPools(
        acts=[
            ActEventPool(act=a["act"], events=sorted(a["events"]), ancients=sorted(a["ancients"]))
            for a in sorted(raw_pools["acts"], key=lambda a: a["act"])
        ],
        shared_events=sorted(raw_pools["shared_events"]),
        shared_ancients=sorted(raw_pools["shared_ancients"]),
    )


def _check_pools(events: list[Event], pools: EventPools) -> None:
    """Raise ``ValueError`` for a pool naming a missing event, or an ``in_pool`` that disagrees."""
    known = {e.id for e in events}
    pooled = {*pools.shared_events, *pools.shared_ancients}
    for act in pools.acts:
        pooled |= {*act.events, *act.ancients}
    problems = [f"pool names missing event {i}" for i in sorted(pooled - known)]
    problems += [
        f"event {e.id} has in_pool={e.in_pool} but is {'' if e.id in pooled else 'not '}pooled"
        for e in events
        if e.in_pool != (e.id in pooled)
    ]
    if problems:
        raise ValueError("inconsistent event pools: " + "; ".join(problems))


def build_events(
    raw: dict[str, Any], events_loc: dict[str, str], ancients_loc: dict[str, str]
) -> EventsFile:
    """Build ``events.json`` from a raw dump and the ``events`` and ``ancients`` loc tables.

    Raises:
        KeyError: A non-deprecated event has no title in its table.
        ValueError: Duplicate ids, a value outside the game's enums, a pool that names a missing
            event, or an ``in_pool`` flag that disagrees with the pools.
    """
    check_unique(raw["events"], "event")
    tables = {"events": events_loc, "ancients": ancients_loc}
    events = build_items(raw["events"], "event", lambda e: _event(e, tables))
    pools = _pools(raw["event_pools"])
    _check_pools(events, pools)
    return EventsFile(
        schema_version=SCHEMA_VERSION,
        game_version=raw["header"]["game_version"],
        source=source(raw),
        events=events,
        pools=pools,
    )


def write_data(
    raw: dict[str, Any],
    events_loc: dict[str, str],
    ancients_loc: dict[str, str],
    out_root: Path,
    installed_version: str,
    *,
    check: bool = False,
) -> list[Path]:
    """Write ``<out_root>/<version>/events.json``, or check it.

    Returns the files written, or, with ``check=True``, the files that are missing or differ from
    what the dump would produce (nothing is written). The version comes from the dump and must
    equal ``installed_version``: data from another game build must never land under this one's name.

    Raises:
        ValueError: The dump's game version is not the installed one.
    """
    files = {"events.json": to_json_text(build_events(raw, events_loc, ancients_loc))}
    return write_files(
        files, out_root, raw["header"]["game_version"], installed_version, check=check
    )
