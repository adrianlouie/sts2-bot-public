"""The fight exporter (step 4.5a): compact fixtures, refusals and skips, on hand-made run logs."""

import json
from pathlib import Path

import pytest

from bot.bridge.actions import EndTurn
from bot.runlog import RunLogger
from bot.tests.scripted import raw_fixture
from bot.tests.test_combat_snapshot import _with_debug
from bot.tools.record_fights import (
    FIXTURE_SCHEMA,
    ModTooOldError,
    compact_state,
    export,
    record,
    require_actions_running,
)

VERSION = "v0.111.1"


def _log(
    root: Path,
    *,
    snapshot,
    next_state="rewards",
    version=VERSION,
    character="IRONCLAD",
    actions_running=False,
    act: int | None = 1,
):
    """A run log with one fight (two steps) and then ``next_state``.

    ``actions_running=None`` leaves the field out, as a mod older than step 4.5c does.
    """
    with RunLogger.create(
        root, game_version=version, agent="h", seed=1, character=character
    ) as log:
        log.combat_start(7, snapshot)
        for _ in range(2):
            raw = _with_debug(7)
            if act is None:
                raw.pop("run", None)
            else:
                raw["run"] = {**raw.get("run", {}), "act": act}
            if actions_running is not None:
                raw["actions_running"] = actions_running
            log.step(raw, [], EndTurn(), True, None, 0.0, 0.0)
        log.step(raw_fixture(next_state), [], EndTurn(), True, None, 0.0, 0.0)
    return log.path


def _snapshot(version=VERSION, encounter="NIBBITS_WEAK", character="IRONCLAD"):
    return {
        "combat_seq": 7,
        "game_version": version,
        "encounter_id": encounter,
        "deck": [],
        "player": {"character": character},
    }


def test_a_fight_exports_as_one_compact_fixture_with_its_outcome(tmp_path):
    _log(tmp_path / "runs", snapshot=_snapshot())
    written, skipped = export(tmp_path / "runs", tmp_path / "out")
    assert skipped == [] and len(written) == 1
    assert written[0].name.endswith("-f7-NIBBITS_WEAK.json")
    fixture = json.loads(written[0].read_text())
    assert (fixture["game_version"], fixture["character"], fixture["outcome"]) == (
        VERSION,
        "IRONCLAD",
        "won",
    )
    assert len(fixture["steps"]) == 2
    assert fixture["steps"][0]["action"] == {"action": "end_turn"}
    assert fixture["steps"][0]["state"]["player"]["debug"]["combat_seq"] == 7


def test_a_fight_followed_by_game_over_is_a_loss(tmp_path):
    _log(tmp_path / "runs", snapshot=_snapshot(), next_state="game_over")
    [path], _ = export(tmp_path / "runs", tmp_path / "out")
    assert json.loads(path.read_text())["outcome"] == "lost"


def test_the_compact_state_drops_the_rules_text_and_keeps_what_the_replay_reads():
    compact = compact_state(_with_debug(3))
    text = json.dumps(compact)
    assert "description" not in text and "keywords" not in text
    assert compact["battle"]["enemies"][0]["debug"]["slot_name"] == "slot0"
    assert compact["player"]["hand"][0]["id"]
    assert compact["player"]["draw_pile_count"] is not None


def test_a_fight_with_no_snapshot_or_one_from_another_version_is_skipped_with_its_reason(tmp_path):
    _log(tmp_path / "a", snapshot=None)
    _log(tmp_path / "b", snapshot=_snapshot(version="v0.113.1"))
    for name, reason in (("a", "no snapshot"), ("b", "v0.113.1")):
        written, skipped = export(tmp_path / name, tmp_path / "out" / name)
        assert written == [] and reason in skipped[0].reason


def test_a_misfiled_log_of_another_version_is_refused_not_skipped(tmp_path):
    old = _log(tmp_path / "runs", snapshot=_snapshot(), version="v0.107.1")
    (tmp_path / "runs" / VERSION).mkdir()
    old.rename(tmp_path / "runs" / VERSION / old.name)
    with pytest.raises(ValueError, match="v0.107.1"):
        export(tmp_path / "runs", tmp_path / "out")


def test_every_character_and_act_is_exported_with_its_act(tmp_path):
    """Step 4.7a: nothing is filtered by character or act; the fixture says which it is."""
    _log(tmp_path / "a", snapshot=_snapshot(character="SILENT"), character="SILENT", act=2)
    _log(tmp_path / "b", snapshot=_snapshot(), act=3)
    for name, character, act in (("a", "SILENT", 2), ("b", "IRONCLAD", 3)):
        written, skipped = export(tmp_path / name, tmp_path / "out" / name)
        assert skipped == [] and len(written) == 1
        fixture = json.loads(written[0].read_text())
        assert (fixture["character"], fixture["act"]) == (character, act)


def test_export_keeps_only_the_acts_asked_for(tmp_path):
    """Step 4.7b1a: ``acts`` leaves a run's Act 1 fights out of the committed fixtures."""
    _log(tmp_path / "act1", snapshot=_snapshot(), act=1)
    _log(tmp_path / "act2", snapshot=_snapshot(), act=2)
    cases = (("act1", {2, 3}, 0), ("act2", {2, 3}, 1), ("act2", None, 1))
    for n, (name, acts, expected) in enumerate(cases):
        out = tmp_path / "out" / str(n)
        written, skipped = export(tmp_path / name, out, acts=acts)
        assert len(written) == expected
        if expected == 0:
            assert [item.reason for item in skipped] == ["act 1 is not one of the acts asked for"]


def test_a_fight_with_no_act_in_its_state_is_skipped(tmp_path):
    _log(tmp_path / "runs", snapshot=_snapshot(), act=None)
    written, skipped = export(tmp_path / "runs", tmp_path / "out")
    assert written == []
    assert [s.reason for s in skipped] == ["no act in the state"]


def test_a_fight_whose_snapshot_names_another_character_than_the_log_is_skipped(tmp_path):
    _log(tmp_path / "runs", snapshot=_snapshot(character="SILENT"), character="IRONCLAD")
    written, skipped = export(tmp_path / "runs", tmp_path / "out")
    assert written == []
    assert "SILENT" in skipped[0].reason and "IRONCLAD" in skipped[0].reason


def test_exporting_twice_does_not_overwrite_and_reports_it(tmp_path):
    _log(tmp_path / "runs", snapshot=_snapshot())
    export(tmp_path / "runs", tmp_path / "out")
    written, skipped = export(tmp_path / "runs", tmp_path / "out")
    assert written == [] and skipped[0].reason == "fixture already exists"


def test_a_steam_id_anywhere_in_a_fixture_stops_the_export(tmp_path):
    snapshot = _snapshot()
    snapshot["note"] = "76561198000000000"
    _log(tmp_path / "runs", snapshot=snapshot)
    with pytest.raises(ValueError, match="Steam ID"):
        export(tmp_path / "runs", tmp_path / "out")
    assert list((tmp_path / "out").glob("*.json")) == []


def test_the_fixture_schema_is_3_and_each_state_keeps_actions_running():
    assert FIXTURE_SCHEMA == 3
    assert compact_state({**_with_debug(3), "actions_running": False})["actions_running"] is False


def test_a_fight_recorded_with_an_older_mod_is_skipped_not_exported(tmp_path):
    """A state without ``actions_running`` may have been read mid-action: the fixture is stale."""
    _log(tmp_path / "runs", snapshot=_snapshot(), actions_running=None)
    written, skipped = export(tmp_path / "runs", tmp_path / "out")
    assert written == []
    assert [s.reason for s in skipped] == ["state without actions_running (older mod)"]


def test_a_fight_logged_while_actions_were_running_is_skipped(tmp_path):
    _log(tmp_path / "runs", snapshot=_snapshot(), actions_running=True)
    written, skipped = export(tmp_path / "runs", tmp_path / "out")
    assert written == []
    assert [s.reason for s in skipped] == ["state logged while actions were running"]


def test_recording_refuses_a_mod_that_does_not_report_actions_running():
    with pytest.raises(ModTooOldError, match="actions_running"):
        require_actions_running({"state_type": "menu"})
    require_actions_running({"state_type": "menu", "actions_running": False})


def test_the_compact_state_keeps_orbs_stars_and_pets_only_when_present():
    plain = compact_state(_with_debug(3))["player"]
    assert not {"stars", "orbs", "orb_slots", "orb_empty_slots", "pets"} & plain.keys()
    raw = _with_debug(3)
    raw["player"].update(
        {
            "stars": 2,
            "orb_slots": 3,
            "orb_empty_slots": 2,
            "orbs": [
                {
                    "id": "LIGHTNING_ORB",
                    "name": "Lightning",
                    "description": "x",
                    "passive_val": 3,
                    "evoke_val": 8,
                    "keywords": [],
                }
            ],
            "pets": [
                {
                    "id": "OSTY",
                    "name": "Osty",
                    "alive": True,
                    "hp": 1,
                    "max_hp": 1,
                    "block": 0,
                    "status": [
                        {"id": "DOOM_POWER", "name": "Doom", "amount": 2, "description": "d"}
                    ],
                }
            ],
        }
    )
    player = compact_state(raw)["player"]
    assert (player["stars"], player["orb_slots"], player["orb_empty_slots"]) == (2, 3, 2)
    assert player["orbs"] == [{"id": "LIGHTNING_ORB", "passive_val": 3, "evoke_val": 8}]
    assert player["pets"] == [
        {
            "id": "OSTY",
            "alive": True,
            "hp": 1,
            "max_hp": 1,
            "block": 0,
            "status": [{"id": "DOOM_POWER", "amount": 2}],
        }
    ]
    assert "description" not in json.dumps(player)


def test_record_passes_the_character_and_defaults_to_heuristic_3_2(monkeypatch, tmp_path):
    import bot.agents.compare as compare
    import bot.bridge.client as client_mod

    class _Client:
        def get_raw_state(self):
            return {"state_type": "menu", "actions_running": False}

    calls = []
    monkeypatch.setattr(client_mod, "BridgeClient", _Client)
    monkeypatch.setattr(compare, "play_agent", lambda *a: calls.append(a) or [])
    record(2, 4700, tmp_path, character="SILENT")
    name, character = calls[0][1], calls[0][5]
    assert (name, character) == ("heuristic-3.2", "SILENT")


def test_record_refuses_a_character_the_data_lacks(monkeypatch, tmp_path):
    import bot.bridge.client as client_mod

    def _no_game():
        raise AssertionError("the game must not be touched")

    monkeypatch.setattr(client_mod, "BridgeClient", _no_game)
    with pytest.raises(ValueError, match="WATCHER.*IRONCLAD"):
        record(1, 1, tmp_path, character="WATCHER")
