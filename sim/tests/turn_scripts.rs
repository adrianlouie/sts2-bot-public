//! Hand-written turn scripts for the combat core (plan step 4.1's acceptance test).
//!
//! Each script builds a fight from a seeded deck of real v0.111.1 cards, takes steps and checks
//! every pile, the energy, the block and the turn number. Draw orders are pinned as literals that
//! were worked out with an independent implementation of the game's generator (a few lines of
//! Python over the stream seed in `fixtures/v0.111.1/rng_vectors.json`), not copied from this
//! crate's output. The RNG itself is checked against the game's own DLL in `rng_matches_game.rs`.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, PlayError, Side};
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::rng::{CombatRngs, run_seed};

const STRIKE: &str = "STRIKE_IRONCLAD";
const DEFEND: &str = "DEFEND_IRONCLAD";

fn db() -> Arc<CardDb> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1/cards.json");
    Arc::new(CardDb::load(&path).expect("cards.json loads"))
}

/// A fight whose shuffle stream is `shuffle` of the run seed string `seed`, as in the game.
fn fight(deck: &[(&str, u8)], seed: &str) -> Combat {
    let rngs = CombatRngs::from_run_seed(run_seed(seed).unwrap());
    Combat::new(db(), CombatSetup::with_dummy_enemy(deck), rngs).expect("deck cards exist")
}

fn plain(ids: &[&str]) -> Vec<(&'static str, u8)> {
    ids.iter()
        .map(|id| {
            (
                Box::leak(id.to_string().into_boxed_str()) as &'static str,
                0,
            )
        })
        .collect()
}

fn starter() -> Vec<(&'static str, u8)> {
    let mut ids = vec![STRIKE; 5];
    ids.extend([DEFEND; 4]);
    ids.push("BASH");
    plain(&ids)
}

fn hand_index(c: &Combat, id: &str) -> usize {
    c.pile_ids(Hand)
        .iter()
        .position(|x| *x == id)
        .unwrap_or_else(|| panic!("{id} not in hand"))
}

/// Everything a refused action must leave alone.
fn snapshot(c: &Combat) -> (Vec<Vec<String>>, u32, u32, u32) {
    let piles = [Draw, Hand, Discard, Exhaust, Play].map(|k| {
        c.pile_ids(k)
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
    });
    (piles.to_vec(), c.energy(), c.block(), c.turn())
}

#[test]
fn opening_turn_draws_five_and_sets_three_energy() {
    let mut c = fight(&starter(), "TEST");
    c.start_turn();
    assert_eq!(
        c.pile_ids(Hand),
        vec![STRIKE, DEFEND, STRIKE, DEFEND, STRIKE]
    );
    assert_eq!(
        c.pile_ids(Draw),
        vec!["BASH", STRIKE, DEFEND, DEFEND, STRIKE]
    );
    assert!(c.pile_ids(Discard).is_empty());
    assert!(c.pile_ids(Exhaust).is_empty());
    assert_eq!(
        (c.energy(), c.turn(), c.round(), c.side()),
        (3, 1, 1, Side::Player)
    );
}

#[test]
fn played_attack_spends_energy_and_goes_to_discard() {
    let mut c = fight(&starter(), "TEST");
    c.start_turn();
    c.play(0, None).unwrap();
    assert_eq!(c.energy(), 2);
    assert_eq!(c.pile_ids(Hand), vec![DEFEND, STRIKE, DEFEND, STRIKE]);
    assert_eq!(c.pile_ids(Discard), vec![STRIKE]);
    assert!(c.pile_ids(Play).is_empty());
}

#[test]
fn exhaust_card_goes_to_exhaust_pile_and_power_leaves_combat() {
    let mut c = fight(&plain(&["IMPERVIOUS", "AGGRESSION"]), "TEST");
    c.start_turn();
    c.play(hand_index(&c, "IMPERVIOUS"), None).unwrap();
    assert_eq!(c.pile_ids(Exhaust), vec!["IMPERVIOUS"]);
    assert!(c.pile_ids(Discard).is_empty());
    c.play(hand_index(&c, "AGGRESSION"), None).unwrap();
    assert_eq!(c.energy(), 0);
    // A Power is removed from combat: it is in no pile, not even the exhaust pile.
    assert_eq!(c.pile_ids(Exhaust), vec!["IMPERVIOUS"]);
    assert!(
        c.pile_ids(Hand).is_empty()
            && c.pile_ids(Discard).is_empty()
            && c.pile_ids(Play).is_empty()
    );
}

#[test]
fn unplayable_and_unaffordable_cards_are_refused_without_change() {
    let mut c = fight(
        &plain(&["DAZED", "BARRICADE", STRIKE, STRIKE, STRIKE]),
        "TEST",
    );
    c.start_turn();
    let before = snapshot(&c);
    assert_eq!(
        c.play(hand_index(&c, "DAZED"), None),
        Err(PlayError::Unplayable)
    );
    assert_eq!(c.play(99, None), Err(PlayError::NotInHand));
    assert_eq!(snapshot(&c), before);

    for _ in 0..3 {
        c.play(hand_index(&c, STRIKE), None).unwrap();
    }
    let before = snapshot(&c);
    assert_eq!(
        c.play(hand_index(&c, "BARRICADE"), None),
        Err(PlayError::NotEnoughEnergy { cost: 3, energy: 0 })
    );
    assert_eq!(snapshot(&c), before);
}

#[test]
fn x_cost_card_spends_all_energy() {
    let mut c = fight(&plain(&["WHIRLWIND"]), "TEST");
    c.start_turn();
    c.play(0, None).unwrap();
    assert_eq!((c.energy(), c.last_x()), (0, 3));
    assert_eq!(c.pile_ids(Discard), vec!["WHIRLWIND"]);
}

#[test]
fn x_cost_card_with_no_energy_left_plays_with_x_zero() {
    let mut c = fight(&plain(&["WHIRLWIND", STRIKE, STRIKE, STRIKE]), "TEST");
    c.start_turn();
    for _ in 0..3 {
        c.play(hand_index(&c, STRIKE), None).unwrap();
    }
    c.play(hand_index(&c, "WHIRLWIND"), None).unwrap();
    assert_eq!((c.energy(), c.last_x()), (0, 0));
}

#[test]
fn end_turn_discards_hand_but_keeps_retain_and_exhausts_ethereal() {
    // Five cards, so the whole deck is in hand on turn 1.
    let mut c = fight(&plain(&["DAZED", "REAP", STRIKE, DEFEND, "BASH"]), "TEST");
    c.start_turn();
    assert_eq!(c.pile_ids(Hand).len(), 5);
    c.end_turn().unwrap();
    // Ethereal Dazed is exhausted, Retain Reap stays in hand, and the other three are discarded,
    // then shuffled back into the draw pile for the turn-2 draw, which brings Reap's hand to 4.
    assert_eq!(c.pile_ids(Exhaust), vec!["DAZED"]);
    assert_eq!(c.pile_ids(Hand)[0], "REAP");
    let mut rest: Vec<&str> = c.pile_ids(Hand)[1..].to_vec();
    rest.sort();
    assert_eq!(rest, vec!["BASH", DEFEND, STRIKE]);
    assert!(c.pile_ids(Discard).is_empty() && c.pile_ids(Draw).is_empty());
    assert_eq!(c.turn(), 2);
}

#[test]
fn next_turn_resets_energy_and_clears_block_but_not_on_turn_one() {
    let mut c = fight(&starter(), "TEST");
    c.gain_block(7);
    c.start_turn();
    assert_eq!(c.block(), 7, "player block survives the start of turn 1");
    c.play(0, None).unwrap();
    assert_eq!(c.energy(), 2);
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round(), c.energy(), c.block()), (2, 2, 3, 0));
}

#[test]
fn empty_draw_pile_reshuffles_discard_before_each_card() {
    // Draw order for seed TEST, from an independent implementation of the game's generator:
    // [DEFEND, BASH, STRIKE, STRIKE, STRIKE | DEFEND, STRIKE].
    let deck = plain(&[STRIKE, STRIKE, STRIKE, STRIKE, DEFEND, DEFEND, "BASH"]);
    let mut c = fight(&deck, "TEST");
    c.start_turn();
    assert_eq!(
        c.pile_ids(Hand),
        vec![DEFEND, "BASH", STRIKE, STRIKE, STRIKE]
    );
    assert_eq!(c.pile_ids(Draw), vec![DEFEND, STRIKE]);
    assert_eq!(
        c.shuffle_rng().counter(),
        6,
        "the initial shuffle of 7 cards draws 6 numbers"
    );

    c.end_turn().unwrap();
    // Two cards come off the draw pile, then the 5 discarded cards are sorted (BASH, DEFEND,
    // STRIKE x3) and shuffled to [BASH, STRIKE, STRIKE, STRIKE, DEFEND]; three of those follow.
    assert_eq!(
        c.pile_ids(Hand),
        vec![DEFEND, STRIKE, "BASH", STRIKE, STRIKE]
    );
    assert_eq!(c.pile_ids(Draw), vec![STRIKE, DEFEND]);
    assert!(c.pile_ids(Discard).is_empty());
    assert_eq!(
        c.shuffle_rng().counter(),
        10,
        "reshuffling 5 cards draws 4 more numbers"
    );
}

#[test]
fn draw_stops_when_draw_and_discard_are_both_empty() {
    let mut c = fight(&plain(&[STRIKE, DEFEND, "BASH"]), "TEST");
    c.start_turn();
    assert_eq!(c.pile_ids(Hand).len(), 3);
    assert_eq!(c.draw(5), 0);
    assert_eq!(c.pile_ids(Hand).len(), 3);

    let mut empty = fight(&[], "TEST");
    empty.start_turn();
    assert_eq!((empty.draw(5), empty.pile_ids(Hand).len()), (0, 0));
}

#[test]
fn draw_into_full_hand_leaves_cards_in_draw_pile() {
    let mut c = fight(&plain(&[STRIKE; 12]), "TEST");
    c.start_turn();
    assert_eq!(c.draw(10), 5, "only room for five more");
    assert_eq!((c.pile_ids(Hand).len(), c.pile_ids(Draw).len()), (10, 2));
    assert_eq!(c.draw(1), 0);
    assert_eq!(c.pile_ids(Draw).len(), 2);
}

#[test]
fn card_added_to_full_hand_goes_to_discard() {
    let mut c = fight(&plain(&[STRIKE; 12]), "TEST");
    c.start_turn();
    c.draw(5);
    let extra = c.make_card(DEFEND, 0).unwrap();
    c.add_to_hand(extra);
    assert_eq!(c.pile_ids(Hand).len(), 10);
    assert_eq!(c.pile_ids(Discard), vec![DEFEND]);
}

#[test]
fn discard_and_exhaust_effects_move_a_hand_card() {
    let mut c = fight(&starter(), "TEST");
    c.start_turn();
    c.discard(0).unwrap();
    c.exhaust(0).unwrap();
    assert_eq!(c.pile_ids(Discard), vec![STRIKE]);
    assert_eq!(c.pile_ids(Exhaust), vec![DEFEND]);
    assert_eq!(c.pile_ids(Hand), vec![STRIKE, DEFEND, STRIKE]);
    assert_eq!(c.discard(9), Err(PlayError::NotInHand));
    assert_eq!(c.exhaust(9), Err(PlayError::NotInHand));
}

#[test]
fn innate_cards_are_on_top_and_raise_opening_draw() {
    let innate = [
        "ASSASSINATE",
        "BACKSTAB",
        "BOOT_SEQUENCE",
        "DRAMATIC_ENTRANCE",
        "SUPPRESS",
        "MIND_BLAST",
    ];
    let mut ids: Vec<&str> = vec![STRIKE; 14];
    ids.extend(innate);
    let mut c = fight(&plain(&ids), "TEST");
    c.start_turn();
    let mut hand: Vec<&str> = c.pile_ids(Hand);
    hand.sort();
    let mut want = innate.to_vec();
    want.sort();
    assert_eq!(
        hand, want,
        "all six Innate cards, and no Strike, make the opening hand of six"
    );

    let mut ids: Vec<&str> = vec![STRIKE; 8];
    ids.extend(["ASSASSINATE"; 12]);
    let mut c = fight(&plain(&ids), "TEST");
    c.start_turn();
    assert_eq!(
        c.pile_ids(Hand),
        vec!["ASSASSINATE"; 10],
        "twelve Innate cards are capped at ten"
    );
}

#[test]
fn innate_cards_only_matter_on_turn_one() {
    let mut ids: Vec<&str> = vec![STRIKE; 10];
    ids.push("BACKSTAB");
    let mut c = fight(&plain(&ids), "TEST");
    c.start_turn();
    assert_eq!(
        c.pile_ids(Hand)[0],
        "BACKSTAB".to_string().as_str(),
        "innate is drawn first"
    );
    c.end_turn().unwrap();
    assert_eq!(c.pile_ids(Hand).len(), 5);
}

#[test]
fn same_seed_gives_same_fight_and_different_seed_differs() {
    let run = |seed: &str| {
        let mut c = fight(&starter(), seed);
        c.start_turn();
        c.end_turn().unwrap();
        (
            c.pile_ids(Hand)
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
            c.shuffle_rng().clone(),
        )
    };
    assert_eq!(run("TEST"), run("TEST"));
    let (_, a) = run("TEST");
    let (_, b) = run("OTHER");
    assert_ne!(a, b);
}

#[test]
fn zero_energy_turn_can_only_end() {
    let mut c = fight(&plain(&[STRIKE; 5]), "TEST");
    c.start_turn();
    for _ in 0..3 {
        c.play(0, None).unwrap();
    }
    assert_eq!(c.energy(), 0);
    assert_eq!(
        c.play(0, None),
        Err(PlayError::NotEnoughEnergy { cost: 1, energy: 0 })
    );
    c.end_turn().unwrap();
    assert_eq!(c.energy(), 3);
}

#[test]
fn unknown_card_in_deck_is_an_error_naming_it() {
    let rngs = CombatRngs::from_run_seed(run_seed("TEST").unwrap());
    let deck = [("NOT_A_CARD", 0)];
    let err = Combat::new(db(), CombatSetup::with_dummy_enemy(&deck), rngs).unwrap_err();
    assert!(err.to_string().contains("NOT_A_CARD"));
}
