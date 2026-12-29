"""The output stage shared by every extractor: sources, ids, deterministic JSON, guarded writes.

Sits at the end of the offline data flow (``tools/ModelDump`` -> a transform such as
``bot.extract.cards_relics`` -> **this module** -> ``data/<version>/``). Each transform turns a raw
dump into validated pydantic files and hands their text here, so the version guard and the
``--check`` comparison exist once.
"""

from __future__ import annotations

import json
from collections.abc import Callable
from pathlib import Path
from typing import Any

from pydantic import BaseModel, ValidationError

from bot.extract.schema import SCHEMA_VERSION, Source


def source(raw: dict[str, Any]) -> Source:
    """The ``source`` block of a data file, from the dump's header."""
    header = raw["header"]
    return Source(
        sts2_sha256=header["sts2_sha256"],
        extractor=f"ModelDump {header['tool_version']}, bot.extract schema {SCHEMA_VERSION}",
    )


def check_unique(items: list[dict[str, Any]], kind: str) -> None:
    """Raise ``ValueError`` if two raw items of ``kind`` share an id."""
    ids = [item["id"] for item in items]
    if len(ids) != len(set(ids)):
        dupes = sorted({i for i in ids if ids.count(i) > 1})
        raise ValueError(f"duplicate {kind} ids in the dump: {dupes}")


def build_items[T](
    items: list[dict[str, Any]], kind: str, build: Callable[[dict[str, Any]], T]
) -> list[T]:
    """Build every raw item of ``kind`` in id order, naming the item whose value the schema rejects.

    The strict schemas are the patch tripwire: a new enum value must fail. A bare pydantic error
    says only ``tags.0 Input should be ...``, which is useless among hundreds of items, so it is
    re-raised as ``ValueError("<kind> <id>: ...")``. Other errors (such as the ``KeyError`` for
    missing rules text) already name the item and pass through unchanged.
    """
    built: list[T] = []
    for raw in sorted(items, key=lambda item: str(item["id"])):
        try:
            built.append(build(raw))
        except ValidationError as error:
            raise ValueError(f"{kind} {raw['id']}: {error}") from error
    return built


def to_json_text(model: BaseModel) -> str:
    """The exact text committed under ``data/``: sorted keys, indent 1, a trailing newline.

    Deterministic on purpose, so ``--check`` can compare bytes and a patch diffs cleanly.
    """
    body = model.model_dump(mode="json")
    return json.dumps(body, indent=1, sort_keys=True, ensure_ascii=False) + "\n"


def write_files(
    files: dict[str, str],
    out_root: Path,
    version: str,
    installed_version: str,
    *,
    check: bool = False,
) -> list[Path]:
    """Write ``<out_root>/<version>/<name>`` for each file, or check them.

    Returns the files written, or, with ``check=True``, the files that are missing or differ from
    ``files`` (nothing is written). ``version`` is the dump's game version and must equal
    ``installed_version``: data from another game build must never land under this one's name.

    Raises:
        ValueError: ``version`` is not the installed one.
    """
    if version != installed_version:
        raise ValueError(f"dump is for {version} but {installed_version} is installed: re-dump")
    paths = []
    for name, text in files.items():
        path = out_root / version / name
        if check:
            if not path.is_file() or path.read_text(encoding="utf-8") != text:
                paths.append(path)
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        paths.append(path)
    return paths
