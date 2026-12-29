"""Audit 2.5: the diff tool and the schemas fail on bad input with a message that names the file.

``diff.load_version`` reads committed JSON; a corrupt, empty or half-written file used to give
``Expecting value: line 1 column 1`` or ``'game_version'`` with no path. The schemas also let an
empty ``variants`` or ``gold`` list through, which then crashed the diff with ``IndexError``.
"""

import json
from pathlib import Path

import pytest
from pydantic import ValidationError

from bot.extract.diff import diff_versions, load_version
from bot.extract.schema import SCHEMA_FILES, Encounter, Monster, json_schema_text

DATA = Path(__file__).resolve().parents[2] / "data"
CURRENT = "v0.111.1"


def _folder(tmp_path: Path, name: str = CURRENT) -> Path:
    folder = tmp_path / name
    folder.mkdir()
    return folder


def test_a_corrupt_data_file_is_reported_with_its_path(tmp_path):
    (_folder(tmp_path) / "cards.json").write_text("")
    with pytest.raises(ValueError, match=r"cards\.json.*not valid JSON"):
        load_version(tmp_path, CURRENT)


def test_a_data_file_without_a_game_version_is_reported_with_its_path(tmp_path):
    (_folder(tmp_path) / "cards.json").write_text("{}")
    with pytest.raises(ValueError, match=r"cards\.json.*game_version"):
        load_version(tmp_path, CURRENT)


def test_a_data_file_without_its_item_list_is_reported_with_its_path(tmp_path):
    body = {"game_version": CURRENT, "schema_version": 1}
    (_folder(tmp_path) / "cards.json").write_text(json.dumps(body))
    with pytest.raises(ValueError, match=r"cards\.json.*'cards'"):
        load_version(tmp_path, CURRENT)


def test_a_version_diffed_with_itself_reports_no_change():
    version = load_version(DATA, CURRENT)
    report = diff_versions(version, version)
    assert report.only_in_old == [] and report.only_in_new == []
    for kind in report.kinds:
        assert (kind.new, kind.removed, kind.changed) == ([], [], []), kind.kind
    assert report.new_mechanics == []


def test_an_empty_monster_variants_list_is_rejected_by_the_schema():
    monster = json.loads((DATA / CURRENT / "monsters.json").read_text())["monsters"][0]
    with pytest.raises(ValidationError, match="variants"):
        Monster.model_validate({**monster, "variants": []})


def test_an_empty_encounter_gold_list_is_rejected_by_the_schema():
    encounter = json.loads((DATA / CURRENT / "encounters.json").read_text())["encounters"][0]
    with pytest.raises(ValidationError, match="gold"):
        Encounter.model_validate({**encounter, "gold": []})


@pytest.mark.parametrize("name", sorted(SCHEMA_FILES))
def test_every_generated_schema_declares_its_dialect(name):
    """``Lineup.monsters`` uses ``prefixItems``, which a draft-07 validator would skip silently."""
    body = json.loads(json_schema_text(SCHEMA_FILES[name]))
    assert body["$schema"] == "https://json-schema.org/draft/2020-12/schema"


@pytest.mark.parametrize("name", sorted(SCHEMA_FILES))
def test_the_committed_schema_is_the_generated_one(name):
    assert (DATA / "schema" / name).read_text() == json_schema_text(SCHEMA_FILES[name])
