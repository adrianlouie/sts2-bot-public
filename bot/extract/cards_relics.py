"""Turn a raw ``ModelDump`` into the validated ``cards.json`` and ``relics.json`` contents.

Sits in the middle of the offline data flow: ``tools/ModelDump`` (reads ``sts2.dll``) ->
**this module** (normalise, join rules text, validate) -> ``data/<version>/``. Everything here is
a pure function of its inputs, so CI tests it on the small fixture
``bot/tests/fixtures/v0.111.1/extract/model_dump_sample.json`` with no game installed.

Normalisation rules, each from a quirk of the game's data:
- A card's energy cost has no printed number when it is X, or when the game stores -1 (Wound and
  other unplayable cards). Both become ``Cost(energy=None)``.
- ``BaseStarCost`` is -1 when the card has no star cost (``CardModel.cs:409``).
- ``MerchantCost`` is 999999999 for relics that are never sold (``RelicModel.cs:304``).
- Deprecated content is kept and flagged: the game's own compendium lists it.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

from bot.extract.output import build_items, check_unique, source, to_json_text, write_files
from bot.extract.schema import (
    SCHEMA_VERSION,
    Card,
    CardsFile,
    CardUpgrade,
    Cost,
    Relic,
    RelicsFile,
    RelicText,
    Text,
    Var,
)

_NEVER_SOLD = 999_999_999
_CHARACTERS = ("ironclad", "silent", "regent", "necrobinder", "defect")
# Pool owners that are not a character (the part of ``COLORLESS_CARD_POOL`` before the first ``_``).
_SHARED_POOL_OWNERS = frozenset(
    {"shared", "colorless", "event", "curse", "token", "status", "quest", "fallback", "deprecated"}
)
_MULTIPLAYER = {
    "None": "any",
    "MultiplayerOnly": "multiplayer_only",
    "SingleplayerOnly": "singleplayer_only",
}


def character_of_pool(pool: str) -> str | None:
    """The character a pool belongs to, for example ``IRONCLAD_CARD_POOL`` -> ``ironclad``.

    Shared pools (colorless, event, curse, ...) belong to none and give ``None``.

    Raises:
        ValueError: The pool's owner is neither a known character nor a known shared pool. A sixth
            character would otherwise be written with ``character: None`` and go unnoticed; add it
            to ``_CHARACTERS`` and the schema's ``Character`` after reading the patch.
    """
    owner = pool.split("_", 1)[0].lower()
    if owner in _CHARACTERS:
        return owner
    if owner in _SHARED_POOL_OWNERS:
        return None
    raise ValueError(f"pool {pool!r} belongs to no known character or shared pool: new content?")


def _vars(raw_vars: list[dict[str, Any]]) -> list[Var]:
    return [Var(**v) for v in raw_vars]


def _energy(energy: int, is_x: bool) -> Cost:
    return Cost(energy=None if is_x or energy < 0 else energy, x=is_x)


def _star(star: int, is_x: bool) -> Cost | None:
    if is_x:
        return Cost(energy=None, x=True)
    return Cost(energy=star, x=False) if star >= 0 else None


def _text(loc: dict[str, str], item_id: str, *, required: bool) -> tuple[str | None, str | None]:
    """Title and description. Missing text is an error unless the item is deprecated."""
    title, description = loc.get(f"{item_id}.title"), loc.get(f"{item_id}.description")
    if required and (title is None or description is None):
        raise KeyError(f"no rules text for {item_id}: title={title!r}, description={description!r}")
    return title, description


def _multiplayer(raw: dict[str, Any]) -> str:
    """The schema's multiplayer value for a card's ``MultiplayerConstraint``, or a clear error."""
    value = raw["multiplayer_constraint"]
    if value not in _MULTIPLAYER:
        raise ValueError(f"card {raw['id']}: unknown multiplayer constraint {value!r}")
    return _MULTIPLAYER[value]


def _card(raw: dict[str, Any], loc: dict[str, str]) -> Card:
    deprecated = raw["pool"] == "DEPRECATED_CARD_POOL"
    title, description = _text(loc, raw["id"], required=not deprecated)
    star_x = raw["star_cost_x"]
    upgrades = [
        CardUpgrade(
            level=u["level"],
            cost=_energy(u["energy_cost"], raw["energy_cost_x"]),
            star_cost=_star(u["star_cost"], star_x),
            keywords=u["keywords"],
            vars=_vars(u["vars"]),
        )
        for u in raw["upgrades"]
    ]
    return Card(
        id=raw["id"],
        class_name=raw["class"],
        pool=raw["pool"],
        character=character_of_pool(raw["pool"]),
        pool_index=raw["pool_index"],
        type=raw["type"],
        rarity=raw["rarity"],
        target=raw["target"],
        cost=_energy(raw["energy_cost"], raw["energy_cost_x"]),
        star_cost=_star(raw["star_cost"], star_x),
        keywords=raw["keywords"],
        tags=raw["tags"],
        vars=_vars(raw["vars"]),
        upgrades=upgrades,
        upgrade_in_effect_code=raw["max_upgrade_level"] > 0 and "OnUpgrade" not in raw["overrides"],
        overrides=raw["overrides"],
        consts=raw["consts"],
        multiplayer=_multiplayer(raw),
        generated_in_combat=raw["can_be_generated_in_combat"],
        generated_by_modifiers=raw["can_be_generated_by_modifiers"],
        gains_block=raw["gains_block"],
        orb_evoke_type=raw["orb_evoke_type"],
        deprecated=deprecated,
        text=Text(
            title=title,
            description=description,
            title_key=f"{raw['id']}.title",
            description_key=f"{raw['id']}.description",
        ),
    )


def _relic(raw: dict[str, Any], loc: dict[str, str]) -> Relic:
    deprecated = raw["pool"] == "DEPRECATED_RELIC_POOL"
    title, description = _text(loc, raw["id"], required=not deprecated)
    cost = raw["merchant_cost"]
    return Relic(
        id=raw["id"],
        class_name=raw["class"],
        pool=raw["pool"],
        character=character_of_pool(raw["pool"]),
        rarity=raw["rarity"],
        merchant_cost=None if cost == _NEVER_SOLD else cost,
        allowed_in_shops=raw["allowed_in_shops"],
        stackable=raw["stackable"],
        used_up=raw["used_up"],
        show_counter=raw["show_counter"],
        has_upon_pickup_effect=raw["has_upon_pickup_effect"],
        spawns_pets=raw["spawns_pets"],
        adds_pet=raw["adds_pet"],
        vars=_vars(raw["vars"]),
        overrides=raw["overrides"],
        consts=raw["consts"],
        deprecated=deprecated,
        text=RelicText(
            title=title,
            description=description,
            flavor=loc.get(f"{raw['id']}.flavor"),
            title_key=f"{raw['id']}.title",
            description_key=f"{raw['id']}.description",
        ),
    )


def build_cards(raw: dict[str, Any], loc: dict[str, str]) -> CardsFile:
    """Build ``cards.json`` from a raw dump and the ``cards`` localization table.

    Raises:
        KeyError: A card that is not deprecated has no title or description in ``loc``.
        ValueError: The dump has duplicate card ids.
    """
    check_unique(raw["cards"], "card")
    cards = build_items(raw["cards"], "card", lambda c: _card(c, loc))
    return CardsFile(
        schema_version=SCHEMA_VERSION,
        game_version=raw["header"]["game_version"],
        source=source(raw),
        cards=cards,
    )


def build_relics(raw: dict[str, Any], loc: dict[str, str]) -> RelicsFile:
    """Build ``relics.json`` from a raw dump and the ``relics`` localization table.

    Raises:
        KeyError: A relic that is not deprecated has no title or description in ``loc``.
        ValueError: The dump has duplicate relic ids.
    """
    check_unique(raw["relics"], "relic")
    relics = build_items(raw["relics"], "relic", lambda r: _relic(r, loc))
    return RelicsFile(
        schema_version=SCHEMA_VERSION,
        game_version=raw["header"]["game_version"],
        source=source(raw),
        relics=relics,
    )


def write_data(
    raw: dict[str, Any],
    cards_loc: dict[str, str],
    relics_loc: dict[str, str],
    out_root: Path,
    installed_version: str,
    *,
    check: bool = False,
) -> list[Path]:
    """Write ``<out_root>/<version>/cards.json`` and ``relics.json``, or check them.

    Returns the files written, or, with ``check=True``, the files that are missing or differ from
    what the dump would produce (nothing is written). The version comes from the dump and must
    equal ``installed_version``: data from another game build must never land under this one's name.

    Raises:
        ValueError: The dump's game version is not the installed one.
    """
    files = {
        "cards.json": to_json_text(build_cards(raw, cards_loc)),
        "relics.json": to_json_text(build_relics(raw, relics_loc)),
    }
    return write_files(
        files, out_root, raw["header"]["game_version"], installed_version, check=check
    )
