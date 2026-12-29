import json

import pytest

from bot.bridge import client as client_module
from bot.bridge.actions import ChooseMapNode, EndTurn, PlayCard, Proceed
from bot.bridge.client import BridgeClient, BridgeError, BridgeTimeout, is_stable
from bot.bridge.state import CombatState
from bot.tools.record_fixture import FIXTURES_ROOT

FIXTURE_DIR = FIXTURES_ROOT / "v0.111.1"


def _fixture(name: str) -> dict:
    return json.loads((FIXTURE_DIR / f"{name}.json").read_text())


class FakeClock:
    """Deterministic time: sleeping advances the clock, so timeouts need no real waiting."""

    def __init__(self):
        self.now = 0.0

    def time(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.now += seconds


class FakeTransport:
    """Serves scripted states in order (the last one repeats) and records POSTs."""

    def __init__(self, states, post_response=None):
        self.states = list(states)
        self.post_response = post_response or {"status": "ok", "message": "done"}
        self.posts: list[dict] = []
        self.gets = 0

    def get(self, path: str) -> dict:
        state = self.states[min(self.gets, len(self.states) - 1)]
        self.gets += 1
        return state

    def post(self, path: str, body: dict) -> dict:
        self.posts.append(body)
        return self.post_response


def _client(transport: FakeTransport, timeout: float = 5.0) -> BridgeClient:
    clock = FakeClock()
    return BridgeClient(
        transport=transport, poll_interval=0.1, timeout=timeout, clock=clock.time, sleep=clock.sleep
    )


@pytest.mark.parametrize("name", [p.stem for p in sorted(FIXTURE_DIR.glob("*.json"))])
def test_settled_fixtures_are_stable_states(name):
    assert is_stable(_fixture(name))


@pytest.mark.parametrize("name", ["combat_monster", "combat_elite", "combat_boss"])
def test_combat_outside_its_play_phase_is_not_stable(name):
    """Combat at the instant it begins has ``is_play_phase`` false: the client must wait it out."""
    raw = _fixture(name)
    raw["battle"]["is_play_phase"] = False
    assert not is_stable(raw)


@pytest.mark.parametrize(
    "raw",
    [
        {"state_type": "unknown"},
        {"state_type": "monster"},
        {"state_type": "elite", "message": "ending"},
        {"state_type": "map", "map": {"next_options": [], "nodes": []}},
        {"state_type": "event", "event": {"options": []}},
        {"state_type": "rest_site", "rest_site": {"options": [], "can_proceed": False}},
        {"state_type": "treasure", "message": "Opening chest..."},
    ],
    ids=[
        "unknown",
        "no-battle",
        "combat-ending",
        "map-empty",
        "event-empty",
        "rest-empty",
        "chest",
    ],
)
def test_transitional_shapes_are_not_stable(raw):
    assert not is_stable(raw)


def test_a_rest_site_with_no_options_but_proceed_is_stable():
    # Found live in step 1.4: after a Smith is confirmed the game settles here and the only way on
    # is Proceed. Treating it as transitional made the run time out.
    assert is_stable({"state_type": "rest_site", "rest_site": {"options": [], "can_proceed": True}})


def test_a_treasure_room_with_no_relics_but_proceed_is_stable():
    # Found live in step 1.5 (seed 101, floor 4): a chest room settles with only
    # ``can_proceed: true`` once nothing is left to claim. Waiting for relics timed the run out.
    assert is_stable({"state_type": "treasure", "treasure": {"can_proceed": True}})


def test_a_treasure_room_still_opening_is_not_stable_even_with_a_proceed_flag_false():
    assert not is_stable({"state_type": "treasure", "treasure": {"can_proceed": False}})


def test_combat_during_enemy_turn_is_not_stable():
    raw = _fixture("combat_monster")
    raw["battle"]["is_play_phase"] = False
    assert not is_stable(raw)


@pytest.mark.parametrize("name", ["combat_monster", "combat_elite", "combat_boss", "hand_select"])
def test_a_combat_state_is_not_stable_while_actions_are_running(name):
    """The game's action executor is still working, so the last action's effects may be missing."""
    raw = _fixture(name)
    raw["actions_running"] = True
    assert not is_stable(raw)


@pytest.mark.parametrize("name", ["combat_monster", "hand_select", "card_select"])
def test_a_screen_paused_for_a_choice_is_stable_once_the_queue_is_idle(name):
    """A card waiting for a player choice leaves the executor idle: the choice screen is final."""
    raw = _fixture(name)
    raw["actions_running"] = False
    assert is_stable(raw)


def test_a_state_without_actions_running_counts_as_idle():
    """An older mod does not send the field; nothing may be blocked on it."""
    raw = _fixture("combat_monster")
    raw.pop("actions_running", None)
    assert is_stable(raw)


def test_act_waits_until_the_action_queue_is_idle():
    before = _fixture("combat_monster")
    before["actions_running"] = False
    mid = _fixture("combat_monster")
    mid["player"]["energy"] = 2
    mid["actions_running"] = True
    after = _fixture("combat_monster")
    after["player"]["energy"] = 2
    after["player"]["hand"] = after["player"]["hand"][1:]
    after["actions_running"] = False
    result = _client(FakeTransport([before, mid, mid, after, after])).act(
        PlayCard(card_index=0, target="NIBBIT_0")
    )
    assert result.changed
    assert len(result.state.player.hand) == len(before["player"]["hand"]) - 1


def test_typed_state_keeps_actions_running():
    raw = _fixture("combat_monster")
    raw["actions_running"] = False
    state = _client(FakeTransport([raw])).get_state()
    assert state.actions_running is False


def test_get_state_returns_typed_state():
    client = _client(FakeTransport([_fixture("combat_monster")]))
    assert isinstance(client.get_state(), CombatState)


def test_wait_stable_raw_skips_transitional_states_and_returns_the_unparsed_json():
    settled = _fixture("combat_monster")
    client = _client(FakeTransport([{"state_type": "unknown"}, settled]))
    assert client.wait_stable_raw() == settled


def test_act_waits_through_transitional_states_until_stable_and_changed():
    before = _fixture("combat_monster")
    after = _fixture("combat_monster")
    after["player"]["energy"] = 2
    transitional = {"state_type": "monster"}
    transport = FakeTransport([before, transitional, before, after])
    result = _client(transport).act(PlayCard(card_index=0, target="NIBBIT_0"))
    assert transport.posts == [{"action": "play_card", "card_index": 0, "target": "NIBBIT_0"}]
    assert result.changed
    assert result.state.player.energy == 2
    assert result.response["status"] == "ok"


def test_act_reports_unchanged_when_ok_but_nothing_happened():
    state = _fixture("combat_monster")
    result = _client(FakeTransport([state]), timeout=1.0).act(EndTurn())
    assert not result.changed
    assert result.state.battle is not None


def test_act_raises_bridge_error_on_error_response():
    transport = FakeTransport(
        [_fixture("combat_monster")],
        post_response={"status": "error", "error": "Card requires a target."},
    )
    with pytest.raises(BridgeError, match="Card requires a target"):
        _client(transport).act(PlayCard(card_index=0))


def test_act_raises_timeout_when_state_never_settles():
    transport = FakeTransport([_fixture("combat_monster"), {"state_type": "unknown"}])
    with pytest.raises(BridgeTimeout):
        _client(transport, timeout=1.0).act(EndTurn())


def test_game_version_comes_from_release_info(monkeypatch):
    monkeypatch.setattr(client_module, "read_game_version", lambda: "v9.9.9")
    assert _client(FakeTransport([_fixture("map")])).game_version() == "v9.9.9"


def test_act_waits_for_two_identical_reads_before_returning_a_change():
    before = _fixture("combat_monster")
    mid = _fixture("combat_monster")
    mid["player"]["energy"] = 2
    after = _fixture("combat_monster")
    after["player"]["energy"] = 1
    result = _client(FakeTransport([before, mid, after, after])).act(PlayCard(card_index=0))
    assert result.state.player.energy == 1


def test_choose_map_node_returns_only_after_the_map_screen_is_left():
    # Live finding (step 1.2): right after choose_map_node the game briefly still reports the
    # map, slightly changed, before the room loads. The client must not return that.
    before = _fixture("map")
    interim = _fixture("map")
    interim["map"]["visited"] = [{"col": 3, "row": 1, "type": "Monster"}]
    combat = _fixture("combat_monster")
    transport = FakeTransport([before, interim, interim, interim, combat, combat])
    result = _client(transport).act(ChooseMapNode(index=0))
    assert result.state.state_type == "monster"
    assert result.changed


def test_proceed_that_never_leaves_its_screen_reports_unchanged():
    rewards = _fixture("rewards")
    flicker = _fixture("rewards")
    flicker["player"]["gold"] += 1
    result = _client(FakeTransport([rewards, flicker]), timeout=1.0).act(Proceed())
    assert not result.changed


def test_end_turn_returns_only_once_the_next_round_starts():
    # Live finding (step 1.2): right after end_turn the game still reports the old round, with
    # the hand already changed, before the enemy turn runs.
    before = _fixture("combat_monster")
    interim = _fixture("combat_monster")
    interim["player"]["hand"] = interim["player"]["hand"][:2]
    next_round = _fixture("combat_monster")
    next_round["battle"]["round"] = 2
    transport = FakeTransport([before, interim, interim, interim, next_round, next_round])
    result = _client(transport).act(EndTurn())
    assert result.state.battle.round == 2
    assert result.changed


def test_end_turn_that_ends_combat_returns_the_next_screen():
    result = _client(FakeTransport([_fixture("combat_monster"), _fixture("rewards")])).act(
        EndTurn()
    )
    assert result.state.state_type == "rewards"


def _compendium_payload(**overrides) -> dict:
    payload = {
        "profile_id": 2,
        "source": "SaveManager.Progress and active-profile save files",
        "sections": {
            "card_library": {"discovered_ids": ["BASH", "STRIKE_IRONCLAD"], "stats": []},
            "relic_collection": {"discovered_ids": ["BURNING_BLOOD"]},
            "potion_lab": {"discovered_ids": ["FIRE_POTION"]},
        },
    }
    payload.update(overrides)
    return payload


def test_get_compendium_returns_only_the_discovered_ids():
    ids = _client(FakeTransport([_compendium_payload()])).get_compendium()
    assert ids.profile_id == 2
    assert ids.card_ids == {"BASH", "STRIKE_IRONCLAD"}
    assert ids.relic_ids == {"BURNING_BLOOD"}
    assert ids.potion_ids == {"FIRE_POTION"}


def test_get_discovered_event_ids_returns_only_the_ids():
    payload = {
        "profile_id": 2,
        "discovered_events": ["AROMA_OF_CHAOS", "NEOW"],
        "save_path": "/Users/someone/steam-account-id/profile2",  # must never be kept
    }
    ids = _client(FakeTransport([payload])).get_discovered_event_ids()
    assert ids == frozenset({"AROMA_OF_CHAOS", "NEOW"})


def test_get_discovered_event_ids_raises_when_the_bridge_reports_an_error():
    with pytest.raises(BridgeError, match="profile unavailable"):
        _client(FakeTransport([{"error": "No profile data available."}])).get_discovered_event_ids()


def test_get_compendium_raises_when_the_bridge_reports_an_error():
    transport = FakeTransport([{"error": "No profile data available."}])
    with pytest.raises(BridgeError, match="No profile data"):
        _client(transport).get_compendium()
