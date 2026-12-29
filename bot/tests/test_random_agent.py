import pytest

from bot.agents.random_agent import RandomAgent
from bot.agents.runner import RunResult, StuckError, play_run
from bot.bridge.legal import legal_actions
from bot.bridge.state import parse_state
from bot.tests.scripted import ScriptedGame
from bot.tests.scripted import raw_fixture as _raw
from bot.tests.scripted import scripted_client as _client


def test_the_agent_only_chooses_legal_actions():
    state = parse_state(_raw("combat_monster"))
    actions = legal_actions(state)
    agent = RandomAgent(seed=1)
    for _ in range(200):
        assert agent.choose(state, actions) in actions


def test_the_same_seed_makes_the_same_choices():
    state = parse_state(_raw("combat_monster"))
    actions = legal_actions(state)
    a, b = RandomAgent(seed=3), RandomAgent(seed=3)
    picks_a = [a.choose(state, actions) for _ in range(20)]
    assert picks_a == [b.choose(state, actions) for _ in range(20)]


def test_different_seeds_explore_different_actions():
    state = parse_state(_raw("combat_monster"))
    actions = legal_actions(state)
    seen = {RandomAgent(seed=s).choose(state, actions) for s in range(50)}
    assert len(seen) > 1


def test_play_run_reaches_game_over_and_reports_it():
    game = ScriptedGame()
    result = play_run(_client(game), RandomAgent(seed=0))
    assert isinstance(result, RunResult)
    assert result.reached_game_over
    assert result.invalid_actions == []
    assert result.steps >= 3
    assert [p["action"] for p in game.posts][0] == "choose_map_node"


def test_a_rejected_action_is_recorded_as_invalid_and_the_run_goes_on():
    game = ScriptedGame(reject_first_move=True)
    result = play_run(_client(game), RandomAgent(seed=0))
    assert result.reached_game_over
    assert len(result.invalid_actions) == 1
    assert "Invalid node" in result.invalid_actions[0]


def test_play_run_raises_when_no_action_ever_changes_anything():
    game = ScriptedGame()
    game.post = lambda path, body: {"status": "ok"}  # type: ignore[method-assign]
    with pytest.raises(StuckError):
        play_run(_client(game), RandomAgent(seed=0), max_stuck=5)


def test_play_run_raises_instead_of_running_past_the_step_limit():
    game = ScriptedGame()
    with pytest.raises(StuckError):
        play_run(_client(game), RandomAgent(seed=0), max_steps=1)


def test_play_run_raises_on_a_screen_with_no_legal_action():
    game = ScriptedGame()
    game.get = lambda path: {"state_type": "fake_merchant"}  # type: ignore[method-assign]
    with pytest.raises(StuckError, match="fake_merchant"):
        play_run(_client(game), RandomAgent(seed=0))


def _selection_state(can_confirm: bool = True):
    raw = _raw("card_select")
    raw["card_select"]["can_confirm"] = can_confirm
    return parse_state(raw)


def test_a_selection_screen_gets_one_pick_then_a_confirm_not_a_pile_of_toggles():
    # Live (step 1.3): clicking more cards after the enchant preview opened wedged the screen.
    state = _selection_state()
    actions = legal_actions(state)
    agent = RandomAgent(seed=0)
    first = agent.choose(state, actions)
    second = agent.choose(state, actions)
    assert first.action == "select_card"
    assert second.action == "confirm_selection"


def test_when_confirm_changed_nothing_the_agent_retoggles_its_first_pick_then_confirms_again():
    state = _selection_state()
    actions = legal_actions(state)
    agent = RandomAgent(seed=0)
    pick = agent.choose(state, actions)
    assert agent.choose(state, actions).action == "confirm_selection"
    retoggle = agent.choose(state, actions)  # the confirm did nothing: still on this screen
    assert retoggle == pick
    assert agent.choose(state, actions).action == "confirm_selection"


def test_picks_continue_until_confirm_is_offered_for_multi_card_selections():
    agent = RandomAgent(seed=0)
    needs_two = _selection_state(can_confirm=False)
    actions = legal_actions(needs_two)
    picks = {agent.choose(needs_two, actions).index for _ in range(2)}
    assert len(picks) == 2  # never the same card twice while confirm is unavailable


def test_selection_memory_resets_on_a_different_screen():
    agent = RandomAgent(seed=0)
    state = _selection_state()
    actions = legal_actions(state)
    agent.choose(state, actions)
    combat = parse_state(_raw("combat_monster"))
    agent.choose(combat, legal_actions(combat))
    assert agent.choose(state, actions).action == "select_card"


def test_play_run_gives_up_quickly_on_a_selection_action_that_does_nothing():
    game = ScriptedGame()
    game.get = lambda path: _raw("card_select")  # type: ignore[method-assign]
    game.post = lambda path, body: {"status": "ok"}  # type: ignore[method-assign]
    client = _client(game, timeout=30.0)
    clock_before = client._clock()
    with pytest.raises(StuckError):
        play_run(client, RandomAgent(seed=0), max_stuck=5)
    assert client._clock() - clock_before < 5 * 6.0 + 1  # 5 actions, each at most ~5 s


def test_run_many_writes_one_reloadable_log_per_run_under_the_game_version(tmp_path, monkeypatch):
    from bot.agents import random_agent
    from bot.runlog import load_run

    monkeypatch.setattr(random_agent, "start_run", lambda client, character: None)
    client = _client(ScriptedGame())
    client.game_version = lambda: "v0.0.1"  # type: ignore[method-assign]
    results = random_agent.run_many(client, runs=1, seed=7, log_dir=tmp_path)
    run = load_run(tmp_path / "v0.0.1" / next((tmp_path / "v0.0.1").iterdir()).name)
    assert run.complete and run.header["seed"] == 7
    assert results[0].log_path is not None
