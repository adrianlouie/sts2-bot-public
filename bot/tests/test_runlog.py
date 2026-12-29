import json
from pathlib import Path

import pytest

from bot.agents.random_agent import RandomAgent
from bot.agents.runner import StuckError, play_run
from bot.bridge.actions import EndTurn, Proceed
from bot.bridge.legal import legal_actions
from bot.bridge.state import GameState, parse_state
from bot.runlog import SCHEMA, RunLogger, load_run
from bot.tests.scripted import FIXTURE_DIR, ScriptedGame, raw_fixture, scripted_client

VERSION = "v0.107.1"


class RecordingAgent:
    """Wraps an agent and remembers what it was shown and what it chose."""

    def __init__(self, inner):
        self.inner = inner
        self.seen: list[tuple[GameState, list]] = []
        self.chosen: list = []

    def choose(self, state, actions):
        action = self.inner.choose(state, actions)
        self.seen.append((state, list(actions)))
        self.chosen.append(action)
        return action


def _logger(tmp_path: Path, seed: int = 0) -> RunLogger:
    return RunLogger.create(
        tmp_path, game_version=VERSION, agent="random", seed=seed, character="IRONCLAD"
    )


def _lines(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text().splitlines()]


def _play_logged(tmp_path: Path, game: ScriptedGame | None = None):
    agent = RecordingAgent(RandomAgent(seed=0))
    with _logger(tmp_path) as log:
        result = play_run(scripted_client(game or ScriptedGame()), agent, log=log)
    return agent, result, log.path


def test_a_logged_run_reloads_into_the_same_typed_states_legal_sets_and_actions(tmp_path):
    agent, result, path = _play_logged(tmp_path)
    run = load_run(path)
    assert run.complete
    assert [s.state for s in run.steps] == [state for state, _ in agent.seen]
    assert [s.legal for s in run.steps] == [actions for _, actions in agent.seen]
    assert [s.action for s in run.steps] == agent.chosen
    assert len(run.steps) == result.steps


def test_every_fixture_round_trips_through_the_log(tmp_path):
    raws = {p.stem: json.loads(p.read_text()) for p in sorted(FIXTURE_DIR.glob("*.json"))}
    raws["crystal_sphere"] = {"state_type": "crystal_sphere", "grid": [[1, 2], [3, 4]]}
    raws["menu_sub"] = {
        "state_type": "menu",
        "menu_screen": "character_select",
        "options": [{"name": "embark", "enabled": True}, {"name": "back", "enabled": False}],
    }
    with _logger(tmp_path) as log:
        for raw in raws.values():
            log.step(raw, [Proceed()], Proceed(), True, None, 0.0, 0.0)
    run = load_run(log.path)
    assert [s.state for s in run.steps] == [parse_state(r) for r in raws.values()]
    assert [s.raw for s in run.steps] == list(raws.values())


def test_every_line_carries_the_game_version_and_the_run_end_has_act_floor_and_character(tmp_path):
    _, result, path = _play_logged(tmp_path)
    lines = _lines(path)
    assert [line["kind"] for line in lines][0] == "run_start"
    assert lines[0]["schema"] == SCHEMA
    assert lines[-1]["kind"] == "run_end"
    assert all(line["game_version"] == VERSION for line in lines)
    end = lines[-1]
    assert (end["act"], end["floor"], end["character"]) == (
        result.act,
        result.floor,
        result.character,
    )
    assert end["error"] is None
    assert end["final_state"]["state_type"] == "game_over"


def test_the_log_path_is_under_the_game_version_directory(tmp_path):
    _, _, path = _play_logged(tmp_path)
    assert path.parent == tmp_path / VERSION
    assert path.name.endswith("-IRONCLAD-random-seed0.jsonl")


def test_a_stuck_run_still_leaves_a_complete_log_that_names_the_error(tmp_path):
    game = ScriptedGame()
    game.post = lambda path, body: {"status": "ok"}  # type: ignore[method-assign]
    with pytest.raises(StuckError):
        with _logger(tmp_path) as log:
            play_run(scripted_client(game), RandomAgent(seed=0), max_stuck=3, log=log)
    run = load_run(log.path)
    assert run.complete
    assert run.end is not None and "StuckError" in run.end["error"]
    assert run.end["floor"] is not None
    assert len(run.steps) == 3


def test_a_rejected_action_is_logged_with_its_error_and_changed_false(tmp_path):
    _, _, path = _play_logged(tmp_path, ScriptedGame(reject_first_move=True))
    first = load_run(path).steps[0]
    assert first.changed is False
    assert first.error is not None and "Invalid node" in first.error


def test_a_step_records_how_long_the_agent_and_the_bridge_took(tmp_path):
    _, _, path = _play_logged(tmp_path)
    for line in _lines(path)[1:-1]:
        assert line["choose_s"] >= 0 and line["act_s"] >= 0


def test_a_truncated_final_line_marks_the_log_incomplete(tmp_path):
    _, _, path = _play_logged(tmp_path)
    text = path.read_text().splitlines()
    path.write_text("\n".join(text[:-2]) + "\n" + text[-2][:20])
    run = load_run(path)
    assert not run.complete
    assert run.end is None
    assert len(run.steps) == len(text) - 3


def test_a_log_that_stops_before_its_run_end_is_incomplete(tmp_path):
    _, _, path = _play_logged(tmp_path)
    lines = path.read_text().splitlines()
    path.write_text("\n".join(lines[:-1]) + "\n")
    assert not load_run(path).complete


def test_a_corrupt_line_in_the_middle_names_its_line_number(tmp_path):
    _, _, path = _play_logged(tmp_path)
    lines = path.read_text().splitlines()
    lines[2] = "{not json"
    path.write_text("\n".join(lines) + "\n")
    with pytest.raises(ValueError, match="line 3"):
        load_run(path)


def test_an_unknown_schema_is_refused(tmp_path):
    _, _, path = _play_logged(tmp_path)
    lines = path.read_text().splitlines()
    header = json.loads(lines[0])
    header["schema"] = SCHEMA + 1
    path.write_text("\n".join([json.dumps(header), *lines[1:]]) + "\n")
    with pytest.raises(ValueError, match="schema"):
        load_run(path)


def test_a_log_without_a_header_is_refused(tmp_path):
    path = tmp_path / "empty.jsonl"
    path.write_text("")
    with pytest.raises(ValueError, match="run_start"):
        load_run(path)


def test_the_raw_state_is_kept_even_for_a_screen_we_do_not_model(tmp_path):
    raw = {"state_type": "fake_merchant", "shop": {"x": 1}}
    with _logger(tmp_path) as log:
        log.step(raw, [], EndTurn(), False, "nothing legal", 0.0, 0.0)
    step = load_run(log.path).steps[0]
    assert step.raw == raw
    assert step.state.state_type == "fake_merchant"


def test_play_run_without_a_logger_behaves_as_before():
    result = play_run(scripted_client(ScriptedGame()), RandomAgent(seed=0))
    assert result.reached_game_over
    assert result.log_path is None


def test_the_run_result_points_at_its_log(tmp_path):
    _, result, path = _play_logged(tmp_path)
    assert result.log_path == str(path)


def test_legal_actions_in_the_log_match_the_lister_for_that_state(tmp_path):
    state = parse_state(raw_fixture("combat_monster"))
    with _logger(tmp_path) as log:
        log.step(raw_fixture("combat_monster"), legal_actions(state), EndTurn(), True, None, 0, 0)
    assert load_run(log.path).steps[0].legal == legal_actions(state)
