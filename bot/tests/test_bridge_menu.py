import json
from typing import Any

import pytest

from bot.bridge.client import BridgeClient, is_stable
from bot.bridge.menu import MenuError, WrongProfileError, start_run
from bot.bridge.state import EventState, GameOverState, MenuState
from bot.tools.record_fixture import FIXTURES_ROOT

FIXTURE_DIR = FIXTURES_ROOT / "v0.111.1"


class FakeClock:
    def __init__(self):
        self.now = 0.0

    def time(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.now += seconds


def _menu(screen: str, options: list, message: str = "") -> dict:
    return {"state_type": "menu", "menu_screen": screen, "message": message, "options": options}


def _named(*names: str, disabled: tuple[str, ...] = ()) -> list[dict]:
    return [{"name": n, "enabled": n not in disabled} for n in names]


CHARACTERS = ("IRONCLAD", "SILENT", "REGENT", "NECROBINDER", "DEFECT", "RANDOM_CHARACTER")


class FakeMenuGame:
    """A scripted game: answers menu_select like the live mod (shapes recorded in step 1.3)."""

    def __init__(self, screen: str = "main", profile: int = 2, continue_saved_run: bool = False):
        self.screen = screen
        self.profile = profile
        self.selected: str | None = None
        self.continue_saved_run = continue_saved_run
        self.embark_polls_left = 0
        self.event_loading_polls = 0
        self.posts: list[str] = []
        self.event = json.loads((FIXTURE_DIR / "event.json").read_text())

    def get(self, path: str) -> dict[str, Any]:
        if path.endswith("/profiles"):
            return {"current_profile_id": self.profile, "profiles": []}
        if self.screen == "run":
            if self.embark_polls_left > 0:
                self.embark_polls_left -= 1
                return _menu(
                    "character_select",
                    _named(
                        *CHARACTERS,
                        "confirm",
                        "embark",
                        "back",
                        disabled=("confirm", "embark", "back"),
                    ),
                )
            if self.event_loading_polls > 0:
                self.event_loading_polls -= 1
                return {**self.event, "event": {**self.event["event"], "options": []}}
            return self.event
        if self.screen == "main":
            options = ["singleplayer", "multiplayer", "compendium", "settings", "quit"]
            return _menu("main", (["continue"] if self.continue_saved_run else []) + options)
        if self.screen == "singleplayer":
            return _menu("singleplayer", _named("standard", "daily", "custom", "back"))
        if self.screen == "character_select":
            return _menu("character_select", _named(*CHARACTERS, "confirm", "embark", "back"))
        if self.screen == "profile_select":
            return _menu("profile_select", _named("profile_1", "profile_2", "profile_3", "back"))
        if self.screen == "tutorial_prompt":
            return _menu("tutorial_prompt", _named("no", "yes"))
        if self.screen == "popup":
            return _menu("popup", _named("ignore", "back"))
        if self.screen == "game_over":
            return {
                "state_type": "game_over",
                "game_over": {"message": "", "options": ["main_menu"]},
            }
        raise AssertionError(self.screen)

    def post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        option = body["option"]
        self.posts.append(option)
        transitions = {
            ("main", "singleplayer"): "singleplayer",
            ("main", "continue"): "run",
            ("singleplayer", "standard"): "character_select",
            ("profile_select", "profile_2"): "main",
            ("tutorial_prompt", "no"): "main",
            ("popup", "ignore"): "main",
            ("game_over", "main_menu"): "main",
        }
        if self.screen == "character_select":
            if option in CHARACTERS:
                self.selected = option
            elif option in ("confirm", "embark"):
                if self.selected is None:
                    return {"status": "error", "error": "No character selected"}
                self.screen = "run"
                self.embark_polls_left = 3
        elif (self.screen, option) in transitions:
            self.screen = transitions[(self.screen, option)]
        else:
            return {"status": "error", "error": f"unknown option {option!r} on {self.screen}"}
        return {"status": "ok", "message": f"Selected {option}"}


def _client(game: FakeMenuGame) -> BridgeClient:
    clock = FakeClock()
    return BridgeClient(
        transport=game, poll_interval=0.1, timeout=5.0, clock=clock.time, sleep=clock.sleep
    )


def test_start_run_walks_main_menu_to_the_first_event_of_an_ironclad_run():
    game = FakeMenuGame()
    state = start_run(_client(game), character="IRONCLAD")
    assert isinstance(state, EventState)
    assert game.posts == ["singleplayer", "standard", "IRONCLAD", "embark"]


def test_start_run_selects_the_requested_character():
    game = FakeMenuGame()
    start_run(_client(game), character="SILENT")
    assert game.selected == "SILENT"


def test_start_run_from_game_over_returns_to_the_main_menu_first():
    game = FakeMenuGame(screen="game_over")
    state = start_run(_client(game))
    assert isinstance(state, EventState)
    assert game.posts[0] == "main_menu"


@pytest.mark.parametrize(
    ("screen", "expected_first_click"),
    [("tutorial_prompt", "no"), ("popup", "ignore"), ("profile_select", "profile_2")],
)
def test_start_run_clears_blocking_screens(screen, expected_first_click):
    game = FakeMenuGame(screen=screen)
    state = start_run(_client(game))
    assert isinstance(state, EventState)
    assert game.posts[0] == expected_first_click


def test_start_run_continues_a_saved_run_instead_of_starting_a_second():
    game = FakeMenuGame(continue_saved_run=True)
    state = start_run(_client(game))
    assert isinstance(state, EventState)
    assert game.posts == ["continue"]


def test_start_run_refuses_to_touch_a_profile_other_than_the_bot_profile():
    game = FakeMenuGame(profile=1)
    with pytest.raises(WrongProfileError):
        start_run(_client(game))
    assert game.posts == []


def test_start_run_raises_on_a_menu_screen_it_does_not_know():
    game = FakeMenuGame()
    game.get = lambda path: (  # type: ignore[method-assign]
        {"current_profile_id": 2} if path.endswith("/profiles") else _menu("mystery", ["x"])
    )
    with pytest.raises(MenuError):
        start_run(_client(game))


def test_start_run_gives_up_instead_of_looping_forever():
    game = FakeMenuGame()
    game.post = lambda path, body: {"status": "ok"}  # type: ignore[method-assign]
    with pytest.raises(MenuError):
        start_run(_client(game), max_steps=10)


def test_character_select_is_not_stable_until_embark_is_enabled():
    # Seen live right after embark (and right after picking a character, per docs/BRIDGE.md):
    # confirm, embark and back are disabled or missing while the run loads.
    loading = _menu("character_select", _named(*CHARACTERS, "embark", disabled=("embark",)))
    assert not is_stable(loading)
    assert not is_stable(_menu("character_select", _named(*CHARACTERS)))
    assert is_stable(_menu("character_select", _named(*CHARACTERS, "embark")))
    assert is_stable(_menu("main", ["singleplayer"]))


def test_menu_state_types_parse_for_the_flow():
    assert isinstance(BridgeClient(transport=FakeMenuGame()).get_state(), MenuState)
    assert isinstance(
        BridgeClient(transport=FakeMenuGame(screen="game_over")).get_state(), GameOverState
    )


def test_start_run_waits_out_a_run_that_is_slow_to_load_after_embark():
    # Live: the first event has no options for several seconds after embark (step 1.3).
    game = FakeMenuGame()
    game.event_loading_polls = 40
    state = start_run(_client(game))
    assert isinstance(state, EventState)
    assert state.event is not None and state.event.options
