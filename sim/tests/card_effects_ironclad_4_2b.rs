//! Behaviour tests of step 4.2b: the Ironclad cards that read game state (calculated amounts,
//! conditions, the combat history, hand operations and per-card state).
//!
//! Every expected number is worked out by hand from `data/v0.111.1/cards.json` and the decompiled
//! `OnPlay` of the card (cited in `sim/effects/ironclad.toml`), not read back from the sim.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, TargetType};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand};
use sts2_sim::rng::{CombatRngs, Rng};

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight with `deck` against enemies of the given HP, turn 1 started, 10 energy.
fn fight_with(deck: &[(&str, u8)], enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let setup = CombatSetup {
        deck,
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
    c
}

/// Ten Strikes in the deck, five of them in the hand.
fn fight(enemy_hp: &[u32]) -> Combat {
    fight_with(&[("STRIKE_IRONCLAD", 0); 10], enemy_hp)
}

/// Puts a new card at the end of the hand and returns its index.
fn add(c: &mut Combat, id: &str, upgrade: u8) -> usize {
    let card = c.make_card(id, upgrade).unwrap();
    c.add_to_hand(card);
    c.pile(Hand).len() - 1
}

/// Plays the card at `index` at enemy 0 when it needs a target.
fn play(c: &mut Combat, index: usize) {
    let card = c.pile(Hand).cards()[index];
    let target = (c.db().def(card.def).target == TargetType::AnyEnemy).then_some(0);
    c.play(index, target).unwrap();
}

/// Exhausts the first `n` cards of the hand, to fill the exhaust pile.
fn exhaust_n(c: &mut Combat, n: usize) {
    for _ in 0..n {
        c.exhaust(0).unwrap();
    }
}

fn hp(c: &Combat) -> Vec<u32> {
    c.enemies().iter().map(|e| e.hp).collect()
}

const VULN: &str = "VULNERABLE_POWER";

/// Replaces a pile with new cards, top first.
fn set_pile(c: &mut Combat, kind: sts2_sim::pile::PileKind, ids: &[&str]) {
    let cards: Vec<_> = ids.iter().map(|id| c.make_card(id, 0).unwrap()).collect();
    c.replace_pile(kind, cards);
}

// ---- calculated amounts ----

#[test]
fn ashen_strike_adds_3_per_exhausted_card_and_4_upgraded() {
    let mut c = fight(&[100]);
    exhaust_n(&mut c, 2);
    let i = add(&mut c, "ASHEN_STRIKE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [88], "6 + 3 * 2");
    let mut c = fight(&[100]);
    exhaust_n(&mut c, 2);
    let i = add(&mut c, "ASHEN_STRIKE", 1);
    play(&mut c, i);
    assert_eq!(hp(&c), [86], "6 + 4 * 2");
}

#[test]
fn body_slam_deals_the_players_block_and_costs_nothing_upgraded() {
    let mut c = fight(&[100]);
    c.gain_block(7);
    let i = add(&mut c, "BODY_SLAM", 0);
    play(&mut c, i);
    assert_eq!((hp(&c), c.energy()), (vec![93], 9));
    let mut c = fight(&[100]);
    c.gain_block(7);
    let i = add(&mut c, "BODY_SLAM", 1);
    play(&mut c, i);
    assert_eq!((hp(&c), c.energy()), (vec![93], 10));
}

#[test]
fn bully_adds_2_per_vulnerable_stack_on_the_target() {
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(VULN, 3);
    let i = add(&mut c, "BULLY", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [90], "4 + 2 * 3");
}

#[test]
fn demonic_shield_loses_1_hp_then_doubles_block() {
    let mut c = fight(&[100]);
    c.gain_block(6);
    let i = add(&mut c, "DEMONIC_SHIELD", 0);
    play(&mut c, i);
    assert_eq!((c.player().hp, c.block()), (79, 12), "0 + 1 * 6 more block");
}

#[test]
fn expect_a_fight_reads_strength_but_never_below_zero() {
    let mut c = fight(&[100]);
    c.player_mut().apply_power("STRENGTH_POWER", 2);
    let i = add(&mut c, "EXPECT_A_FIGHT", 0);
    play(&mut c, i);
    assert_eq!(c.block(), 25, "15 + 5 * 2");
    let mut c = fight(&[100]);
    c.player_mut().apply_power("STRENGTH_POWER", -3);
    let i = add(&mut c, "EXPECT_A_FIGHT", 0);
    play(&mut c, i);
    assert_eq!(c.block(), 15, "negative Strength counts as 0");
    let mut c = fight(&[100]);
    c.player_mut().apply_power("STRENGTH_POWER", 2);
    let i = add(&mut c, "EXPECT_A_FIGHT", 1);
    play(&mut c, i);
    assert_eq!(c.block(), 32, "16 + 8 * 2");
}

#[test]
fn perfected_strike_counts_every_strike_in_combat_including_itself() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "PERFECTED_STRIKE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [72], "6 + 2 * 11 Strike-tagged cards");
}

#[test]
fn tear_asunder_hits_once_plus_once_per_unblocked_hit_taken() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "TEAR_ASUNDER", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [95], "1 hit of 5");
    let mut c = fight(&[100]);
    let b = add(&mut c, "BLOODLETTING", 0);
    play(&mut c, b);
    let i = add(&mut c, "TEAR_ASUNDER", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [90], "Bloodletting's HP loss counts: 2 hits of 5");
}

#[test]
fn whirlwind_hits_every_enemy_once_per_energy_spent() {
    let mut c = fight(&[100, 100]);
    let i = add(&mut c, "WHIRLWIND", 0);
    c.set_energy(3);
    play(&mut c, i);
    assert_eq!((hp(&c), c.energy()), (vec![85, 85], 0), "3 hits of 5");
    let mut c = fight(&[100, 100]);
    let i = add(&mut c, "WHIRLWIND", 1);
    c.set_energy(2);
    play(&mut c, i);
    assert_eq!(hp(&c), [84, 84], "2 hits of 8");
    let mut c = fight(&[100]);
    let i = add(&mut c, "WHIRLWIND", 0);
    c.set_energy(0);
    play(&mut c, i);
    assert_eq!(hp(&c), [100], "X = 0 is no hits");
}

// ---- conditions ----

#[test]
fn dismantle_hits_twice_against_a_vulnerable_target() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "DISMANTLE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [92]);
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(VULN, 1);
    let i = add(&mut c, "DISMANTLE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [84]);
}

#[test]
fn spite_hits_more_times_only_after_losing_hp_this_turn() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "SPITE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [95]);
    let mut c = fight(&[100]);
    let b = add(&mut c, "BLOODLETTING", 0);
    play(&mut c, b);
    let i = add(&mut c, "SPITE", 1);
    play(&mut c, i);
    assert_eq!(hp(&c), [85], "3 hits of 5 upgraded");
}

#[test]
fn spite_ignores_hp_lost_on_an_earlier_turn() {
    let mut c = fight(&[100]);
    let b = add(&mut c, "BLOODLETTING", 0);
    play(&mut c, b);
    c.end_turn().unwrap();
    let i = add(&mut c, "SPITE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [95], "last turn's loss does not count");
}

#[test]
fn evil_eye_gains_block_twice_after_an_exhaust_this_turn() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "EVIL_EYE", 0);
    play(&mut c, i);
    assert_eq!(c.block(), 8);
    let mut c = fight(&[100]);
    exhaust_n(&mut c, 1);
    let i = add(&mut c, "EVIL_EYE", 1);
    play(&mut c, i);
    assert_eq!(c.block(), 22, "11 twice");
}

#[test]
fn dominate_gains_strength_equal_to_the_targets_vulnerable_after_applying_its_own() {
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(VULN, 2);
    let i = add(&mut c, "DOMINATE", 0);
    play(&mut c, i);
    assert_eq!(c.enemies()[0].power(VULN), 3);
    assert_eq!(c.player().power("STRENGTH_POWER"), 3);
    let mut c = fight(&[100]);
    let i = add(&mut c, "DOMINATE", 1);
    play(&mut c, i);
    assert_eq!(c.player().power("STRENGTH_POWER"), 2, "upgraded applies 2");
}

#[test]
fn molten_fist_doubles_vulnerable_only_if_the_target_survives() {
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(VULN, 3);
    let i = add(&mut c, "MOLTEN_FIST", 0);
    play(&mut c, i);
    assert_eq!((hp(&c), c.enemies()[0].power(VULN)), (vec![90], 6));
    let mut c = fight(&[100]);
    let i = add(&mut c, "MOLTEN_FIST", 0);
    play(&mut c, i);
    assert_eq!(c.enemies()[0].power(VULN), 0, "nothing to double");
    let mut c = fight(&[10]);
    c.enemies_mut()[0].apply_power(VULN, 3);
    let i = add(&mut c, "MOLTEN_FIST", 0);
    play(&mut c, i);
    // `CreatureCmd.KillWithoutCheckingWinCondition` strips a dead creature's powers, so nothing
    // is left to double (and the card's `IsAlive` check would stop it anyway).
    assert_eq!(
        c.enemies()[0].power(VULN),
        0,
        "a dead target is not doubled"
    );
}

#[test]
fn pacts_end_needs_three_exhausted_cards_to_deal_damage() {
    let mut c = fight(&[100, 100]);
    exhaust_n(&mut c, 2);
    let i = add(&mut c, "PACTS_END", 0);
    c.play(i, None).unwrap();
    assert_eq!(hp(&c), [100, 100]);
    let mut c = fight(&[100, 100]);
    exhaust_n(&mut c, 3);
    let i = add(&mut c, "PACTS_END", 0);
    c.play(i, None).unwrap();
    assert_eq!(hp(&c), [82, 82]);
}

#[test]
fn feed_raises_max_hp_only_when_it_kills() {
    let mut c = fight(&[10]);
    let i = add(&mut c, "FEED", 0);
    play(&mut c, i);
    assert_eq!((c.player().hp, c.player().max_hp), (83, 83));
    let mut c = fight(&[100]);
    let i = add(&mut c, "FEED", 0);
    play(&mut c, i);
    assert_eq!((c.player().hp, c.player().max_hp), (80, 80));
}

// ---- hand operations ----

#[test]
fn cinder_exhausts_the_hand_card_the_card_selection_stream_picks() {
    // Seed 3085484133485156116 gives NextInt(2) = 1, 1, 0, 0 (see the Sword Boomerang test).
    let mut c = fight(&[100]);
    set_pile(&mut c, Hand, &["STRIKE_IRONCLAD", "DEFEND_IRONCLAD"]);
    c.set_card_selection_rng(Rng::from_seed(3_085_484_133_485_156_116));
    let i = add(&mut c, "CINDER", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [82]);
    assert_eq!(c.pile_ids(Exhaust), ["DEFEND_IRONCLAD"]);
    assert_eq!(c.pile_ids(Hand), ["STRIKE_IRONCLAD"]);
}

#[test]
fn cinder_with_an_empty_hand_still_attacks_and_picks_nothing() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Hand, &[]);
    let i = add(&mut c, "CINDER", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [82]);
    assert!(c.pile_ids(Exhaust).is_empty());
}

#[test]
fn fiend_fire_exhausts_the_hand_and_hits_once_per_card() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Hand,
        &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD", "DEFEND_IRONCLAD"],
    );
    let i = add(&mut c, "FIEND_FIRE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [79], "3 hits of 7");
    assert_eq!(c.pile(Exhaust).len(), 4, "the hand and Fiend Fire itself");
    let mut c = fight(&[100]);
    set_pile(&mut c, Hand, &[]);
    let i = add(&mut c, "FIEND_FIRE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [100], "an empty hand is no hits");
}

#[test]
fn second_wind_exhausts_only_non_attacks_for_block_each() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Hand,
        &["STRIKE_IRONCLAD", "DEFEND_IRONCLAD", "DEFEND_IRONCLAD"],
    );
    let i = add(&mut c, "SECOND_WIND", 0);
    play(&mut c, i);
    assert_eq!(c.block(), 10);
    assert_eq!(c.pile_ids(Hand), ["STRIKE_IRONCLAD"]);
    assert_eq!(c.pile_ids(Exhaust), ["DEFEND_IRONCLAD", "DEFEND_IRONCLAD"]);
    assert_eq!(
        c.pile_ids(Discard),
        ["SECOND_WIND"],
        "it has no Exhaust keyword"
    );
}

#[test]
fn pillage_draws_until_a_non_attack() {
    let mut c = fight(&[100]);
    set_pile(
        &mut c,
        Draw,
        &[
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "DEFEND_IRONCLAD",
            "BASH",
        ],
    );
    let before = c.pile(Hand).len();
    let i = add(&mut c, "PILLAGE", 0);
    play(&mut c, i);
    assert_eq!(hp(&c), [94]);
    assert_eq!(
        c.pile(Hand).len(),
        before + 3,
        "two Strikes, then the Defend"
    );
    assert_eq!(c.pile_ids(Draw), ["BASH"]);
}

#[test]
fn pillage_stops_when_nothing_is_left_to_draw() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Draw, &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]);
    set_pile(&mut c, Discard, &[]);
    let before = c.pile(Hand).len();
    let i = add(&mut c, "PILLAGE", 0);
    play(&mut c, i);
    assert_eq!(c.pile(Hand).len(), before + 2);
}

#[test]
fn pillage_stops_at_a_full_hand() {
    let mut c = fight(&[100]);
    set_pile(&mut c, Hand, &["DEFEND_IRONCLAD"; 9]);
    set_pile(&mut c, Draw, &["STRIKE_IRONCLAD"; 5]);
    let i = add(&mut c, "PILLAGE", 0);
    play(&mut c, i);
    assert_eq!(c.pile(Hand).len(), 10);
    assert_eq!(c.pile(Draw).len(), 4, "only one Strike fit in the hand");
}

// ---- per-card state ----

#[test]
fn rampage_adds_its_increase_to_its_own_damage_on_every_play() {
    let mut c = fight_with(&[("RAMPAGE", 0)], &[100]);
    play(&mut c, 0);
    assert_eq!(hp(&c), [90]);
    c.end_turn().unwrap();
    play(&mut c, 0);
    assert_eq!(hp(&c), [75], "10, then 15");
    c.end_turn().unwrap();
    play(&mut c, 0);
    assert_eq!(hp(&c), [55], "then 20");
}

#[test]
fn rampage_state_belongs_to_the_card_not_to_its_name() {
    let mut c = fight_with(&[("RAMPAGE", 0), ("RAMPAGE", 0)], &[1000]);
    play(&mut c, 0);
    assert_eq!(hp(&c), [990]);
    c.end_turn().unwrap();
    assert_eq!(c.pile(Hand).len(), 2);
    play(&mut c, 0);
    play(&mut c, 0);
    assert_eq!(hp(&c), [965], "one Rampage deals 15 and the other 10");
}

#[test]
fn rampage_upgraded_adds_10_per_play() {
    let mut c = fight_with(&[("RAMPAGE", 1)], &[100]);
    play(&mut c, 0);
    c.end_turn().unwrap();
    play(&mut c, 0);
    assert_eq!(hp(&c), [100 - 10 - 20]);
}
