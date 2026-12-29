import json
from pathlib import Path

import pytest

from bot.game_version import read_game_version

FIXTURE = Path(__file__).parent / "fixtures" / "release_info.json"


def test_reads_version_from_release_info():
    assert read_game_version(FIXTURE) == "v0.107.1"


def test_missing_file_raises_clear_error(tmp_path):
    with pytest.raises(FileNotFoundError, match="release_info.json"):
        read_game_version(tmp_path / "release_info.json")


def test_file_without_version_raises_clear_error(tmp_path):
    path = tmp_path / "release_info.json"
    path.write_text(json.dumps({"commit": "abc"}))
    with pytest.raises(ValueError, match="version"):
        read_game_version(path)
