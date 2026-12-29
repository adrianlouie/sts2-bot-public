from bot.agents.selection import SelectionDriver, is_selection, prompt_of
from bot.bridge.actions import ConfirmSelection, Proceed, SelectCard
from bot.bridge.legal import legal_actions
from bot.tests.test_choice_fixtures import choice_state


def test_the_driver_picks_with_the_callback_confirms_and_retoggles_if_confirm_did_nothing():
    state = choice_state("card_select_upgrade")
    picks = [SelectCard(index=3), SelectCard(index=1)]
    shown = picks + [ConfirmSelection()]
    driver = SelectionDriver()
    last_first = lambda _state, fresh: fresh[-1]  # noqa: E731
    assert driver.choose(state, picks, last_first) == SelectCard(index=1)
    assert driver.choose(state, shown, last_first) == ConfirmSelection()
    # still on the same screen: the confirm did nothing, so the first pick is toggled again
    assert driver.choose(state, shown, last_first) == SelectCard(index=1)
    assert driver.choose(state, shown, last_first) == ConfirmSelection()


def test_a_pick_is_never_repeated_until_every_pick_has_been_made():
    state = choice_state("card_select_upgrade")
    picks = [SelectCard(index=0), SelectCard(index=1)]
    driver = SelectionDriver()
    first = driver.choose(state, picks, lambda _s, fresh: fresh[0])
    second = driver.choose(state, picks, lambda _s, fresh: fresh[0])
    assert {first, second} == set(picks)


def test_selection_screens_are_recognised_by_their_actions_and_prompt():
    assert is_selection(legal_actions(choice_state("card_select_upgrade")))
    assert not is_selection([Proceed()])
    assert prompt_of(choice_state("card_select_upgrade")) == "Choose a card to Upgrade."


def _enchant_screen(cards: int = 6):
    """A "Choose 3 cards to Enchant." screen that, as live, shows confirm enabled from the start."""
    base = choice_state("card_select_upgrade").model_dump(mode="json")
    screen = base["card_select"]
    screen.update(
        screen_type="NDeckEnchantSelectScreen",
        prompt="Choose 3 cards to Enchant.",
        can_confirm=True,
        cards=screen["cards"][:cards],
    )
    from bot.bridge.state import parse_state

    return parse_state(base)


def test_a_prompt_that_asks_for_several_cards_gets_that_many_picks_before_confirm():
    from bot.agents.selection import required_picks

    assert required_picks("Choose 3 cards to Enchant.") == 3
    assert required_picks("Choose 2 Common Cards to Add to Your Deck.") == 2
    assert required_picks("Choose a card to Upgrade.") == 1
    assert required_picks("Choose up to 3 cards to Exhaust.") == 1
    assert required_picks("") == 1


def test_confirm_waits_for_the_third_card_even_though_the_screen_offers_it_at_once():
    state = _enchant_screen()
    actions = legal_actions(state)
    assert any(isinstance(a, ConfirmSelection) for a in actions)  # offered from the start
    driver = SelectionDriver()
    first_pick = lambda _s, fresh: fresh[0]  # noqa: E731
    taken = [driver.choose(state, actions, first_pick) for _ in range(4)]
    assert [type(a) for a in taken] == [SelectCard, SelectCard, SelectCard, ConfirmSelection]
    assert len({a for a in taken[:3]}) == 3  # three different cards


def test_a_confirm_that_did_nothing_on_a_multi_pick_screen_picks_another_card_not_a_retoggle():
    state = _enchant_screen()
    actions = legal_actions(state)
    driver = SelectionDriver()
    first_pick = lambda _s, fresh: fresh[0]  # noqa: E731
    taken = [driver.choose(state, actions, first_pick) for _ in range(6)]
    assert isinstance(taken[3], ConfirmSelection)
    assert isinstance(taken[4], SelectCard) and taken[4] not in taken[:3]  # a fourth card
    assert isinstance(taken[5], ConfirmSelection)


def test_a_screen_with_fewer_cards_than_asked_for_confirms_after_all_of_them():
    state = _enchant_screen(cards=2)
    actions = legal_actions(state)
    driver = SelectionDriver()
    first_pick = lambda _s, fresh: fresh[0]  # noqa: E731
    taken = [driver.choose(state, actions, first_pick) for _ in range(3)]
    assert [type(a) for a in taken] == [SelectCard, SelectCard, ConfirmSelection]


def test_confirms_from_the_enchant_preview_after_the_last_pick():
    """Once the game itself shows the preview (the last pick opens it), only its confirm works:
    the driver confirms at once and never toggles a card again (docs/BRIDGE.md, enchant wedge)."""
    state = _enchant_screen()
    raw = state.model_dump(mode="json")
    raw["card_select"].update(preview_showing=True, can_confirm=True)
    from bot.bridge.state import parse_state

    previewing = parse_state(raw)
    actions = legal_actions(previewing)
    driver = SelectionDriver()
    first_pick = lambda _s, fresh: fresh[0]  # noqa: E731
    taken = [driver.choose(previewing, actions, first_pick) for _ in range(1)]
    assert [type(a) for a in taken] == [ConfirmSelection]
