"""Audit 2.5: the developer tools (``bot/tools/``) fail with clean messages and protect fixtures.

No game is needed: the bridge and the game version are replaced, and fixtures go to a temp folder.
"""

from __future__ import annotations

import json
import urllib.error
import urllib.request
from pathlib import Path

import pytest

from bot.bridge.actions import ChooseMapNode
from bot.bridge.client import BridgeError
from bot.runlog import RunLogger, load_run
from bot.tests.scripted import raw_fixture
from bot.tools import harvest_fixtures, record_compendium, record_fixture
from bot.tools.runstats import format_report, summarize
from bot.tools.runstats import main as runstats_main


def _log(root: Path, version: str, seed: int = 0, final_state: dict | None = None) -> Path:
    """Write a one-step run log tagged ``version``."""
    log = RunLogger.create(
        root, game_version=version, agent="random", seed=seed, character="IRONCLAD"
    )
    action = ChooseMapNode(index=0)
    log.step(raw_fixture("map"), [action], action, True, None, 0.001, 0.5)
    if final_state is not None:
        log.end({"steps": 1}, final_state)
    log.close()
    return log.path


# --- harvest_fixtures ---


def test_harvest_main_refuses_a_version_that_is_not_the_one_in_the_logs(tmp_path, monkeypatch):
    """``--version`` is typed by hand; a wrong one would file v0.111.1 states under v0.107.1."""
    monkeypatch.setattr(harvest_fixtures, "FIXTURES_ROOT", tmp_path / "fixtures")
    _log(tmp_path / "logs", "v0.111.1")
    code = harvest_fixtures.main([str(tmp_path / "logs" / "v0.111.1"), "--version", "v0.107.1"])
    assert code == 1
    assert not (tmp_path / "fixtures").exists()


def test_harvest_keeps_existing_fixtures_unless_forced(tmp_path, monkeypatch):
    """A fixture such as the carried-over combat_elite must not be overwritten by accident."""
    fixtures = tmp_path / "fixtures"
    monkeypatch.setattr(harvest_fixtures, "FIXTURES_ROOT", fixtures)
    existing = fixtures / "v0.111.1" / "map.json"
    existing.parent.mkdir(parents=True)
    existing.write_text('{"state_type": "map", "hand_made": true}\n')
    logs = tmp_path / "logs"
    _log(logs, "v0.111.1")
    argv = [str(logs / "v0.111.1"), "--version", "v0.111.1"]

    harvest_fixtures.main(argv)
    assert json.loads(existing.read_text())["hand_made"] is True

    harvest_fixtures.main([*argv, "--force"])
    assert "hand_made" not in json.loads(existing.read_text())


def test_harvest_skip_leaves_the_named_screens_unwritten(tmp_path):
    states = [{"state_type": "map"}, {"state_type": "shop"}]
    recorded = harvest_fixtures.harvest(states, "v9.9.9", tmp_path, skip={"map"})
    assert set(recorded) == {"shop"}


def test_harvest_usage_line_names_the_required_version_option():
    assert "--version" in harvest_fixtures.__doc__


# --- record_fixture ---


def test_fetch_state_names_the_http_status_instead_of_saying_unreachable(monkeypatch):
    def fail(url, timeout):
        raise urllib.error.HTTPError(url, 500, "boom", {}, None)

    monkeypatch.setattr(urllib.request, "urlopen", fail)
    with pytest.raises(ConnectionError, match="HTTP 500"):
        record_fixture.fetch_state()


def test_record_fixture_main_reports_a_missing_release_info_cleanly(monkeypatch, capsys):
    def missing():
        raise FileNotFoundError("release_info.json")

    monkeypatch.setattr(record_fixture, "read_game_version", missing)
    assert record_fixture.main(["map"]) == 1
    assert "release_info.json" in capsys.readouterr().err


# --- record_compendium ---


class _FakeTransport:
    def __init__(self, reply=None, error: Exception | None = None):
        self.reply, self.error = reply, error

    def get(self, path):
        if self.error:
            raise self.error
        return self.reply

    def post(self, path, body):  # pragma: no cover - never called
        raise AssertionError


def _compendium_main(monkeypatch, transport, version="v9.9.9"):
    monkeypatch.setattr(record_compendium, "UrllibTransport", lambda: transport)
    monkeypatch.setattr(record_compendium, "read_game_version", lambda: version)
    return record_compendium.main()


def test_record_compendium_reports_a_missing_release_info_cleanly(monkeypatch, capsys):
    def missing():
        raise FileNotFoundError("release_info.json")

    full = {
        "profile_id": 2,
        "discovered_events": ["E"],
        "sections": {
            name: {"discovered_ids": ["X"]}
            for name in ("card_library", "relic_collection", "potion_lab")
        },
    }
    monkeypatch.setattr(record_compendium, "UrllibTransport", lambda: _FakeTransport(full))
    monkeypatch.setattr(record_compendium, "read_game_version", missing)
    assert record_compendium.main() == 1
    assert "release_info.json" in capsys.readouterr().err


def test_record_compendium_says_http_status_not_unreachable(monkeypatch, capsys):
    error = urllib.error.HTTPError("http://x", 500, "boom", {}, None)
    assert _compendium_main(monkeypatch, _FakeTransport(error=error)) == 1
    assert "HTTP 500" in capsys.readouterr().err


def test_a_compendium_without_sections_is_a_bridge_error_not_a_key_error():
    from bot.bridge.client import BridgeClient

    client = BridgeClient(transport=_FakeTransport({"profile_id": 2}))
    with pytest.raises(BridgeError, match="sections"):
        client.get_compendium()


# --- runstats ---


def test_report_includes_the_choose_time_column(tmp_path):
    stats = summarize([load_run(_log(tmp_path, "v0.111.1"))])
    assert "choose med s" in format_report(stats)


def test_the_final_game_over_screen_is_counted(tmp_path):
    path = _log(tmp_path, "v0.111.1", final_state=raw_fixture("game_over"))
    assert summarize([load_run(path)]).screens["game_over"] == 1


def test_logs_from_several_game_versions_produce_a_warning(tmp_path):
    runs = [
        load_run(_log(tmp_path, "v0.107.1")),
        load_run(_log(tmp_path, "v0.111.1")),
    ]
    stats = summarize(runs)
    assert stats.versions == {"v0.107.1": 1, "v0.111.1": 1}
    report = format_report(stats)
    assert "warning" in report and "v0.107.1" in report and "v0.111.1" in report


def test_one_malformed_log_is_skipped_and_reported_not_fatal(tmp_path, capsys):
    good = _log(tmp_path, "v0.111.1")
    (good.parent / "broken.jsonl").write_text("not json\nstill not json\n")
    assert runstats_main([str(good.parent)]) == 0
    captured = capsys.readouterr()
    assert "broken.jsonl" in captured.err
    assert "1 runs" in captured.out


def test_runstats_with_only_malformed_logs_exits_nonzero(tmp_path, capsys):
    (tmp_path / "broken.jsonl").write_text("not json\nstill not json\n")
    assert runstats_main([str(tmp_path)]) == 1
