"""The extractor command line (``python -m bot.extract``) fails with a message, never a traceback.

Audit 2.5: ``main`` is driven end to end on a tiny fake game folder (a pack built by
``pck_builder`` and a release_info.json), with the raw dump taken from the recorded sample, so no
game is needed. Every error path must exit 1 and print ``error: ...`` to stderr.
"""

import json
from pathlib import Path

import pytest

from bot.extract.__main__ import main
from bot.tests.pck_builder import build_pck
from bot.tools.record_fixture import FIXTURES_ROOT

DUMP = FIXTURES_ROOT / "v0.111.1" / "extract" / "model_dump_sample.json"
VERSION = "v0.111.1"


def _loc_tables() -> dict[str, bytes]:
    """Rules text for every live item of the sample dump, as the pack stores it."""
    raw = json.loads(DUMP.read_text())
    loc = {}
    for item in raw["cards"] + raw["relics"]:
        if not item["pool"].startswith("DEPRECATED"):
            loc[f"{item['id']}.title"] = item["id"].title()
            loc[f"{item['id']}.description"] = "text"
    body = json.dumps(loc).encode()
    return {"localization/eng/cards.json": body, "localization/eng/relics.json": body}


def _game(tmp_path: Path, files: dict[str, bytes] | None = None, **pck_options) -> Path:
    """A fake install: ``Resources/{release_info.json, Slay the Spire 2.pck, data_x/}``."""
    resources = tmp_path / "Resources"
    data_dir = resources / "data_x"
    data_dir.mkdir(parents=True)
    (resources / "release_info.json").write_text(json.dumps({"version": VERSION}))
    build_pck(resources / "Slay the Spire 2.pck", files or _loc_tables(), **pck_options)
    return data_dir


def _run(tmp_path: Path, game_dir: Path, *extra: str) -> int:
    return main(
        [
            "cards-relics",
            "--dump",
            str(DUMP),
            "--game-dir",
            str(game_dir),
            "--out",
            str(tmp_path / "out"),
            *extra,
        ]
    )


def test_writing_outside_the_repo_succeeds_and_prints_the_paths(tmp_path, capsys):
    """``--out`` can be any folder; printing a repo-relative path used to crash after writing."""
    assert _run(tmp_path, _game(tmp_path)) == 0
    assert (tmp_path / "out" / VERSION / "cards.json").is_file()
    assert str(tmp_path / "out" / VERSION / "cards.json") in capsys.readouterr().out


def test_check_exits_zero_when_clean_and_one_on_drift(tmp_path, capsys):
    game = _game(tmp_path)
    _run(tmp_path, game)
    assert _run(tmp_path, game, "--check") == 0
    cards = tmp_path / "out" / VERSION / "cards.json"
    cards.write_text(cards.read_text() + " ")
    assert _run(tmp_path, game, "--check") == 1
    assert "differs or missing" in capsys.readouterr().err


def test_an_unsupported_pack_format_is_an_error_message(tmp_path, capsys):
    assert _run(tmp_path, _game(tmp_path, version=4)) == 1
    assert "pack format 4" in capsys.readouterr().err


def test_a_pack_cut_off_inside_its_directory_is_an_error_message(tmp_path, capsys):
    game = _game(tmp_path)
    pck = game.parent / "Slay the Spire 2.pck"
    pck.write_bytes(pck.read_bytes()[:-30])
    assert _run(tmp_path, game) == 1
    assert capsys.readouterr().err.startswith("error:")


def test_a_localization_table_with_a_non_string_value_is_an_error_message(tmp_path, capsys):
    files = {name: json.dumps({"BASH.title": 5}).encode() for name in _loc_tables()}
    assert _run(tmp_path, _game(tmp_path, files)) == 1
    assert "flat string map" in capsys.readouterr().err


def test_a_missing_localization_table_is_an_error_message(tmp_path, capsys):
    assert _run(tmp_path, _game(tmp_path, {"localization/eng/other.json": b"{}"})) == 1
    assert capsys.readouterr().err.startswith("error:")


def test_diff_into_a_folder_that_does_not_exist_is_an_error_message(tmp_path, capsys):
    out = tmp_path / "missing" / "report.txt"
    code = main(["diff", "v0.111.1", "v0.111.1", "--out", str(out)])
    assert code == 1
    assert "error:" in capsys.readouterr().err


@pytest.mark.parametrize("old", ["v0.0.0", "nonsense"])
def test_diff_of_a_version_with_no_data_folder_is_an_error_message(old, capsys):
    assert main(["diff", old, "v0.111.1"]) == 1
    assert "error:" in capsys.readouterr().err
