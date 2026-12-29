import json

import pytest

from bot.agents.random_agent import RandomAgent
from bot.agents.runner import play_run
from bot.runlog import RunLogger
from bot.tests.scripted import ScriptedGame, scripted_client
from bot.tools.record_choice import main, record_choice

VERSION = "v9.9.9"


@pytest.fixture
def log_path(tmp_path):
    with RunLogger.create(
        tmp_path, game_version=VERSION, agent="random", seed=0, character="IRONCLAD"
    ) as log:
        play_run(scripted_client(ScriptedGame()), RandomAgent(seed=0), log=log)
    return log.path


def test_a_recorded_choice_keeps_the_raw_state_its_source_and_its_game_version(tmp_path, log_path):
    root = tmp_path / "fixtures"
    path = record_choice(log_path, 1, "first_screen", root=root)
    assert path == root / VERSION / "choices" / "first_screen.json"
    saved = json.loads(path.read_text())
    first = json.loads(log_path.read_text().splitlines()[1])
    assert saved == {
        "source": f"{log_path.name}:1",
        "game_version": VERSION,
        "state": first["state"],
    }


def test_a_step_the_log_does_not_have_is_an_error_and_writes_nothing(tmp_path, log_path):
    root = tmp_path / "fixtures"
    with pytest.raises(ValueError, match="no step 999"):
        record_choice(log_path, 999, "missing", root=root)
    assert not root.exists()


def test_a_fixture_name_must_be_lower_snake_case(tmp_path, log_path):
    with pytest.raises(ValueError, match="snake case"):
        record_choice(log_path, 1, "../escape", root=tmp_path / "fixtures")


def test_the_command_line_reports_an_error_with_exit_code_1(tmp_path, log_path, capsys):
    assert main([str(log_path), "999", "missing"]) == 1
    assert "no step 999" in capsys.readouterr().err
