import json

import pytest

from bot.tools.record_fixture import record


def test_record_writes_state_unmodified_under_version_folder(tmp_path):
    state = {"state_type": "map", "run": {"act": 1}}
    path = record("map", state, "v9.9.9", root=tmp_path)
    assert path == tmp_path / "v9.9.9" / "map.json"
    assert json.loads(path.read_text()) == state


def test_record_rejects_state_from_a_different_screen(tmp_path):
    with pytest.raises(ValueError, match="state_type"):
        record("shop", {"state_type": "map"}, "v9.9.9", root=tmp_path)
    assert not list(tmp_path.rglob("*.json"))


def test_record_rejects_unknown_screen_name(tmp_path):
    with pytest.raises(ValueError, match="unknown screen"):
        record("nonsense", {"state_type": "map"}, "v9.9.9", root=tmp_path)
