//! Behaviour tests of step 4.2c: the Ironclad cards that stop to ask the player to pick a card
//! (Armaments, Brand, Burning Pact, Headbutt, True Grit) and the ones that auto-play cards from
//! the draw pile (Cascade, Havoc).
//!
//! Every expected number is worked out by hand from `data/v0.111.1/cards.json` and the decompiled
//! `OnPlay` of the card (cited in `sim/effects/ironclad.toml`), not read back from the sim.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, TargetType};
use sts2_sim::combat::{
    Choice, ChoiceKind, Combat, CombatSetup, EnemySetup, FightState, PlayError, PlayOutcome,
};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{self, Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::rng::{CombatRngs, Rng};

/// `shuffle` of run seed 0 in `rng_vectors.json`: `NextInt(2)` = 1, 1, 0, 0, ... straight from the
/// game's DLL (see `card_effects_ironclad.rs`).
const SEED_1_1_0_0: u64 = 3_085_484_133_485_156_116;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight against enemies of the given HP, turn 1 started, 10 energy. The hand and the other
/// piles are emptied so each test builds exactly the piles it needs.
fn fight(enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let setup = CombatSetup {
        deck: &deck,
        player_hp: 80,
        enemies: enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect(),
        card_pool: "IRONCLAD_CARD_POOL",
        locked_cards: &[],
    };
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects));
    c.start_turn();
    c.set_energy(10);
    for kind in [Draw, Hand, Discard, Exhaust, Play] {
        c.replace_pile(kind, Vec::new());
    }
    c
}

/// Replaces a pile with new cards, top first, each given as `(id, upgrade)`.
fn set_pile(c: &mut Combat, kind: PileKind, cards: &[(&str, u8)]) {
    let made: Vec<_> = cards
        .iter()
        .map(|(id, up)| c.make_card(id, *up).unwrap())
        .collect();
    c.replace_pile(kind, made);
}

/// Puts a new card at the end of the hand and returns its index.
fn add(c: &mut Combat, id: &str, upgrade: u8) -> usize {
    let card = c.make_card(id, upgrade).unwrap();
    c.add_to_hand(card);
    c.pile(Hand).len() - 1
}

/// Plays the card at `index` at enemy 0 when it needs a target.
fn play(c: &mut Combat, index: usize) -> PlayOutcome {
    let card = c.pile(Hand).cards()[index];
    let target = (c.db().def(card.def).target == TargetType::AnyEnemy).then_some(0);
    c.play(index, target).unwrap()
}

/// The choice a play stopped at.
fn choice(outcome: PlayOutcome) -> Choice {
    match outcome {
        PlayOutcome::NeedsChoice(choice) => choice,
        PlayOutcome::Done => panic!("expected a choice, the play finished"),
    }
}

/// The uid of the first card of a pile with this id.
fn uid_of(c: &Combat, kind: PileKind, id: &str) -> u32 {
    c.pile(kind)
        .cards()
        .iter()
        .find(|x| c.db().def(x.def).id == id && x.upgrade == 0)
        .unwrap_or_else(|| panic!("no unupgraded {id} in {kind:?}"))
        .uid
}

fn hp(c: &Combat) -> Vec<u32> {
    c.enemies().iter().map(|e| e.hp).collect()
}

fn upgrades(c: &Combat, kind: PileKind) -> Vec<u8> {
    c.pile(kind).cards().iter().map(|x| x.upgrade).collect()
}

// ---- Armaments ----

#[test]
fn armaments_asks_among_the_upgradable_cards_and_upgrades_the_pick() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Hand,
        &[
            ("STRIKE_IRONCLAD", 0),
            ("STRIKE_IRONCLAD", 1),
            ("DEFEND_IRONCLAD", 0),
        ],
    );
    let i = add(&mut c, "ARMAMENTS", 0);
    let ask = choice(play(&mut c, i));
    assert_eq!(ask.kind, ChoiceKind::UpgradeFromHand);
    let strike = uid_of(&c, Hand, "STRIKE_IRONCLAD");
    let defend = uid_of(&c, Hand, "DEFEND_IRONCLAD");
    assert_eq!(
        ask.options,
        [strike, defend],
        "the upgraded Strike and Armaments itself are not offered"
    );
    assert_eq!(c.block(), 5, "the block comes before the choice");
    assert_eq!(c.choose(&[strike]), Ok(PlayOutcome::Done));
    assert_eq!(upgrades(&c, Hand), [1, 1, 0]);
    assert_eq!(c.pile_ids(Discard), ["ARMAMENTS"]);
    // The upgraded Strike deals 9.
    play(&mut c, 0);
    assert_eq!(hp(&c), [91]);
}

#[test]
fn armaments_with_one_upgradable_card_upgrades_it_without_asking() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Hand,
        &[("STRIKE_IRONCLAD", 1), ("DEFEND_IRONCLAD", 0)],
    );
    let i = add(&mut c, "ARMAMENTS", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!(upgrades(&c, Hand), [1, 1]);
    assert!(c.pending_choice().is_none());
}

#[test]
fn armaments_with_nothing_to_upgrade_only_blocks() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Hand, &[("STRIKE_IRONCLAD", 1)]);
    let i = add(&mut c, "ARMAMENTS", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!((c.block(), upgrades(&c, Hand)), (5, vec![1]));
}

#[test]
fn upgraded_armaments_upgrades_every_upgradable_hand_card_without_asking() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Hand,
        &[
            ("STRIKE_IRONCLAD", 0),
            ("STRIKE_IRONCLAD", 1),
            ("DEFEND_IRONCLAD", 0),
        ],
    );
    let i = add(&mut c, "ARMAMENTS", 1);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!(upgrades(&c, Hand), [1, 1, 1]);
    assert_eq!(
        c.block(),
        5,
        "the upgrade of Armaments does not change its block"
    );
}

// ---- Brand ----

#[test]
fn brand_loses_1_hp_exhausts_the_pick_and_gains_strength() {
    for (upgrade, strength) in [(0, 1), (1, 2)] {
        let mut c = fight(&[100]);
        set_pile(
            &mut c,
            Hand,
            &[("STRIKE_IRONCLAD", 0), ("DEFEND_IRONCLAD", 0)],
        );
        let i = add(&mut c, "BRAND", upgrade);
        let ask = choice(play(&mut c, i));
        assert_eq!(ask.kind, ChoiceKind::ExhaustFromHand);
        assert_eq!(
            ask.options.len(),
            2,
            "Brand is in the play pile, not the hand"
        );
        assert_eq!(c.player().hp, 79);
        assert_eq!(
            c.player().power("STRENGTH_POWER"),
            0,
            "Strength comes after the pick"
        );
        let defend = uid_of(&c, Hand, "DEFEND_IRONCLAD");
        assert_eq!(c.choose(&[defend]), Ok(PlayOutcome::Done));
        assert_eq!(c.pile_ids(Exhaust), ["DEFEND_IRONCLAD"]);
        assert_eq!(c.pile_ids(Hand), ["STRIKE_IRONCLAD"]);
        assert_eq!(c.player().power("STRENGTH_POWER"), strength);
        assert_eq!(
            c.pile_ids(Discard),
            ["BRAND"],
            "Brand has no Exhaust of its own"
        );
    }
}

#[test]
fn brand_takes_the_only_hand_card_and_with_an_empty_hand_still_gains_strength() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Hand, &[("STRIKE_IRONCLAD", 0)]);
    let i = add(&mut c, "BRAND", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!(c.pile_ids(Exhaust), ["STRIKE_IRONCLAD"]);
    let mut c = fight(&[100]);
    let i = add(&mut c, "BRAND", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!((c.player().hp, c.player().power("STRENGTH_POWER")), (79, 1));
    assert!(c.pile(Exhaust).is_empty());
}

// ---- Burning Pact ----

#[test]
fn burning_pact_exhausts_the_pick_then_draws_2_and_3_upgraded() {
    for (upgrade, drawn) in [(0, 2), (1, 3)] {
        let mut c = fight(&[100]);
        set_pile(
            &mut c,
            Hand,
            &[("STRIKE_IRONCLAD", 0), ("DEFEND_IRONCLAD", 0)],
        );
        set_pile(&mut c, Draw, &[("BASH", 0); 5]);
        let i = add(&mut c, "BURNING_PACT", upgrade);
        let ask = choice(play(&mut c, i));
        assert_eq!(ask.options.len(), 2);
        let strike = uid_of(&c, Hand, "STRIKE_IRONCLAD");
        assert_eq!(c.choose(&[strike]), Ok(PlayOutcome::Done));
        assert_eq!(c.pile_ids(Exhaust), ["STRIKE_IRONCLAD"]);
        assert_eq!(c.pile(Hand).len(), 1 + drawn, "the Defend plus the draws");
        assert_eq!(c.pile_ids(Discard), ["BURNING_PACT"]);
    }
}

#[test]
fn a_card_exhausted_by_a_choice_counts_as_exhausted_this_turn() {
    // Evil Eye gains 8 block, and 8 more after an exhaust this turn.
    let mut c = fight(&[100]);
    set_pile(&mut c, Hand, &[("STRIKE_IRONCLAD", 0)]);
    let i = add(&mut c, "BURNING_PACT", 0);
    play(&mut c, i);
    let i = add(&mut c, "EVIL_EYE", 0);
    play(&mut c, i);
    assert_eq!(c.block(), 16);
    let mut c = fight(&[100]);
    let i = add(&mut c, "EVIL_EYE", 0);
    play(&mut c, i);
    assert_eq!(c.block(), 8);
}

// ---- Headbutt ----

#[test]
fn headbutt_puts_the_picked_discard_card_on_top_of_the_draw_pile() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Discard,
        &[("STRIKE_IRONCLAD", 0), ("DEFEND_IRONCLAD", 0), ("BASH", 0)],
    );
    set_pile(&mut c, Draw, &[("INFLAME", 0)]);
    let i = add(&mut c, "HEADBUTT", 0);
    let ask = choice(play(&mut c, i));
    assert_eq!(ask.kind, ChoiceKind::DiscardToDrawTop);
    assert_eq!(
        ask.options.len(),
        3,
        "Headbutt is not in the discard pile yet"
    );
    assert_eq!(hp(&c), [91], "the 9 damage comes before the choice");
    let defend = uid_of(&c, Discard, "DEFEND_IRONCLAD");
    assert_eq!(c.choose(&[defend]), Ok(PlayOutcome::Done));
    assert_eq!(c.pile_ids(Draw), ["DEFEND_IRONCLAD", "INFLAME"]);
    assert_eq!(c.pile_ids(Discard), ["STRIKE_IRONCLAD", "BASH", "HEADBUTT"]);
}

#[test]
fn headbutt_does_not_ask_with_an_empty_discard_pile_or_a_decided_fight() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "HEADBUTT", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!(hp(&c), [91]);
    let mut c = fight(&[5]);
    set_pile(
        &mut c,
        Discard,
        &[("STRIKE_IRONCLAD", 0), ("DEFEND_IRONCLAD", 0)],
    );
    let i = add(&mut c, "HEADBUTT", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!(c.state(), FightState::Won);
    assert!(
        c.pile(Draw).is_empty(),
        "nothing moves once the fight is decided"
    );
}

// ---- True Grit ----

#[test]
fn true_grit_exhausts_a_random_card_from_the_card_selection_stream() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Hand,
        &[("STRIKE_IRONCLAD", 0), ("DEFEND_IRONCLAD", 0)],
    );
    c.set_card_selection_rng(Rng::from_seed(SEED_1_1_0_0));
    let i = add(&mut c, "TRUE_GRIT", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!(c.block(), 7);
    assert_eq!(
        c.pile_ids(Exhaust),
        ["DEFEND_IRONCLAD"],
        "NextInt(2) = 1 picks the second card"
    );
}

#[test]
fn upgraded_true_grit_asks_which_card_to_exhaust() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Hand,
        &[("STRIKE_IRONCLAD", 0), ("DEFEND_IRONCLAD", 0)],
    );
    let i = add(&mut c, "TRUE_GRIT", 1);
    let ask = choice(play(&mut c, i));
    assert_eq!(ask.kind, ChoiceKind::ExhaustFromHand);
    assert_eq!(c.block(), 9);
    let strike = uid_of(&c, Hand, "STRIKE_IRONCLAD");
    assert_eq!(c.choose(&[strike]), Ok(PlayOutcome::Done));
    assert_eq!(c.pile_ids(Exhaust), ["STRIKE_IRONCLAD"]);
}

// ---- Havoc ----

#[test]
fn havoc_plays_the_top_card_for_free_and_exhausts_it() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &[("STRIKE_IRONCLAD", 0); 3]);
    let i = add(&mut c, "HAVOC", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert_eq!(hp(&c), [94]);
    assert_eq!(c.energy(), 9, "only Havoc's own energy is spent");
    assert_eq!(c.pile_ids(Exhaust), ["STRIKE_IRONCLAD"]);
    assert_eq!(c.pile(Draw).len(), 2);
    assert_eq!(c.pile_ids(Discard), ["HAVOC"]);
    assert!(c.pile(Play).is_empty());
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &[("STRIKE_IRONCLAD", 0)]);
    let i = add(&mut c, "HAVOC", 1);
    play(&mut c, i);
    assert_eq!(c.energy(), 10, "upgraded Havoc is free");
}

#[test]
fn havoc_with_no_cards_to_draw_does_nothing_and_reshuffles_the_discard_pile_first() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "HAVOC", 0);
    assert_eq!(play(&mut c, i), PlayOutcome::Done);
    assert!(c.pile(Exhaust).is_empty());
    let mut c = fight(&[100]);
    set_pile(&mut c, Discard, &[("DEFEND_IRONCLAD", 0)]);
    let i = add(&mut c, "HAVOC", 0);
    play(&mut c, i);
    assert_eq!(
        c.block(),
        5,
        "the Defend came back through a reshuffle and played"
    );
    assert_eq!(c.pile_ids(Exhaust), ["DEFEND_IRONCLAD"]);
}

#[test]
fn an_auto_played_card_that_asks_stops_the_whole_play_until_answered() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &[("BRAND", 0), ("STRIKE_IRONCLAD", 0)]);
    set_pile(
        &mut c,
        Hand,
        &[("STRIKE_IRONCLAD", 0), ("DEFEND_IRONCLAD", 0)],
    );
    let i = add(&mut c, "HAVOC", 0);
    let ask = choice(play(&mut c, i));
    assert_eq!(ask.kind, ChoiceKind::ExhaustFromHand);
    assert_eq!(
        ask.options.len(),
        2,
        "neither Havoc nor Brand is in the hand"
    );
    assert_eq!(
        c.pile(Play).len(),
        2,
        "Havoc and Brand are both being played"
    );
    let strike = uid_of(&c, Hand, "STRIKE_IRONCLAD");
    assert_eq!(c.choose(&[strike]), Ok(PlayOutcome::Done));
    assert_eq!(c.player().power("STRENGTH_POWER"), 1);
    assert_eq!(
        c.pile_ids(Exhaust),
        ["STRIKE_IRONCLAD", "BRAND"],
        "the pick, then Brand forced to exhaust"
    );
    assert_eq!(c.pile_ids(Discard), ["HAVOC"]);
    assert!(c.pile(Play).is_empty());
}

#[test]
fn auto_play_sends_unplayable_cards_to_their_result_pile_and_flags_unmodelled_ones() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &[("WOUND", 0)]);
    let i = add(&mut c, "HAVOC", 0);
    play(&mut c, i);
    assert_eq!(c.pile_ids(Exhaust), ["WOUND"], "Havoc forces the exhaust");
    assert!(
        c.unmodelled().is_empty(),
        "an Unplayable card is a rule, not a gap"
    );
    let mut c = fight(&[100]);
    // Every Ironclad card has a program, so a card of another character stands in for a gap.
    set_pile(&mut c, Draw, &[("NEUTRALIZE", 0)]);
    let i = add(&mut c, "HAVOC", 0);
    play(&mut c, i);
    assert_eq!(c.pile_ids(Exhaust), ["NEUTRALIZE"]);
    assert_eq!(
        c.unmodelled(),
        ["NEUTRALIZE"],
        "a card with no effect program is flagged"
    );
    assert_eq!(hp(&c), [100], "and it did nothing");
}

#[test]
fn an_auto_played_x_cost_card_takes_the_energy_left_as_x_without_spending_it() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &[("WHIRLWIND", 0)]);
    let i = add(&mut c, "HAVOC", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [55], "9 energy left after Havoc: 9 hits of 5");
    assert_eq!(c.energy(), 9);
    assert_eq!(c.last_x(), 9);
}

// ---- Cascade ----

#[test]
fn cascade_plays_x_cards_and_x_plus_1_upgraded() {
    for (upgrade, played) in [(0, 2), (1, 3)] {
        let mut c = fight(&[100]);
        set_pile(&mut c, Draw, &[("STRIKE_IRONCLAD", 0); 5]);
        let i = add(&mut c, "CASCADE", upgrade);
        c.set_energy(2);
        assert_eq!(play(&mut c, i), PlayOutcome::Done);
        assert_eq!(hp(&c), [100 - 6 * played]);
        assert_eq!(c.energy(), 0, "Cascade spends all the energy");
        assert_eq!(c.pile(Draw).len(), 5 - played as usize);
        assert_eq!(
            c.pile(Discard).len(),
            played as usize + 1,
            "the Strikes and Cascade"
        );
        assert!(
            c.pile(Exhaust).is_empty(),
            "Cascade does not force an exhaust"
        );
    }
}

#[test]
fn cascade_at_zero_energy_plays_nothing_and_upgraded_plays_one() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &[("STRIKE_IRONCLAD", 0); 2]);
    let i = add(&mut c, "CASCADE", 0);
    c.set_energy(0);
    play(&mut c, i);
    assert_eq!(hp(&c), [100]);
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &[("STRIKE_IRONCLAD", 0); 2]);
    let i = add(&mut c, "CASCADE", 1);
    c.set_energy(0);
    play(&mut c, i);
    assert_eq!(hp(&c), [94]);
}

#[test]
fn cascade_aims_each_attack_with_the_targets_stream() {
    let mut c = fight(&[100, 100]);
    c.set_targets_rng(Rng::from_seed(SEED_1_1_0_0));
    set_pile(&mut c, Draw, &[("STRIKE_IRONCLAD", 0); 3]);
    let i = add(&mut c, "CASCADE", 0);
    c.set_energy(3);
    c.play(i, None).unwrap();
    assert_eq!(hp(&c), [94, 88], "targets 1, 1, 0");
}

#[test]
fn cascade_stops_when_the_piles_run_out() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &[("STRIKE_IRONCLAD", 0)]);
    let i = add(&mut c, "CASCADE", 0);
    c.set_energy(3);
    play(&mut c, i);
    assert_eq!(hp(&c), [94]);
    // The Strike it played is in the discard pile, but a reshuffle only happens when a card is
    // taken from an empty draw pile, so with X = 3 the Strike is not played a second time.
    assert_eq!(c.pile(Discard).len(), 2);
}

#[test]
fn cascade_drops_the_cards_it_has_not_played_once_the_fight_is_won() {
    // `CardCmd.AutoPlay` returns at once when the fight is over, so the cards already taken from
    // the draw pile stay in the play pile (`TODO(4.7b1a)`: confirm against a live log).
    let mut c = fight(&[5]);
    set_pile(&mut c, Draw, &[("STRIKE_IRONCLAD", 0); 3]);
    let i = add(&mut c, "CASCADE", 0);
    c.set_energy(3);
    play(&mut c, i);
    assert_eq!(c.state(), FightState::Won);
    assert_eq!(c.pile(Play).len(), 2);
}

// ---- the API around a pending choice ----

#[test]
fn nothing_else_can_be_done_while_a_choice_is_open_and_a_wrong_pick_changes_nothing() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Hand,
        &[("STRIKE_IRONCLAD", 0), ("DEFEND_IRONCLAD", 0)],
    );
    let i = add(&mut c, "BRAND", 0);
    let ask = choice(play(&mut c, i));
    assert_eq!(c.pending_choice(), Some(&ask));
    assert_eq!(c.play(0, Some(0)), Err(PlayError::ChoicePending));
    assert_eq!(c.discard(0), Err(PlayError::ChoicePending));
    assert_eq!(c.exhaust(0), Err(PlayError::ChoicePending));
    assert_eq!(c.end_turn(), Err(PlayError::ChoicePending));
    assert_eq!(c.choose(&[9999]), Err(PlayError::InvalidChoice));
    assert_eq!(c.choose(&[]), Err(PlayError::InvalidChoice));
    assert_eq!(
        c.choose(&ask.options),
        Err(PlayError::InvalidChoice),
        "exactly one card"
    );
    assert_eq!(
        c.pending_choice(),
        Some(&ask),
        "a wrong pick leaves the choice open"
    );
    assert_eq!(c.pile(Hand).len(), 2);
    assert_eq!(c.choose(&[ask.options[0]]), Ok(PlayOutcome::Done));
    assert!(c.pending_choice().is_none());
}

#[test]
fn choosing_with_no_choice_open_is_an_error() {
    let mut c = fight(&[100]);
    assert_eq!(c.choose(&[0]), Err(PlayError::NoChoicePending));
}
