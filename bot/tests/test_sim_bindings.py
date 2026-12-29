"""Tests of the PyO3 bindings of the simulator (plan steps 4.6a and 4.6b)."""

import json
from pathlib import Path

import pytest
import sts2_sim

ROOT = Path(__file__).resolve().parents[2]
FIGHTS = ROOT / "sim" / "tests" / "fixtures" / "v0.111.1" / "fights"
FIXTURE = FIGHTS / "20261123T091554-IRONCLAD-heuristic-seed4505-f1-SHRINKER_BEETLE_WEAK.json"


def asserted_fixtures():
    """The fixtures of the groups the differential test asserts; the others the sim cannot build."""
    asserted = set(sts2_sim.asserted_groups(str(ROOT / "sim")))
    return [p for p in sorted(FIGHTS.glob("*.json")) if sts2_sim.fixture_group(str(p)) in asserted]


@pytest.fixture(scope="module")
def dbs():
    return sts2_sim.Dbs(str(ROOT / "sim"))


@pytest.fixture(scope="module")
def fight():
    return json.loads(FIXTURE.read_text())


def apply(combat, step):
    """Applies one logged `play_card` or `end_turn` action; returns the outcome text."""
    action = step["action"]
    if action["action"] == "end_turn":
        return combat.end_turn()
    assert action["action"] in ("play_card", "use_potion"), action
    target = None
    if action.get("target") is not None:
        enemy = next(
            e for e in step["state"]["battle"]["enemies"] if e["entity_id"] == action["target"]
        )
        target = combat.enemy_index(enemy["combat_id"])
    if action["action"] == "use_potion":
        return combat.use_potion(action["slot"], target)
    return combat.play(action["card_index"], target)


def test_a_fixture_reports_its_character_and_act_and_the_asserted_groups_are_listed(dbs):
    assert sts2_sim.fixture_group(str(FIXTURE)) == ("IRONCLAD", 1)
    assert ("IRONCLAD", 1) in sts2_sim.asserted_groups(str(ROOT / "sim"))
    assert sts2_sim.replay_fight(str(FIXTURE), dbs)["group"] == ["IRONCLAD", 1]
    assert FIXTURE in asserted_fixtures()


def test_the_module_reports_its_game_and_crate_version():
    assert sts2_sim.game_version() == "v0.111.1"
    assert sts2_sim.crate_version() == "0.1.0"


def test_a_fixture_converts_and_steps(dbs, fight):
    combat = sts2_sim.Combat.from_fixture(str(FIXTURE), dbs)
    combat.start_turn()
    steps = fight["steps"]
    assert combat.view() == sts2_sim.view_of_logged(steps[0]["state"])

    assert apply(combat, steps[0]) == "done"
    assert combat.view() == sts2_sim.view_of_logged(steps[1]["state"])


def test_replay_fight_agrees_on_a_whole_fixture(dbs):
    report = sts2_sim.replay_fight(str(FIXTURE), dbs)
    assert report["planned"] > 1
    assert report["agreed"] == report["planned"]
    assert report["divergence"] is None


def test_a_copy_steps_independently_of_its_original(dbs, fight):
    combat = sts2_sim.Combat.from_fixture(str(FIXTURE), dbs)
    combat.start_turn()
    before = combat.view()
    clone = combat.copy()
    apply(clone, fight["steps"][0])
    assert combat.view() == before
    assert clone.view() != before


def test_an_illegal_play_raises_value_error_naming_the_reason(dbs):
    combat = sts2_sim.Combat.from_fixture(str(FIXTURE), dbs)
    combat.start_turn()
    with pytest.raises(ValueError, match="hand"):
        combat.play(99, None)


def test_a_fixture_from_another_game_version_is_refused(dbs, fight, tmp_path):
    fight = {**fight, "game_version": "v0.1.0"}
    path = tmp_path / "old.json"
    path.write_text(json.dumps(fight))
    with pytest.raises(ValueError, match=r"v0\.1\.0"):
        sts2_sim.Combat.from_fixture(str(path), dbs)


def test_a_new_fight_is_ongoing_with_no_open_choice_and_nothing_unmodelled(dbs):
    combat = sts2_sim.Combat.from_fixture(str(FIXTURE), dbs)
    combat.start_turn()
    assert combat.state() == "ongoing"
    assert combat.pending_choice() is None
    assert combat.unmodelled() == []
    assert combat.enemy_index(999_999) is None


def test_choose_and_use_potion_refuse_when_there_is_nothing_to_answer(dbs):
    combat = sts2_sim.Combat.from_fixture(str(FIXTURE), dbs)
    combat.start_turn()
    with pytest.raises(ValueError, match="no choice"):
        combat.choose([0])
    with pytest.raises(ValueError, match="no potion"):
        combat.use_potion(0, None)


def test_a_choice_screen_is_listed_and_answered(dbs):
    """Replays fixtures until one pauses on a card choice, then answers it by uid."""
    for path in asserted_fixtures():
        fight = json.loads(path.read_text())
        combat = sts2_sim.Combat.from_fixture(str(path), dbs)
        combat.start_turn()
        for step in fight["steps"]:
            if step["action"]["action"] not in ("play_card", "end_turn"):
                break
            try:
                outcome = apply(combat, step)
            except ValueError:
                break
            if outcome == "needs_choice":
                choice = combat.pending_choice()
                assert choice["options"]
                assert combat.choose([choice["options"][0]["uid"]]) in ("done", "needs_choice")
                return
    pytest.skip("no recorded fight pauses on a choice a plain replay can reach")


SEED = 7


def player_turn_states(fight):
    """The steps whose state is a plain player-turn view `from_live_state` can rebuild."""
    for step in fight["steps"]:
        state = step["state"]
        battle = state.get("battle") or {}
        debug = (state.get("player") or {}).get("debug")
        if battle.get("turn") != "player" or not battle.get("is_play_phase") or not debug:
            continue
        if any(k in state for k in ("hand_select", "card_select", "bundle_select")):
            continue
        yield step


def live_view_diffs(sim_view, logged_view):
    """The fields where a rebuilt fight differs from the logged state (draw pile as a multiset)."""
    sim_view, logged_view = dict(sim_view), dict(logged_view)
    sim_view["draw"], logged_view["draw"] = sorted(sim_view["draw"]), sorted(logged_view["draw"])
    return [k for k in logged_view if sim_view[k] != logged_view[k]]


def test_every_player_turn_state_rebuilds_and_matches_its_logged_view(dbs):
    """4.6b acceptance: each player-turn fixture state rebuilds, matches, then steps."""
    failures, rebuilt = [], 0
    for path in asserted_fixtures():
        fight = json.loads(path.read_text())
        for step in player_turn_states(fight):
            where = f"{path.name} step {step['step']}"
            try:
                combat = sts2_sim.Combat.from_live_state(
                    step["state"], fight["snapshot"], SEED, dbs
                )
                diffs = live_view_diffs(combat.view(), sts2_sim.view_of_logged(step["state"]))
                if diffs:
                    failures.append(f"{where}: differs in {diffs}")
                    continue
                if step["action"]["action"] in ("play_card", "end_turn", "use_potion"):
                    apply(combat.copy(), step)
                combat.copy().end_turn()
                rebuilt += 1
            except ValueError as e:
                failures.append(f"{where}: {e}")
    assert not failures, f"{len(failures)} failed, {rebuilt} ok:\n" + "\n".join(failures[:40])
    assert rebuilt > 2000


def first_state(fight):
    return next(player_turn_states(fight))["state"]


def test_the_same_seed_rebuilds_the_same_draw_order_and_another_seed_a_different_one(dbs, fight):
    state = next(
        s["state"]
        for s in player_turn_states(fight)
        if len(s["state"]["player"]["debug"]["draw_order"]) > 3
    )
    snap = fight["snapshot"]
    a = sts2_sim.Combat.from_live_state(state, snap, 1, dbs).view()["draw"]
    b = sts2_sim.Combat.from_live_state(state, snap, 1, dbs).view()["draw"]
    others = [
        sts2_sim.Combat.from_live_state(state, snap, n, dbs).view()["draw"] for n in range(2, 8)
    ]
    assert a == b
    assert any(o != a for o in others)


def test_the_true_draw_order_is_never_used(dbs, fight):
    state = next(
        s["state"]
        for s in player_turn_states(fight)
        if len(s["state"]["player"]["debug"]["draw_order"]) > 3
    )
    flipped = json.loads(json.dumps(state))
    flipped["player"]["debug"]["draw_order"].reverse()
    snap = fight["snapshot"]
    one = sts2_sim.Combat.from_live_state(state, snap, SEED, dbs).view()["draw"]
    two = sts2_sim.Combat.from_live_state(flipped, snap, SEED, dbs).view()["draw"]
    assert one == two


def test_a_state_with_an_unknown_card_or_power_is_refused_naming_it(dbs, fight):
    state = json.loads(json.dumps(first_state(fight)))
    snap = fight["snapshot"]
    state["player"]["debug"]["hand"][0]["id"] = "NOT_A_CARD"
    with pytest.raises(ValueError, match="NOT_A_CARD"):
        sts2_sim.Combat.from_live_state(state, snap, SEED, dbs)
    state = json.loads(json.dumps(first_state(fight)))
    state["player"]["debug"]["powers"].append({"id": "NOT_A_POWER", "amount": 1})
    with pytest.raises(ValueError, match="NOT_A_POWER"):
        sts2_sim.Combat.from_live_state(state, snap, SEED, dbs)


def test_a_snapshot_from_another_game_version_is_refused(dbs, fight):
    snap = {**fight["snapshot"], "game_version": "v0.1.0"}
    with pytest.raises(ValueError, match=r"v0\.1\.0"):
        sts2_sim.Combat.from_live_state(first_state(fight), snap, SEED, dbs)


def test_a_state_outside_the_players_play_phase_is_refused(dbs, fight):
    state = json.loads(json.dumps(first_state(fight)))
    state["battle"]["turn"] = "enemy"
    with pytest.raises(ValueError, match="play phase"):
        sts2_sim.Combat.from_live_state(state, fight["snapshot"], SEED, dbs)
