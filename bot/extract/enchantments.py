"""Turn a raw ``ModelDump`` into the validated ``enchantments.json`` contents.

Sits in the middle of the offline data flow: ``tools/ModelDump`` (reads ``sts2.dll``) -> **this
module** (normalise, join rules text, validate) -> ``data/<version>/``. Everything here is a pure
function of its inputs, so CI tests it on the small fixture ``bot/tests/fixtures/v0.111.1/extract/
model_dump_enchantments_sample.json`` with no game installed.

The raw dump (``EnchantmentDump.cs``) has, next to the other kinds::

    enchantment: {class, id, vars, overrides, consts}

Rules, each from the game's code:
- The game lists enchantments only in ``ModelDb.DebugEnchantments`` (``ModelDb.cs:106``), which
  includes the mock; the dump leaves mocks out by namespace.
- ``DEPRECATED_ENCHANTMENT`` stays and is flagged, like the deprecated potion; it has no rules text.
- Rules text is optional: Clone and the deprecated enchantment have none, and only some enchantments
  have an ``extraCardText`` (``EnchantmentModel.HasExtraCardText``).
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

from bot.extract.output import build_items, check_unique, source, to_json_text, write_files
from bot.extract.schema import (
    SCHEMA_VERSION,
    Enchantment,
    EnchantmentsFile,
    EnchantmentText,
    Var,
)

_DEPRECATED = "DEPRECATED_ENCHANTMENT"


def _enchantment(raw: dict[str, Any], loc: dict[str, str]) -> Enchantment:
    key = raw["id"]
    return Enchantment(
        id=key,
        class_name=raw["class"],
        vars=[Var(**v) for v in raw["vars"]],
        overrides=raw["overrides"],
        consts=raw["consts"],
        deprecated=key == _DEPRECATED,
        text=EnchantmentText(
            title=loc.get(f"{key}.title"),
            description=loc.get(f"{key}.description"),
            extra_card_text=loc.get(f"{key}.extraCardText"),
            title_key=f"{key}.title",
            description_key=f"{key}.description",
        ),
    )


def build_enchantments(raw: dict[str, Any], loc: dict[str, str]) -> EnchantmentsFile:
    """Build ``enchantments.json`` from a raw dump and the ``enchantments`` localization table.

    Raises:
        ValueError: The dump has duplicate ids, a value outside the schema, or no enchantment has a
            title (a renamed or empty table).
    """
    check_unique(raw["enchantments"], "enchantment")
    items = build_items(raw["enchantments"], "enchantment", lambda e: _enchantment(e, loc))
    if items and not any(e.text.title for e in items):
        raise ValueError(
            "no enchantment has a title: is the enchantments localization table renamed or empty?"
        )
    header = raw["header"]
    return EnchantmentsFile(
        schema_version=SCHEMA_VERSION,
        game_version=header["game_version"],
        source=source(raw),
        enchantments=items,
    )


def write_data(
    raw: dict[str, Any],
    loc: dict[str, str],
    out_root: Path,
    installed_version: str,
    *,
    check: bool = False,
) -> list[Path]:
    """Write ``<out_root>/<version>/enchantments.json``, or check it.

    Returns the files written, or, with ``check=True``, the files that are missing or differ from
    what the dump would produce (nothing is written). The version comes from the dump and must
    equal ``installed_version``: data from another game build must never land under this one's name.

    Raises:
        ValueError: The dump's game version is not the installed one.
    """
    files = {"enchantments.json": to_json_text(build_enchantments(raw, loc))}
    return write_files(
        files, out_root, raw["header"]["game_version"], installed_version, check=check
    )
