//! Behaviour tests of step 4.3c: the status and curse cards. Expected numbers are worked out by
//! hand from the decompiled card classes named in each test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, TargetType};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState, PlayError, PlayOutcome};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight against one enemy, turn 1 started, 10 energy and empty piles, with the power data and
/// the Ironclad and status effect files loaded.
fn fight() -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load_all(
        &[
            &root().join("effects/ironclad.toml"),
            &root().join("effects/status_curse.toml"),
        ],
        &cards,
    )
    .unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let setup = CombatSetup {
        deck: &deck,
        player_hp: 80,
        enemies: vec![EnemySetup { hp: 100 }],
        card_pool: "IRONCLAD_CARD_POOL",
        locked_cards: &[],
    };
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap();
    c.start_turn();
    c.set_energy(10);
    for kind in [Draw, Hand, Discard, Exhaust, Play] {
        c.replace_pile(kind, Vec::new());
    }
    c
}

/// Puts a new card in the hand and returns its hand index.
fn give(c: &mut Combat, id: &str) -> usize {
    let card = c.make_card(id, 0).unwrap();
    c.add_to_hand(card);
    c.pile(Hand).len() - 1
}

fn ids(c: &Combat, kind: sts2_sim::pile::PileKind) -> Vec<String> {
    c.pile(kind)
        .cards()
        .iter()
        .map(|card| c.db().def(card.def).id.clone())
        .collect()
}

#[test]
fn slimed_costs_one_draws_one_and_exhausts() {
    // `Slimed.OnPlay` draws `Cards` (1); the card has the Exhaust keyword and costs 1.
    let mut c = fight();
    let card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.replace_pile(Draw, vec![card]);
    let i = give(&mut c, "SLIMED");
    assert_eq!(c.play(i, None).unwrap(), PlayOutcome::Done);
    assert_eq!(c.energy(), 9);
    assert_eq!(ids(&c, Hand), ["STRIKE_IRONCLAD"]);
    assert_eq!(ids(&c, Exhaust), ["SLIMED"]);
}

#[test]
fn debris_spore_mind_and_toxic_cost_one_do_nothing_and_exhaust() {
    // `Debris.OnPlay` is empty; `SporeMind` and `Toxic` override no `OnPlay`.
    for id in ["DEBRIS", "SPORE_MIND", "TOXIC"] {
        let mut c = fight();
        let i = give(&mut c, id);
        assert_eq!(c.play(i, None).unwrap(), PlayOutcome::Done, "{id}");
        assert_eq!(c.energy(), 9, "{id}");
        assert_eq!(ids(&c, Exhaust), [id], "{id}");
        assert_eq!(c.player().hp, 80, "{id}");
    }
}

#[test]
fn beckon_plays_to_discard() {
    // Beckon has no Exhaust keyword, so a played one is discarded.
    let mut c = fight();
    let i = give(&mut c, "BECKON");
    c.play(i, None).unwrap();
    assert_eq!(c.energy(), 9);
    assert_eq!(ids(&c, Discard), ["BECKON"]);
}

#[test]
fn enthralled_costs_two_and_does_nothing() {
    let mut c = fight();
    let i = give(&mut c, "ENTHRALLED");
    c.play(i, None).unwrap();
    assert_eq!(c.energy(), 8);
    assert_eq!(ids(&c, Discard), ["ENTHRALLED"]);
}

const WEAK: &str = "WEAK_POWER";
const FRAIL: &str = "FRAIL_POWER";
const STRENGTH: &str = "STRENGTH_POWER";
const RUPTURE: &str = "RUPTURE_POWER";

/// Ten Strikes for the draw pile, so the next turn's hand does not draw the cards a test wants to
/// find in the discard pile.
fn fill_draw(c: &mut Combat) {
    let strikes: Vec<_> = (0..10)
        .map(|_| c.make_card("STRIKE_IRONCLAD", 0).unwrap())
        .collect();
    c.replace_pile(Draw, strikes);
}

/// Ends the turn and expects it to finish.
fn end_turn(c: &mut Combat) {
    assert_eq!(c.end_turn().unwrap(), PlayOutcome::Done);
}

#[test]
fn damage_cards_in_hand_at_turn_end_deal_their_damage_var_and_go_to_the_discard_pile() {
    // `OnTurnEndInHand` of Burn, Decay, Infection, Wither and Toxic: `CreatureCmd.Damage` of the
    // card's `Damage` var. Toxic has Exhaust, but only Ethereal cards are exhausted at turn end
    // (`CombatManager.ResolveTurnEndCardEffects`).
    for (id, damage) in [
        ("BURN", 2),
        ("DECAY", 2),
        ("INFECTION", 3),
        ("WITHER", 3),
        ("TOXIC", 5),
    ] {
        let mut c = fight();
        fill_draw(&mut c);
        give(&mut c, id);
        end_turn(&mut c);
        assert_eq!(c.player().hp, 80 - damage, "{id}");
        assert_eq!(ids(&c, Discard), [id], "{id}");
        assert!(c.unmodelled().is_empty(), "{id}");
    }
}

#[test]
fn burn_damage_is_soaked_up_by_block() {
    // `DamageVar(2, Unpowered | Move)` is blockable: 5 block takes all of it.
    let mut c = fight();
    fill_draw(&mut c);
    give(&mut c, "BURN");
    c.player_mut().block = 5;
    end_turn(&mut c);
    assert_eq!(c.player().hp, 80);
}

#[test]
fn bad_luck_and_beckon_lose_hp_through_block() {
    // `HpLossVar` damage is `Unblockable`: 100 block changes nothing.
    for (id, loss) in [("BAD_LUCK", 13), ("BECKON", 6)] {
        let mut c = fight();
        fill_draw(&mut c);
        give(&mut c, id);
        c.player_mut().block = 100;
        end_turn(&mut c);
        assert_eq!(c.player().hp, 80 - loss, "{id}");
    }
}

#[test]
fn regret_loses_hp_equal_to_the_hand_size_counted_before_ethereal_cards_exhaust() {
    // `Regret.BeforeSideTurnEnd` counts the hand (4 cards, the Dazed included), and `DoTurnEnd`
    // exhausts the Dazed only afterwards.
    let mut c = fight();
    fill_draw(&mut c);
    for id in ["REGRET", "DAZED", "STRIKE_IRONCLAD", "STRIKE_IRONCLAD"] {
        give(&mut c, id);
    }
    end_turn(&mut c);
    assert_eq!(c.player().hp, 76);
    assert_eq!(ids(&c, Exhaust), ["DAZED"]);
}

#[test]
fn two_regrets_each_count_the_whole_hand() {
    let mut c = fight();
    fill_draw(&mut c);
    for id in ["REGRET", "REGRET", "STRIKE_IRONCLAD", "STRIKE_IRONCLAD"] {
        give(&mut c, id);
    }
    end_turn(&mut c);
    assert_eq!(c.player().hp, 72);
}

#[test]
fn doubt_and_shame_give_a_debuff_that_lasts_through_the_enemy_turn() {
    // `Doubt` and `Shame` apply a new debuff, which skips its first tick (`SkipNextDurationTick`).
    for (id, power) in [("DOUBT", WEAK), ("SHAME", FRAIL)] {
        let mut c = fight();
        fill_draw(&mut c);
        give(&mut c, id);
        end_turn(&mut c);
        assert_eq!(c.player().power(power), 1, "{id}");
    }
}

#[test]
fn debt_does_nothing_in_combat_yet_and_is_recorded_as_unmodelled() {
    // The sim has no gold (`TODO(6.2)`), so Debt's `LoseGold` cannot run; it still reaches the
    // discard pile.
    let mut c = fight();
    fill_draw(&mut c);
    give(&mut c, "DEBT");
    end_turn(&mut c);
    assert_eq!(c.player().hp, 80);
    assert_eq!(c.unmodelled(), ["DEBT"]);
    assert_eq!(ids(&c, Discard), ["DEBT"]);
}

#[test]
fn turn_end_cards_resolve_before_the_hand_is_flushed_and_ethereal_cards_exhaust_first() {
    // `DoTurnEnd` exhausts the other Ethereal cards, then moves each turn-end card to the discard
    // pile; `FlushPlayerHand` discards the rest afterwards and keeps the Retain card.
    let mut c = fight();
    fill_draw(&mut c);
    for id in ["STRIKE_IRONCLAD", "BURN", "DAZED", "POOR_SLEEP"] {
        give(&mut c, id);
    }
    end_turn(&mut c);
    assert_eq!(ids(&c, Discard), ["BURN", "STRIKE_IRONCLAD"]);
    assert_eq!(ids(&c, Exhaust), ["DAZED"]);
    assert_eq!(ids(&c, Hand)[0], "POOR_SLEEP");
}

#[test]
fn burn_damage_gives_rupture_strength_because_the_card_was_never_played() {
    // `RupturePower.AfterDamageReceived`: a card source that is not in its `playedCards` pays
    // Strength at once.
    let mut c = fight();
    fill_draw(&mut c);
    c.apply_player_power(RUPTURE, 1);
    give(&mut c, "BURN");
    end_turn(&mut c);
    assert_eq!(c.player().power(STRENGTH), 1);
}

#[test]
fn a_burn_that_kills_the_player_ends_the_fight_before_the_flush() {
    let mut c = fight();
    fill_draw(&mut c);
    c.player_mut().hp = 1;
    give(&mut c, "BURN");
    give(&mut c, "STRIKE_IRONCLAD");
    end_turn(&mut c);
    assert_eq!(c.state(), FightState::Lost);
    // No next turn started: the draw pile is untouched.
    assert_eq!(c.pile(Draw).len(), 10);
}

#[test]
fn void_drawn_loses_one_energy_and_never_below_zero() {
    // `Void.AfterCardDrawn`: `PlayerCmd.LoseEnergy(Energy)` when the drawn card is this one.
    let mut c = fight();
    let voids: Vec<_> = (0..2).map(|_| c.make_card("VOID", 0).unwrap()).collect();
    c.replace_pile(Draw, voids);
    c.set_energy(1);
    c.draw(1);
    assert_eq!(c.energy(), 0);
    c.draw(1);
    assert_eq!(c.energy(), 0);
    assert_eq!(ids(&c, Hand), ["VOID", "VOID"]);
}

#[test]
fn void_in_the_turn_start_hand_costs_energy_after_it_was_reset() {
    // Energy resets before the hand is drawn (`CombatManager.SetupPlayerTurn`), so the draw takes
    // the energy off the new turn's total. One Void at each end of the draw pile: exactly one is
    // in the first five cards whichever end is the top.
    let mut c = fight();
    let mut cards = vec![c.make_card("VOID", 0).unwrap()];
    cards.extend((0..8).map(|_| c.make_card("STRIKE_IRONCLAD", 0).unwrap()));
    cards.push(c.make_card("VOID", 0).unwrap());
    c.replace_pile(Draw, cards);
    end_turn(&mut c);
    assert_eq!(c.energy(), c.max_energy() - 1);
}

const STAMPEDE: &str = "STAMPEDE_POWER";

/// Plays the card at a hand index, aimed at enemy 0 when it takes a target.
fn play_at(c: &mut Combat, index: usize) -> Result<PlayOutcome, PlayError> {
    let def = c.pile(Hand).cards()[index].def;
    let target = (c.db().def(def).target == TargetType::AnyEnemy).then_some(0);
    c.play(index, target)
}

#[test]
fn normality_blocks_the_fourth_play_this_turn() {
    // `Normality.ShouldPlay`: no card may be played once 3 plays have started this turn.
    let mut c = fight();
    give(&mut c, "NORMALITY");
    for _ in 0..4 {
        give(&mut c, "STRIKE_IRONCLAD");
    }
    for _ in 0..3 {
        assert_eq!(play_at(&mut c, 1).unwrap(), PlayOutcome::Done);
    }
    assert_eq!(play_at(&mut c, 1), Err(PlayError::BlockedByHook));
    assert_eq!(c.energy(), 7, "a refused play costs nothing");
}

#[test]
fn normality_counts_every_card_type_and_auto_plays() {
    // `CardPlaysStarted` has an entry for each play: Havoc's own and the Strike it auto-plays count
    // as well as the Defend.
    let mut c = fight();
    give(&mut c, "NORMALITY");
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.replace_pile(Draw, vec![strike]);
    let havoc = give(&mut c, "HAVOC");
    assert_eq!(play_at(&mut c, havoc).unwrap(), PlayOutcome::Done);
    assert_eq!(c.enemies()[0].hp, 94, "the auto-played Strike hit");
    let defend = give(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(play_at(&mut c, defend).unwrap(), PlayOutcome::Done);
    let next = give(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(play_at(&mut c, next), Err(PlayError::BlockedByHook));
}

#[test]
fn normality_outside_the_hand_blocks_nothing() {
    let mut c = fight();
    let normality = c.make_card("NORMALITY", 0).unwrap();
    c.replace_pile(Discard, vec![normality]);
    for _ in 0..4 {
        let i = give(&mut c, "STRIKE_IRONCLAD");
        assert_eq!(play_at(&mut c, i).unwrap(), PlayOutcome::Done);
    }
}

#[test]
fn normality_counts_from_zero_on_the_next_turn() {
    let mut c = fight();
    give(&mut c, "NORMALITY");
    for _ in 0..3 {
        let i = give(&mut c, "STRIKE_IRONCLAD");
        play_at(&mut c, i).unwrap();
    }
    fill_draw(&mut c);
    end_turn(&mut c);
    c.set_energy(10);
    give(&mut c, "NORMALITY");
    let i = give(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(play_at(&mut c, i).unwrap(), PlayOutcome::Done);
}

#[test]
fn normality_sends_a_blocked_auto_play_to_its_result_pile() {
    // The third play is Havoc; its Strike is refused by `ShouldPlay` and Havoc exhausts it
    // unplayed (`CardCmd.AutoPlay` then `MoveToResultPileWithoutPlaying`).
    let mut c = fight();
    give(&mut c, "NORMALITY");
    for _ in 0..2 {
        let i = give(&mut c, "DEFEND_IRONCLAD");
        play_at(&mut c, i).unwrap();
    }
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.replace_pile(Draw, vec![strike]);
    let havoc = give(&mut c, "HAVOC");
    assert_eq!(play_at(&mut c, havoc).unwrap(), PlayOutcome::Done);
    assert_eq!(c.enemies()[0].hp, 100);
    assert_eq!(ids(&c, Exhaust), ["STRIKE_IRONCLAD"]);
}

#[test]
fn enthralled_in_hand_blocks_other_cards_but_not_itself_or_an_auto_play() {
    // `Enthralled.ShouldPlay`: while it is in the hand only it can be played by hand; an auto-play
    // (here Stampede at the end of the turn) goes through.
    let mut c = fight();
    let enthralled = give(&mut c, "ENTHRALLED");
    let strike = give(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(play_at(&mut c, strike), Err(PlayError::BlockedByHook));
    assert_eq!(play_at(&mut c, enthralled).unwrap(), PlayOutcome::Done);
    let strike = give(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(play_at(&mut c, strike).unwrap(), PlayOutcome::Done);

    let mut c = fight();
    fill_draw(&mut c);
    c.apply_player_power(STAMPEDE, 1);
    give(&mut c, "ENTHRALLED");
    give(&mut c, "STRIKE_IRONCLAD");
    end_turn(&mut c);
    assert_eq!(c.enemies()[0].hp, 94);
}

const BLUR: &str = "BLUR_POWER";

#[test]
fn blur_keeps_block_for_one_turn_then_wears_off() {
    // `BlurPower.ShouldClearBlock` is false for its owner, and `AfterSideTurnStart` takes one
    // stack off, so with one stack the block survives one turn start only.
    let mut c = fight();
    fill_draw(&mut c);
    c.apply_player_power(BLUR, 1);
    c.player_mut().block = 7;
    end_turn(&mut c);
    assert_eq!(c.player().block, 7);
    assert_eq!(c.player().power(BLUR), 0);
    end_turn(&mut c);
    assert_eq!(c.player().block, 0);
}

#[test]
fn blur_hooks_are_all_covered() {
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let covered = sts2_sim::power::hook_coverage(BLUR);
    for hook in &powers.get(BLUR).unwrap().overrides {
        assert!(covered.iter().any(|(name, _)| name == hook), "{hook}");
    }
}

#[test]
fn unplayable_status_and_curse_cards_refuse_to_play() {
    for id in [
        "WOUND",
        "DAZED",
        "SOOT",
        "INJURY",
        "CLUMSY",
        "WRITHE",
        "GREED",
        "CURSE_OF_THE_BELL",
        "FOLLY",
        "ASCENDERS_BANE",
        "POOR_SLEEP",
        "BURN",
        "NORMALITY",
    ] {
        let mut c = fight();
        let i = give(&mut c, id);
        assert_eq!(c.play(i, None), Err(PlayError::Unplayable), "{id}");
    }
}

#[test]
fn ethereal_curses_exhaust_and_a_retained_one_stays_at_turn_end() {
    // Clumsy and Ascender's Bane are Ethereal (exhausted unless a turn-end effect says otherwise);
    // Poor Sleep is Retain, so the flush leaves it in the hand; Wound is plain and is discarded.
    let mut c = fight();
    fill_draw(&mut c);
    for id in ["CLUMSY", "ASCENDERS_BANE", "POOR_SLEEP", "WOUND"] {
        give(&mut c, id);
    }
    end_turn(&mut c);
    assert_eq!(ids(&c, Exhaust), ["CLUMSY", "ASCENDERS_BANE"]);
    assert_eq!(ids(&c, Discard), ["WOUND"]);
    assert_eq!(ids(&c, Hand)[0], "POOR_SLEEP");
}

#[test]
fn innate_curses_start_the_fight_in_the_first_hand() {
    // `CombatManager.SetupPlayerTurn` moves Innate cards to the top of the draw pile on turn 1.
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let mut deck = vec![("STRIKE_IRONCLAD", 0); 20];
    deck.extend([("WRITHE", 0), ("FOLLY", 0)]);
    let setup = CombatSetup {
        deck: &deck,
        player_hp: 80,
        enemies: vec![EnemySetup { hp: 100 }],
        card_pool: "IRONCLAD_CARD_POOL",
        locked_cards: &[],
    };
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1)).unwrap();
    c.start_turn();
    let hand = ids(&c, Hand);
    assert!(hand.contains(&"WRITHE".to_string()), "{hand:?}");
    assert!(hand.contains(&"FOLLY".to_string()), "{hand:?}");
}
