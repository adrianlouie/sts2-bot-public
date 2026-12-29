"""Audit 2.5 (Phase 1 code): the bridge client, models and agents against what the mod really sends.

Each test pins one finding of the Phase 2 audit and names the mod code that produces the input
(``mod/McpMod.*.cs``), because the recorded fixtures only hold the happy path. No game is needed.
"""

from __future__ import annotations

import json
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

import pytest

from bot.agents.random_agent import RandomAgent
from bot.agents.runner import StuckError, play_run
from bot.bridge.actions import (
    CancelBundleSelection,
    ClaimReward,
    ConfirmBundleSelection,
    CrystalSphereSetTool,
    DiscardPotion,
    EndTurn,
    Proceed,
    SelectBundle,
)
from bot.bridge.client import (
    BridgeClient,
    BridgeTimeout,
    BridgeUnavailable,
    TransientBridgeError,
    UrllibTransport,
    is_stable,
)
from bot.bridge.legal import legal_actions
from bot.bridge.menu import MenuError, dismiss_popup, start_run
from bot.bridge.state import (
    CrystalSphereState,
    EventState,
    MenuState,
    UnknownState,
    parse_state,
)
from bot.runlog import RunLogger, load_run
from bot.tests.scripted import FakeClock, ScriptedGame, raw_fixture, scripted_client
from bot.tests.test_bridge_menu import FakeMenuGame, _menu
from bot.tests.test_bridge_state import _unmodelled


class SequenceTransport:
    """Answers each GET from a list: a dict is returned, an exception is raised.

    The last entry repeats once the list runs out. Every POST answers ``ok``.
    """

    def __init__(self, gets: list[dict[str, Any] | Exception]):
        self.gets = gets
        self.calls = 0
        self.posts: list[dict[str, Any]] = []

    def get(self, path: str) -> dict[str, Any]:
        entry = self.gets[min(self.calls, len(self.gets) - 1)]
        self.calls += 1
        if isinstance(entry, Exception):
            raise entry
        return entry

    def post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        self.posts.append(body)
        return {"status": "ok"}


def _client(transport: SequenceTransport, timeout: float = 1.0) -> BridgeClient:
    clock = FakeClock()
    return BridgeClient(
        transport=transport,
        poll_interval=0.1,
        timeout=timeout,
        clock=clock.time,
        sleep=clock.sleep,
    )


# --- transport and polling (mod/McpMod.cs:202-207, 411-424 answer 409 and 500) ---


def test_get_retries_transient_errors_until_stable():
    stable = raw_fixture("map")
    transport = SequenceTransport(
        [TransientBridgeError("HTTP 500"), TransientBridgeError("HTTP 409"), stable]
    )
    assert _client(transport).wait_stable_raw() == stable
    assert transport.calls == 3


def test_wait_stable_times_out_when_the_bridge_keeps_failing():
    transport = SequenceTransport([TransientBridgeError("HTTP 500")])
    with pytest.raises(BridgeTimeout, match="HTTP 500"):
        _client(transport).wait_stable_raw()


def test_act_retries_transient_errors_around_the_post():
    before = raw_fixture("map")
    after = raw_fixture("rewards")
    transport = SequenceTransport([before, TransientBridgeError("HTTP 500"), after, after])
    result = _client(transport).act(Proceed())
    assert result.changed
    assert result.state.state_type == "rewards"


def test_act_survives_a_transient_error_on_the_first_read():
    transport = SequenceTransport(
        [TransientBridgeError("HTTP 500"), raw_fixture("map"), raw_fixture("rewards")]
    )
    assert _client(transport).act(Proceed()).state.state_type == "rewards"


def test_act_times_out_when_the_bridge_never_recovers_after_the_post():
    transport = SequenceTransport([raw_fixture("map"), TransientBridgeError("HTTP 500")])
    with pytest.raises(BridgeTimeout):
        _client(transport).act(EndTurn())


def test_urllib_transport_maps_5xx_and_409_to_transient(monkeypatch):
    for code in (500, 503, 409):

        def fail(url, timeout, code=code):
            raise urllib.error.HTTPError(url, code, "x", {}, None)

        monkeypatch.setattr(urllib.request, "urlopen", fail)
        with pytest.raises(TransientBridgeError, match=str(code)):
            UrllibTransport().get("/x")


def test_urllib_transport_maps_a_socket_timeout_to_transient(monkeypatch):
    def fail(url, timeout):
        raise TimeoutError("timed out")

    monkeypatch.setattr(urllib.request, "urlopen", fail)
    with pytest.raises(TransientBridgeError):
        UrllibTransport().get("/x")


def test_refused_connection_raises_bridge_unavailable(monkeypatch):
    def fail(url, timeout):
        raise urllib.error.URLError(ConnectionRefusedError(61, "Connection refused"))

    monkeypatch.setattr(urllib.request, "urlopen", fail)
    with pytest.raises(BridgeUnavailable, match="game running"):
        UrllibTransport().get("/x")


def test_bridge_errors_are_connection_errors_so_existing_skips_and_reports_still_catch_them():
    """The live tests and tools catch ``URLError``/``ConnectionError`` to say "game not running"."""
    assert issubclass(BridgeUnavailable, ConnectionError)
    assert issubclass(TransientBridgeError, ConnectionError)


# --- screens that are still loading (is_stable) ---


def test_state_without_state_type_is_not_stable():
    """The mod's error body is ``{"error": ...}`` with no ``state_type`` (McpMod.cs:411-424)."""
    assert not is_stable({"error": "Failed to build state"})


def test_unready_shop_is_not_stable():
    """StateBuilder.cs:1581-1588: no inventory yet, ``can_proceed`` true, so the bot would leave."""
    raw = {
        "state_type": "shop",
        "shop": {"items": [], "can_proceed": True, "error": "Shop inventory is not ready yet"},
    }
    assert not is_stable(raw)


def test_unready_fake_merchant_shop_is_not_stable():
    """StateBuilder.cs:1514-1518."""
    raw = {
        "state_type": "fake_merchant",
        "fake_merchant": {"shop": {"items": [], "error": "Fake merchant inventory is not ready"}},
    }
    assert not is_stable(raw)


def test_ready_shop_is_stable():
    assert is_stable(raw_fixture("shop"))


def test_shop_is_not_stable_while_its_inventory_is_busy():
    """Lord's Parasol buys the whole shop with the inventory's input blocked (LordsParasol.cs):
    ``proceed`` is refused until it finishes, so the state is transitional, not a wedge."""
    raw = raw_fixture("shop")
    raw["shop"]["busy"] = True
    assert not is_stable(raw)
    raw["shop"]["busy"] = False
    assert is_stable(raw)
    del raw["shop"]["busy"]  # a mod without the field behaves as before
    assert is_stable(raw)


def test_fake_merchant_is_not_stable_while_busy():
    raw = {
        "state_type": "fake_merchant",
        "fake_merchant": {"shop": {"items": [], "busy": True}},
    }
    assert not is_stable(raw)


def test_hand_select_with_a_battle_error_is_not_stable():
    """StateBuilder.cs:1080-1083: ``battle`` is just ``{"error": ...}``."""
    raw = {
        "state_type": "hand_select",
        "battle": {"error": "Combat state unavailable"},
        "hand_select": {"prompt": "Choose", "cards": []},
    }
    assert not is_stable(raw)


def test_main_menu_without_options_is_not_stable():
    """StateBuilder.cs:371: ``options`` is only set once the buttons exist."""
    assert not is_stable({"state_type": "menu", "menu_screen": "main"})
    assert is_stable({"state_type": "menu", "menu_screen": "main", "options": ["singleplayer"]})


# --- models accept what the mod really sends (mod/McpMod.StateBuilder.cs) ---

_RUN = {"act": 1, "floor": 3, "ascension": 0}


def test_null_text_fields_parse():
    """``SafeGetText`` and ``SafeGetCardDescription`` can return null (StateBuilder.cs:1163, 1348,
    2396), so every producer-side text field may be null."""
    raw = raw_fixture("combat_monster")
    hand = raw["player"]["hand"][0]
    hand["name"] = None
    hand["description"] = None
    raw["player"]["relics"][0]["description"] = None
    raw["player"]["draw_pile"] = [{"name": None, "cost": "1", "description": None}]
    enemy = raw["battle"]["enemies"][0]
    enemy["name"] = None
    enemy["status"] = [
        {"id": "VULNERABLE", "name": None, "amount": 1, "type": "Debuff", "description": None}
    ]
    state = parse_state(raw)
    assert state.player.hand[0].name is None
    assert state.battle.enemies[0].status[0].description is None


def test_null_text_in_out_of_combat_screens_parses():
    rewards = raw_fixture("rewards")
    rewards["rewards"]["items"][0]["description"] = None
    assert parse_state(rewards).rewards.items[0].description is None

    event = raw_fixture("event")
    event["event"]["event_name"] = None
    event["event"]["options"][0]["title"] = None
    event["event"]["options"][0]["description"] = None
    parsed = parse_state(event)
    assert parsed.event.options[0].title is None

    rest = raw_fixture("rest_site")
    rest["rest_site"]["options"][0]["name"] = None
    rest["rest_site"]["options"][0]["description"] = None
    assert parse_state(rest).rest_site.options[0].name is None

    treasure = raw_fixture("treasure")
    treasure["treasure"]["relics"][0]["name"] = None
    treasure["treasure"]["relics"][0]["description"] = None
    assert parse_state(treasure).treasure.relics[0].name is None


def test_selection_prompts_may_be_missing_or_null():
    """The mod leaves ``prompt`` out when the label node is missing (StateBuilder.cs:1917, 2115)."""
    hand = raw_fixture("hand_select")
    del hand["hand_select"]["prompt"]
    assert parse_state(hand).hand_select.prompt is None
    card = raw_fixture("card_select")
    card["card_select"]["prompt"] = None
    assert parse_state(card).card_select.prompt is None


def test_boss_without_identity_parses():
    """``AddBossIdentity`` drops id and name until the act's boss encounter is set up
    (StateBuilder.cs:1768, 1810)."""
    raw = raw_fixture("map")
    raw["map"]["boss"] = {"col": 3, "row": 15}
    raw["map"]["bosses"] = [{"col": 3, "row": 15, "id": "KAISER_CRAB_BOSS"}]
    state = parse_state(raw)
    assert state.map.boss.id is None
    assert state.map.bosses[0].name is None


def test_battle_error_dict_parses():
    """``BuildBattleState`` returns ``{"error": ...}`` when the combat state is unavailable
    (StateBuilder.cs:1080)."""
    raw = raw_fixture("hand_select")
    raw["battle"] = {"error": "Combat state unavailable"}
    state = parse_state(raw)
    assert state.battle.error == "Combat state unavailable"
    assert state.battle.round is None


def test_treasure_that_is_still_loading_parses():
    """The chest is opening: only a ``message`` inside ``treasure`` (StateBuilder.cs:2311, 2320)."""
    raw = {"state_type": "treasure", "treasure": {"message": "Opening chest..."}, "run": _RUN}
    state = parse_state(raw)
    assert state.treasure.message == "Opening chest..."
    assert state.treasure.can_proceed is False
    assert state.treasure.relics == []


def test_fields_the_mod_sends_are_declared_not_left_in_model_extra():
    """The recorded fixtures never hold these, so the 'no unmodelled fields' test could not see
    them."""
    rewards = raw_fixture("rewards")
    rewards["rewards"]["items"].append(
        {
            "index": 9,
            "type": "Potion",
            "description": "Potion",
            "potion_id": "FIRE_POTION",
            "potion_name": "Fire Potion",
            "potion_description": "Deal 20 damage.",
        }
    )
    hand = raw_fixture("hand_select")
    hand["hand_select"]["selected_cards"] = [{"index": 0, "name": "Strike"}]
    card = raw_fixture("card_select")
    card["card_select"]["preview_cards"] = card["card_select"]["cards"][:1]
    card["card_select"]["can_skip"] = False
    shop = raw_fixture("shop")
    shop["shop"]["error"] = "not ready"
    combat = raw_fixture("combat_monster")
    combat["message"] = "Combat ended. Waiting for rewards..."
    menu = {
        "state_type": "menu",
        "menu_screen": "character_select",
        "message": "Select a character.",
        "options": [{"name": "IRONCLAD", "enabled": True}],
        "characters": [{"id": "IRONCLAD", "name": "The Ironclad", "total_potions": 20}],
        "blocked_options": [{"name": "timeline", "reason": "manual_epoch_reveal_required"}],
        "current_profile_id": 2,
        "body": "Some popup text",
        "lobby": {"players": []},
    }
    overlay = {
        "state_type": "overlay",
        "overlay": {"screen_type": "NFoo", "message": "An overlay is active."},
        "run": _RUN,
    }
    unknown = {"state_type": "unknown", "room_type": "CombatRoom"}
    sphere = {
        "state_type": "crystal_sphere",
        "crystal_sphere": {
            "grid_width": 1,
            "grid_height": 1,
            "cells": [
                {
                    "x": 0,
                    "y": 0,
                    "is_hidden": True,
                    "is_clickable": True,
                    "is_highlighted": False,
                    "is_hovered": False,
                }
            ],
        },
    }
    for raw in (rewards, hand, card, shop, combat, menu, overlay, unknown, sphere):
        assert _unmodelled(parse_state(raw)) == [], raw["state_type"]
    assert isinstance(parse_state(menu), MenuState)
    assert isinstance(parse_state(sphere), CrystalSphereState)
    assert isinstance(parse_state(unknown), UnknownState)
    assert parse_state(overlay).overlay["screen_type"] == "NFoo"


# --- legal actions match what the mod accepts (mod/McpMod.Actions.cs) ---


def test_bundle_picks_are_not_offered_while_a_preview_is_open():
    """Actions.cs:790 answers "A bundle preview is already open"; only confirm or cancel work."""
    raw = raw_fixture("bundle_select")
    raw["bundle_select"]["preview_showing"] = True
    raw["bundle_select"]["can_confirm"] = True
    raw["bundle_select"]["can_cancel"] = True
    actions = legal_actions(parse_state(raw))
    assert not [a for a in actions if isinstance(a, SelectBundle)]
    assert ConfirmBundleSelection() in actions
    assert CancelBundleSelection() in actions


def test_bundle_picks_are_offered_when_no_preview_is_open():
    raw = raw_fixture("bundle_select")
    raw["bundle_select"]["preview_showing"] = False
    assert [a for a in legal_actions(parse_state(raw)) if isinstance(a, SelectBundle)]


def _rewards_with_potion(held: int, slots: int, claimed_potion: bool = False) -> dict:
    raw = raw_fixture("rewards")
    items = [] if claimed_potion else [{"index": 2, "type": "potion", "description": "Potion"}]
    raw["rewards"]["items"].extend(items)
    potion = {
        "id": "FIRE_POTION",
        "name": "Fire Potion",
        "description": "Deal 20 damage.",
        "can_use_in_combat": True,
        "target_type": "AnyEnemy",
    }
    raw["player"]["potions"] = [{**potion, "slot": i} for i in range(held)]
    raw["player"]["max_potion_slots"] = slots
    return raw


def test_a_full_belt_with_a_potion_reward_offers_to_discard_a_potion():
    """``discard_potion`` works anywhere (Actions.cs:247-268); without it a full belt skips every
    potion reward for the rest of the run."""
    actions = legal_actions(parse_state(_rewards_with_potion(held=3, slots=3)))
    assert {a.slot for a in actions if isinstance(a, DiscardPotion)} == {0, 1, 2}


def test_no_discard_is_offered_when_a_slot_is_free_or_no_potion_is_on_offer():
    free = legal_actions(parse_state(_rewards_with_potion(held=2, slots=3)))
    assert not [a for a in free if isinstance(a, DiscardPotion)]
    assert 2 in {a.index for a in free if isinstance(a, ClaimReward)}
    no_offer = legal_actions(parse_state(_rewards_with_potion(3, 3, claimed_potion=True)))
    assert not [a for a in no_offer if isinstance(a, DiscardPotion)]


def test_crystal_sphere_tool_flags_mean_visible_and_enabled():
    """The mod now sends ``can_use_*_tool`` only for a visible *and* enabled button
    (Actions.cs:986 rejects a disabled one); the client offers exactly what is flagged."""
    raw = {
        "state_type": "crystal_sphere",
        "crystal_sphere": {
            "grid_width": 1,
            "grid_height": 1,
            "can_use_big_tool": False,
            "can_use_small_tool": True,
            "tool": "none",
        },
    }
    actions = legal_actions(parse_state(raw))
    assert CrystalSphereSetTool(tool="small") in actions
    assert CrystalSphereSetTool(tool="big") not in actions


# --- menus (mod/McpMod.Helpers.cs:456-470 sends the generic tutorial popup) ---


class _TutorialGame(FakeMenuGame):
    """A menu game that opens on the mod's generic tutorial popup, then goes to the main menu."""

    def get(self, path):
        if self.screen == "tutorial" and not path.endswith("/profiles"):
            return _menu("tutorial", ["advance", "proceed"])
        return super().get(path)

    def post(self, path, body):
        if self.screen == "tutorial":
            self.posts.append(body["option"])
            if body["option"] in ("advance", "proceed"):
                self.screen = "main"
                return {"status": "ok"}
            return {"status": "error", "error": "Unknown menu option"}
        return super().post(path, body)


def _menu_client(game) -> BridgeClient:
    clock = FakeClock()
    return BridgeClient(
        transport=game, poll_interval=0.1, timeout=5.0, clock=clock.time, sleep=clock.sleep
    )


def test_start_run_dismisses_the_generic_tutorial_popup():
    game = _TutorialGame(screen="tutorial")
    assert isinstance(start_run(_menu_client(game)), EventState)
    assert game.posts[0] in ("advance", "proceed")


def test_a_rejected_menu_click_is_retried_and_does_not_crash_start_run():
    game = FakeMenuGame()
    real_post = game.post
    rejections = []

    def post(path, body):
        if body["option"] == "singleplayer" and len(rejections) < 2:
            rejections.append(body)
            return {"status": "error", "error": "Popup option 'x' is disabled"}
        return real_post(path, body)

    game.post = post  # type: ignore[method-assign]
    assert isinstance(start_run(_menu_client(game)), EventState)
    assert len(rejections) == 2


def test_start_run_gives_up_with_a_menu_error_after_three_rejected_clicks():
    game = FakeMenuGame()
    game.post = lambda path, body: {"status": "error", "error": "Unknown menu option"}  # type: ignore[method-assign]
    with pytest.raises(MenuError, match="rejected"):
        start_run(_menu_client(game))


def test_dismiss_popup_clicks_the_safest_button_of_an_in_run_popup():
    game = _TutorialGame(screen="tutorial")
    dismiss_popup(_menu_client(game), parse_state(_menu("tutorial", ["advance", "proceed"])))
    assert game.posts == ["advance"]


def test_dismiss_popup_refuses_a_real_menu_screen():
    """A main menu during a run means the run is gone; clicking 'singleplayer' would be wrong."""
    game = FakeMenuGame()
    with pytest.raises(MenuError):
        dismiss_popup(_menu_client(game), parse_state(_menu("main", ["singleplayer"])))
    assert game.posts == []


# --- the run loop (bot/agents/runner.py) ---


class _SlowRewardsGame(ScriptedGame):
    """The rewards screen reports no items and no way on for the first ``empty_polls`` reads.

    ``is_stable`` accepts that (rewards is not a listed transitional screen), but a few seconds
    later the list fills in.
    """

    def __init__(self, empty_polls: int):
        super().__init__()
        self.empty_polls = empty_polls

    def get(self, path):
        raw = super().get(path)
        if self.screen == "rewards" and self.empty_polls > 0:
            self.empty_polls -= 1
            return {**raw, "rewards": {"items": [], "can_proceed": False}}
        return raw


def test_stable_screen_with_no_legal_action_is_repolled_before_stuck():
    game = _SlowRewardsGame(empty_polls=20)
    result = play_run(scripted_client(game, timeout=60.0), RandomAgent(seed=0), empty_grace=5.0)
    assert result.reached_game_over


def test_a_screen_that_stays_empty_raises_stuck_after_the_grace_period():
    game = _SlowRewardsGame(empty_polls=10**6)
    with pytest.raises(StuckError, match="no legal action on 'rewards'"):
        play_run(scripted_client(game, timeout=60.0), RandomAgent(seed=0), empty_grace=2.0)


class _PopupGame(ScriptedGame):
    """The mod's generic tutorial popup covers the map once, mid-run (McpMod.Helpers.cs)."""

    def __init__(self):
        super().__init__()
        self.popup_open = True

    def get(self, path):
        if self.popup_open and not path.endswith("/profiles"):
            return _menu("tutorial", ["advance", "proceed"])
        return super().get(path)

    def post(self, path, body):
        if self.popup_open:
            self.posts.append(body)
            if body["option"] in ("advance", "proceed"):
                self.popup_open = False
                return {"status": "ok"}
            return {"status": "error", "error": "Unknown menu option"}
        return super().post(path, body)


def test_an_in_run_popup_is_dismissed_and_the_run_goes_on():
    game = _PopupGame()
    result = play_run(scripted_client(game), RandomAgent(seed=0))
    assert result.reached_game_over
    assert game.posts[0] == {"action": "menu_select", "option": "advance"}


def test_a_menu_that_is_not_a_popup_during_a_run_is_stuck_not_clicked():
    game = _PopupGame()
    game.get = lambda path: _menu("main", ["singleplayer"])  # type: ignore[method-assign]
    with pytest.raises(StuckError, match="not a popup"):
        play_run(scripted_client(game), RandomAgent(seed=0))
    assert game.posts == []


# --- run log and outcome (bot/runlog.py, bot/agents/runner.py) ---


def _logged_run(tmp_path: Path, game: ScriptedGame | None = None) -> tuple[Any, Path]:
    with RunLogger.create(
        tmp_path, game_version="v0.111.1", agent="random", seed=0, character="IRONCLAD"
    ) as log:
        result = play_run(scripted_client(game or ScriptedGame()), RandomAgent(seed=0), log=log)
    return result, log.path


def test_run_result_says_a_loss_when_the_architect_event_was_never_seen():
    """The mod's game-over message is always "Run ended." (StateBuilder.cs:457) and a won run also
    ends at 0 HP, so only the post-victory Architect event tells a win from a loss."""
    result = play_run(scripted_client(ScriptedGame()), RandomAgent(seed=0))
    assert result.won is False


def test_run_result_says_a_win_after_the_architect_event_even_though_the_player_ends_at_0_hp(
    monkeypatch,
):
    from bot.agents import runner

    seen = []

    def architect_on_the_first_screen(state):
        seen.append(state)
        return len(seen) == 1  # the event shows once, early; the run then ends at 0 HP as scripted

    monkeypatch.setattr(runner, "is_victory_event", architect_on_the_first_screen)
    result = play_run(scripted_client(ScriptedGame()), RandomAgent(seed=0))
    assert result.won is True


def test_run_result_does_not_take_a_living_player_at_game_over_for_a_win():
    """The earlier rule did; it called the first real win a loss and proved nothing about HP."""
    game = ScriptedGame()
    real_get = game.get

    def get(path):
        raw = real_get(path)
        if raw.get("state_type") == "game_over":
            raw["player"]["hp"] = 40
        return raw

    game.get = get  # type: ignore[method-assign]
    assert play_run(scripted_client(game), RandomAgent(seed=0)).won is False


def test_load_run_raises_value_error_naming_the_line_for_a_step_missing_a_field(tmp_path):
    _, path = _logged_run(tmp_path)
    lines = path.read_text().splitlines()
    record = json.loads(lines[1])
    del record["legal"]
    lines[1] = json.dumps(record)
    path.write_text("\n".join(lines) + "\n")
    with pytest.raises(ValueError, match=r"line 2.*legal"):
        load_run(path)


def test_load_run_rejects_a_line_from_another_game_version(tmp_path):
    _, path = _logged_run(tmp_path)
    lines = path.read_text().splitlines()
    record = json.loads(lines[1])
    record["game_version"] = "v0.107.1"
    lines[1] = json.dumps(record)
    path.write_text("\n".join(lines) + "\n")
    with pytest.raises(ValueError, match=r"line 2.*v0\.107\.1"):
        load_run(path)


def test_two_logs_started_in_the_same_second_never_overwrite_each_other(tmp_path):
    loggers = [
        RunLogger.create(
            tmp_path, game_version="v0.111.1", agent="random", seed=7, character="IRONCLAD"
        )
        for _ in range(3)
    ]
    for log in loggers:
        log.close()
    assert len({log.path for log in loggers}) == 3
    assert all(load_run(log.path).header["seed"] == 7 for log in loggers)


def test_opening_an_existing_log_path_directly_is_refused(tmp_path):
    first = RunLogger(
        tmp_path / "a.jsonl", game_version="v0.111.1", agent="r", seed=0, character="IRONCLAD"
    )
    first.close()
    with pytest.raises(FileExistsError):
        RunLogger(
            tmp_path / "a.jsonl", game_version="v0.111.1", agent="r", seed=0, character="IRONCLAD"
        )


def test_an_error_run_end_has_the_same_keys_as_a_normal_one(tmp_path):
    _, ok_path = _logged_run(tmp_path / "ok")
    game = ScriptedGame()
    game.post = lambda path, body: {"status": "ok"}  # type: ignore[method-assign]
    with pytest.raises(StuckError):
        with RunLogger.create(
            tmp_path / "bad", game_version="v0.111.1", agent="random", seed=0, character="IRONCLAD"
        ) as log:
            play_run(scripted_client(game), RandomAgent(seed=0), max_stuck=3, log=log)
    ok_end = load_run(ok_path).end
    bad_end = load_run(log.path).end
    assert set(bad_end) == set(ok_end)
    assert bad_end["error"] and bad_end["reached_game_over"] is False
    assert bad_end["unchanged_actions"] == 3


def test_a_real_potion_reward_state_parses_with_every_field_declared():
    """Recorded live in the 2.5 audit (seed 401): the potion item's own fields used to land in
    ``model_extra`` because no fixture had one."""
    from bot.tools.record_fixture import FIXTURES_ROOT

    raw = json.loads((FIXTURES_ROOT / "v0.111.1" / "extra" / "rewards_potion.json").read_text())
    state = parse_state(raw)
    potion = next(item for item in state.rewards.items if item.type == "potion")
    assert potion.potion_id == "WEAK_POTION"
    assert _unmodelled(state) == []
    assert ClaimReward(index=potion.index) in legal_actions(state)
