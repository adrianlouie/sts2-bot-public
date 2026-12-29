"""Load the game's rules-text tables from the ``.pck``.

Part of the extractor (game -> extract -> data). Each table is one JSON file,
``localization/<lang>/<table>.json``, a flat ``{"BASH.title": "Bash", ...}`` map
(``LocManager``, ``MegaCrit.Sts2.Core.Localization``). Text keeps its SmartFormat placeholders such
as ``{Damage:diff()}``; filling them in belongs to the featurizer (plan step 6.1).
"""

from __future__ import annotations

import json
from pathlib import Path

from bot.extract.pck import read_pck_file


class LocalizationError(Exception):
    """A localization table is not the flat string map the game uses."""


def load_loc_table(pck_path: Path, table: str, lang: str = "eng") -> dict[str, str]:
    """Return one localization table, for example ``load_loc_table(pck, "cards")``.

    Raises:
        KeyError: The pack has no such table or language.
        LocalizationError: The file is not a JSON object of strings, or is empty.
    """
    raw = json.loads(read_pck_file(pck_path, f"localization/{lang}/{table}.json"))
    if not isinstance(raw, dict) or not all(isinstance(v, str) for v in raw.values()):
        raise LocalizationError(f"localization/{lang}/{table}.json is not a flat string map")
    if not raw:
        raise LocalizationError(f"localization/{lang}/{table}.json is empty")
    return raw
