import copy

from bot.agents.deck import STARTER_DECK_SIZE, DeckCard, DeckTracker
from bot.bridge.actions import SelectCardReward, ShopPurchase
from bot.bridge.state import parse_state
from bot.tests.scripted import raw_fixture
from bot.tests.test_choice_fixtures import choice_state


def _fight(floor: int = 2):
    raw = copy.deepcopy(raw_fixture("combat_monster"))
    raw["run"]["floor"] = floor
    return parse_state(raw)


def test_the_deck_is_unknown_before_the_first_fight_and_sized_as_the_starter_deck():
    deck = DeckTracker()
    assert not deck.known
    assert deck.size == STARTER_DECK_SIZE
    profile = deck.profile()
    assert (profile.attacks, profile.blockers, profile.basics) == (0, 0, 0)


def test_the_first_fight_rebuilds_the_deck_from_every_pile():
    state = _fight()
    player = state.player
    deck = DeckTracker()
    deck.observe(state)
    piles = (
        len(player.hand)
        + len(player.draw_pile)
        + len(player.discard_pile)
        + len(player.exhaust_pile)
    )
    assert deck.known and len(deck.cards) == piles == deck.size
    profile = deck.profile()
    assert profile.attacks > 0 and profile.blockers > 0 and profile.basics > 0


def test_a_fight_is_counted_once_so_cards_generated_mid_fight_do_not_join_the_deck():
    state = _fight()
    deck = DeckTracker()
    deck.observe(state)
    before = deck.size
    mid_fight = state.model_copy(deep=True)
    mid_fight.player.discard_pile.append(mid_fight.player.draw_pile[0])
    deck.observe(mid_fight)
    assert deck.size == before


def test_a_new_fight_replaces_the_deck_with_that_fights_piles():
    deck = DeckTracker()
    deck.observe(_fight(2))
    deck.observe(_fight(2).model_copy(deep=True))
    next_fight = _fight(3)
    next_fight.player.draw_pile = next_fight.player.draw_pile[:1]
    deck.observe(next_fight)
    assert deck.size == len(next_fight.player.hand) + 1 + len(next_fight.player.discard_pile) + len(
        next_fight.player.exhaust_pile
    )


def test_a_card_taken_from_a_reward_is_added_once_the_deck_is_known():
    deck = DeckTracker()
    reward = choice_state("card_reward_early")
    deck.observe(reward, SelectCardReward(card_index=0))
    assert not deck.known and deck.cards == []  # the first fight's piles will include it
    deck.observe(_fight())
    size = deck.size
    deck.observe(reward, SelectCardReward(card_index=0))
    assert deck.size == size + 1
    assert deck.cards[-1].name == reward.card_reward.cards[0].name


def test_a_card_bought_in_a_shop_is_added_but_a_relic_is_not():
    deck = DeckTracker()
    deck.observe(_fight())
    size = deck.size
    shop = choice_state("shop_early")
    card = next(i for i in shop.shop.items if i.category == "card")
    relic = next(i for i in shop.shop.items if i.category == "relic")
    deck.observe(shop, ShopPurchase(index=relic.index))
    assert deck.size == size
    deck.observe(shop, ShopPurchase(index=card.index))
    assert deck.size == size + 1


def test_a_remove_screen_lists_the_whole_deck():
    deck = DeckTracker()
    screen = choice_state("card_select_remove")
    deck.observe(screen)
    assert deck.known and deck.size == len(screen.card_select.cards)


def test_an_upgrade_screen_lists_only_upgradable_cards_so_it_is_not_the_deck():
    deck = DeckTracker()
    deck.observe(choice_state("card_select_upgrade"))
    assert not deck.known


def test_pile_cards_read_their_upgrade_from_the_name_and_basics_from_the_name():
    strike = DeckCard("Strike+", "Deal 9 damage.", "1", True)
    assert strike.base_name == "Strike" and strike.is_basic and strike.upgraded
    assert not DeckCard("Bash", "Deal 8 damage.", "2", False).is_basic


def test_an_unplayable_card_is_junk():
    assert DeckCard("Regret", "Unplayable.", "", False).is_junk
    assert not DeckCard("Strike", "Deal 6 damage.", "1", False).is_junk
