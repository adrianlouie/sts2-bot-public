import json

import pytest

from bot.bridge.client import CompendiumIds
from bot.tools.record_compendium import record


def test_record_writes_only_ids_sorted_and_tagged(tmp_path):
    ids = CompendiumIds(2, frozenset({"B", "A"}), frozenset({"R"}), frozenset({"P"}))
    path = record(ids, frozenset({"E2", "E1"}), "v9.9.9", root=tmp_path)
    assert path == tmp_path / "v9.9.9" / "extract" / "compendium_ids.json"
    assert json.loads(path.read_text()) == {
        "game_version": "v9.9.9",
        "profile_id": 2,
        "card_ids": ["A", "B"],
        "relic_ids": ["R"],
        "potion_ids": ["P"],
        "event_ids": ["E1", "E2"],
    }


@pytest.mark.parametrize("missing", ["cards", "relics", "potions"])
def test_record_refuses_a_profile_with_no_discoveries_of_any_kind(tmp_path, missing):
    sets = {"cards": frozenset({"A"}), "relics": frozenset({"R"}), "potions": frozenset({"P"})}
    sets[missing] = frozenset()
    ids = CompendiumIds(1, sets["cards"], sets["relics"], sets["potions"])
    with pytest.raises(ValueError, match="unlock all"):
        record(ids, frozenset({"E"}), "v9.9.9", root=tmp_path)


def test_record_refuses_a_profile_with_no_discovered_events(tmp_path):
    ids = CompendiumIds(1, frozenset({"A"}), frozenset({"R"}), frozenset({"P"}))
    with pytest.raises(ValueError, match="events"):
        record(ids, frozenset(), "v9.9.9", root=tmp_path)
