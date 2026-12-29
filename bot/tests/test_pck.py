"""Tests for the Godot pack reader, on tiny packs built by ``pck_builder`` (and the real one)."""

import json

import pytest

from bot.extract.localization import LocalizationError, load_loc_table
from bot.extract.pck import PckError, read_pck_file, read_pck_index
from bot.game_version import DEFAULT_RELEASE_INFO
from bot.tests.pck_builder import build_pck

REAL_PCK = DEFAULT_RELEASE_INFO.parent / "Slay the Spire 2.pck"


def test_pck_index_reads_synthetic_v3_pack(tmp_path):
    pck = tmp_path / "a.pck"
    build_pck(pck, {"a/one.txt": b"hello", "b/two.txt": b"world!!"})
    index = read_pck_index(pck)
    assert set(index) == {"a/one.txt", "b/two.txt"}
    assert index["b/two.txt"].size == 7
    assert read_pck_file(pck, "a/one.txt") == b"hello"
    assert read_pck_file(pck, "b/two.txt") == b"world!!"


def test_pck_rejects_bad_magic(tmp_path):
    pck = tmp_path / "a.pck"
    build_pck(pck, {"x": b"1"}, magic=b"NOPE")
    with pytest.raises(PckError, match="bad magic"):
        read_pck_index(pck)


def test_pck_rejects_encrypted_directory(tmp_path):
    pck = tmp_path / "a.pck"
    build_pck(pck, {"x": b"1"}, dir_flags=3)
    with pytest.raises(PckError, match="directory is encrypted"):
        read_pck_index(pck)


def test_pck_rejects_an_unsupported_format_version(tmp_path):
    pck = tmp_path / "a.pck"
    build_pck(pck, {"x": b"1"}, version=2)
    with pytest.raises(PckError, match="format 2"):
        read_pck_index(pck)


def test_pck_rejects_an_encrypted_file(tmp_path):
    pck = tmp_path / "a.pck"
    build_pck(pck, {"x": b"1"}, file_flags=1)
    with pytest.raises(PckError, match="encrypted"):
        read_pck_file(pck, "x")


def test_pck_missing_file_raises_key_error(tmp_path):
    pck = tmp_path / "a.pck"
    build_pck(pck, {"x": b"1"})
    with pytest.raises(KeyError):
        read_pck_file(pck, "y")


def test_load_loc_table_returns_eng_cards(tmp_path):
    pck = tmp_path / "a.pck"
    table = {"BASH.title": "Bash", "BASH.description": "Deal {Damage:diff()} damage."}
    build_pck(pck, {"localization/eng/cards.json": json.dumps(table).encode()})
    assert load_loc_table(pck, "cards") == table


def test_load_loc_table_rejects_non_string_values(tmp_path):
    pck = tmp_path / "a.pck"
    build_pck(pck, {"localization/eng/cards.json": b'{"A.title": 3}'})
    with pytest.raises(LocalizationError):
        load_loc_table(pck, "cards")


@pytest.mark.skipif(not REAL_PCK.is_file(), reason="game not installed (game_files test)")
def test_real_pack_has_english_card_and_relic_text():
    cards = load_loc_table(REAL_PCK, "cards")
    relics = load_loc_table(REAL_PCK, "relics")
    assert cards["BASH.title"] == "Bash"
    assert "{Damage:diff()}" in cards["BASH.description"]
    assert relics["BURNING_BLOOD.title"] == "Burning Blood"
