"""Turn a raw ``ModelDump`` into the validated ``potions.json`` and ``powers.json`` contents.

Sits in the middle of the offline data flow: ``tools/ModelDump`` (reads ``sts2.dll``) -> **this
module** (normalise, join rules text, validate) -> ``data/<version>/``. Everything here is a pure
function of its inputs, so CI tests it on the small fixture ``bot/tests/fixtures/v0.111.1/extract/
model_dump_potions_powers_sample.json`` with no game installed.

The raw dump (``PotionPowerDump.cs``) has, next to the other kinds::

    potion: {class, id, pool, pool_index, rarity, usage, target, can_be_generated_in_combat, vars,
             overrides, consts}
    power:  {class, id, type, stack_type, instance_type, allow_negative, scale_in_multiplayer,
             vars, overrides, consts}

Rules, each from the game's code:
- ``ModelDb.AllPotionPools`` includes the mock pool (``ModelDb.cs:229``); the dump already leaves
  mocks out, so the compendium's one extra id is the mock potion (``test_extract_compendium.py``).
- ``DEPRECATED_POTION`` stays and is flagged, and unlike the deprecated card it has rules text.
  Every potion therefore needs a title and a description.
- Powers have no compendium list and many internal ones have no rules text, so power text is
  optional. A power's ``smartDescription`` and ``remoteDescription`` are recorded as raw templates.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

from bot.extract.cards_relics import character_of_pool
from bot.extract.output import build_items, check_unique, source, to_json_text, write_files
from bot.extract.schema import (
    SCHEMA_VERSION,
    Potion,
    PotionsFile,
    Power,
    PowersFile,
    PowerText,
    Text,
    Var,
)

_DEPRECATED_POOL = "DEPRECATED_POTION_POOL"


def _vars(raw_vars: list[dict[str, Any]]) -> list[Var]:
    return [Var(**v) for v in raw_vars]


def _potion(raw: dict[str, Any], loc: dict[str, str]) -> Potion:
    title, description = loc.get(f"{raw['id']}.title"), loc.get(f"{raw['id']}.description")
    if title is None or description is None:
        raise KeyError(
            f"no rules text for {raw['id']}: title={title!r}, description={description!r}"
        )
    return Potion(
        id=raw["id"],
        class_name=raw["class"],
        pool=raw["pool"],
        pool_index=raw.get("pool_index"),
        character=character_of_pool(raw["pool"]),
        rarity=raw["rarity"],
        usage=raw["usage"],
        target=raw["target"],
        can_be_generated_in_combat=raw["can_be_generated_in_combat"],
        vars=_vars(raw["vars"]),
        overrides=raw["overrides"],
        consts=raw["consts"],
        deprecated=raw["pool"] == _DEPRECATED_POOL,
        text=Text(
            title=title,
            description=description,
            title_key=f"{raw['id']}.title",
            description_key=f"{raw['id']}.description",
        ),
    )


def _power(raw: dict[str, Any], loc: dict[str, str]) -> Power:
    key = raw["id"]
    return Power(
        id=key,
        class_name=raw["class"],
        type=raw["type"],
        stack_type=raw["stack_type"],
        instance_type=raw["instance_type"],
        allow_negative=raw["allow_negative"],
        scale_in_multiplayer=raw["scale_in_multiplayer"],
        vars=_vars(raw["vars"]),
        overrides=raw["overrides"],
        consts=raw["consts"],
        text=PowerText(
            title=loc.get(f"{key}.title"),
            description=loc.get(f"{key}.description"),
            smart_description=loc.get(f"{key}.smartDescription"),
            remote_description=loc.get(f"{key}.remoteDescription"),
            title_key=f"{key}.title",
            description_key=f"{key}.description",
        ),
    )


def _file_header(raw: dict[str, Any]) -> dict[str, Any]:
    return {
        "schema_version": SCHEMA_VERSION,
        "game_version": raw["header"]["game_version"],
        "source": source(raw),
    }


def build_potions(raw: dict[str, Any], loc: dict[str, str]) -> PotionsFile:
    """Build ``potions.json`` from a raw dump and the ``potions`` localization table.

    Raises:
        KeyError: A potion has no title or description in ``loc``.
        ValueError: The dump has duplicate potion ids, or a value outside the game's enums.
    """
    check_unique(raw["potions"], "potion")
    potions = build_items(raw["potions"], "potion", lambda p: _potion(p, loc))
    return PotionsFile(**_file_header(raw), potions=potions)


def build_powers(raw: dict[str, Any], loc: dict[str, str]) -> PowersFile:
    """Build ``powers.json`` from a raw dump and the ``powers`` localization table.

    Raises:
        ValueError: The dump has duplicate power ids, or a value outside the game's enums.
    """
    check_unique(raw["powers"], "power")
    powers = build_items(raw["powers"], "power", lambda p: _power(p, loc))
    if powers and not any(p.text.title for p in powers):
        raise ValueError("no power has a title: is the powers localization table renamed or empty?")
    return PowersFile(**_file_header(raw), powers=powers)


def write_data(
    raw: dict[str, Any],
    potions_loc: dict[str, str],
    powers_loc: dict[str, str],
    out_root: Path,
    installed_version: str,
    *,
    check: bool = False,
) -> list[Path]:
    """Write ``<out_root>/<version>/potions.json`` and ``powers.json``, or check them.

    Returns the files written, or, with ``check=True``, the files that are missing or differ from
    what the dump would produce (nothing is written). The version comes from the dump and must
    equal ``installed_version``: data from another game build must never land under this one's name.

    Raises:
        ValueError: The dump's game version is not the installed one.
    """
    files = {
        "potions.json": to_json_text(build_potions(raw, potions_loc)),
        "powers.json": to_json_text(build_powers(raw, powers_loc)),
    }
    return write_files(
        files, out_root, raw["header"]["game_version"], installed_version, check=check
    )
