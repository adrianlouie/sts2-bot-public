//! Behaviour tests of step 4.3a: the Ironclad cards that needed powers with hooks or card hooks
//! (Crimson Mantle, Inferno, and in later commits Drum of Battle, Howl from Beyond, Midnight, Stomp
//! and Thrash).
//!
//! Expected numbers come from `data/v0.111.1/cards.json` and the decompiled power and card classes
//! cited in `sim/effects/ironclad.toml` and `sim/src/combat/hooks.rs`.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, Cost, TargetType};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, PlayOutcome};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::{CombatRngs, Rng};

const MANTLE: &str = "CRIMSON_MANTLE_POWER";
const INFERNO: &str = "INFERNO_POWER";

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight against enemies of the given HP, turn 1 started, 10 energy and empty piles.
fn fight(enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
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

/// Puts a new card at the end of the hand and returns its index.
fn add(c: &mut Combat, id: &str, upgrade: u8) -> usize {
    let card = c.make_card(id, upgrade).unwrap();
    c.add_to_hand(card);
    c.pile(Hand).len() - 1
}

/// Plays a new card, aimed at enemy 0 when it takes one target.
fn play(c: &mut Combat, id: &str, upgrade: u8) {
    let index = add(c, id, upgrade);
    let card = c.pile(Hand).cards()[index];
    let target = (c.db().def(card.def).target == TargetType::AnyEnemy).then_some(0);
    assert_eq!(c.play(index, target), Ok(PlayOutcome::Done), "{id}");
}

fn enemy_hp(c: &Combat) -> Vec<u32> {
    c.enemies().iter().map(|e| e.hp).collect()
}

#[test]
fn crimson_mantle_adds_7_stacks_and_one_self_damage_per_play_and_upgraded_10() {
    let mut c = fight(&[100]);
    play(&mut c, "CRIMSON_MANTLE", 0);
    let p = c.player().power_instance(MANTLE).unwrap();
    assert_eq!((p.amount, p.self_damage), (7, 1));
    play(&mut c, "CRIMSON_MANTLE", 0);
    let p = c.player().power_instance(MANTLE).unwrap();
    assert_eq!((p.amount, p.self_damage), (14, 2));
    let mut c = fight(&[100]);
    play(&mut c, "CRIMSON_MANTLE", 1);
    assert_eq!(c.player().power(MANTLE), 10);
}

#[test]
fn crimson_mantle_hurts_then_blocks_at_the_start_of_each_turn() {
    let mut c = fight(&[100]);
    play(&mut c, "CRIMSON_MANTLE", 0);
    assert_eq!(
        (c.player().hp, c.player().block),
        (80, 0),
        "nothing until the next turn"
    );
    c.end_turn().unwrap();
    assert_eq!((c.player().hp, c.player().block), (79, 7));
    c.end_turn().unwrap();
    assert_eq!(
        (c.player().hp, c.player().block),
        (78, 7),
        "block was cleared, then regained"
    );
}

#[test]
fn crimson_mantle_block_ignores_dexterity_and_frail() {
    let mut c = fight(&[100]);
    play(&mut c, "CRIMSON_MANTLE", 0);
    c.player_mut().apply_power("DEXTERITY_POWER", 3);
    c.player_mut().apply_power("FRAIL_POWER", 2);
    c.end_turn().unwrap();
    assert_eq!(c.player().block, 7, "Unpowered block");
}

#[test]
fn crimson_mantle_alone_hurts_no_enemy() {
    let mut c = fight(&[100, 100]);
    play(&mut c, "CRIMSON_MANTLE", 0);
    c.end_turn().unwrap();
    assert_eq!(enemy_hp(&c), [100, 100]);
}

#[test]
fn inferno_hurts_its_owner_at_turn_start_and_every_enemy_in_return() {
    let mut c = fight(&[100, 50]);
    play(&mut c, "INFERNO", 0);
    let p = c.player().power_instance(INFERNO).unwrap();
    assert_eq!((p.amount, p.self_damage), (6, 1));
    assert_eq!(enemy_hp(&c), [100, 50], "playing it hurts nobody");
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 79);
    assert_eq!(enemy_hp(&c), [94, 44]);
}

#[test]
fn inferno_upgraded_deals_9() {
    let mut c = fight(&[100]);
    play(&mut c, "INFERNO", 1);
    c.end_turn().unwrap();
    assert_eq!(enemy_hp(&c), [91]);
}

#[test]
fn inferno_answers_every_hp_loss_on_the_players_turn_once_each() {
    let mut c = fight(&[100]);
    play(&mut c, "INFERNO", 0);
    play(&mut c, "BLOODLETTING", 0);
    assert_eq!(c.player().hp, 77);
    assert_eq!(enemy_hp(&c), [94]);
    play(&mut c, "BLOODLETTING", 0);
    assert_eq!(enemy_hp(&c), [88]);
}

#[test]
fn inferno_stays_quiet_when_no_hp_was_lost_and_skips_the_dead() {
    let mut c = fight(&[100, 5]);
    play(&mut c, "INFERNO", 0);
    play(&mut c, "STRIKE_IRONCLAD", 0);
    assert_eq!(enemy_hp(&c), [94, 5], "attacking is not losing HP");
    c.enemies_mut()[1].hp = 0;
    play(&mut c, "BLOODLETTING", 0);
    assert_eq!(enemy_hp(&c), [88, 0]);
}

#[test]
fn inferno_damage_ignores_strength_and_vulnerable() {
    let mut c = fight(&[100]);
    play(&mut c, "INFERNO", 0);
    c.player_mut().apply_power("STRENGTH_POWER", 5);
    c.enemies_mut()[0].apply_power("VULNERABLE_POWER", 3);
    play(&mut c, "BLOODLETTING", 0);
    assert_eq!(enemy_hp(&c), [94], "Unpowered damage");
}

#[test]
fn inferno_and_crimson_mantle_hook_in_application_order() {
    let mut c = fight(&[100]);
    play(&mut c, "INFERNO", 0);
    play(&mut c, "CRIMSON_MANTLE", 0);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 78, "one point from each");
    assert_eq!(enemy_hp(&c), [88], "Inferno answers both");
    assert_eq!(c.player().block, 7);
}

/// Puts `count` Strikes in the draw pile.
fn stock_draw_pile(c: &mut Combat, count: usize) {
    let cards = (0..count)
        .map(|_| c.make_card("STRIKE_IRONCLAD", 0).unwrap())
        .collect();
    c.replace_pile(Draw, cards);
}

/// What the first card with this id in a pile costs now.
fn cost_in(c: &Combat, pile: sts2_sim::pile::PileKind, id: &str) -> Cost {
    let card = c
        .pile(pile)
        .cards()
        .iter()
        .find(|x| c.db().def(x.def).id == id)
        .unwrap_or_else(|| panic!("{id} is not in the pile"));
    c.cost(card)
}

// Drum of Battle

#[test]
fn drum_of_battle_draws_2_and_discards() {
    let mut c = fight(&[100]);
    stock_draw_pile(&mut c, 3);
    play(&mut c, "DRUM_OF_BATTLE", 0);
    assert_eq!(c.pile(Hand).len(), 2);
    assert_eq!(c.pile_ids(Discard), ["DRUM_OF_BATTLE"]);
    assert_eq!(c.energy(), 9);
}

#[test]
fn drum_of_battle_gains_2_energy_when_exhausted_and_3_upgraded() {
    for (upgrade, gain) in [(0, 2), (1, 3)] {
        let mut c = fight(&[100]);
        let index = add(&mut c, "DRUM_OF_BATTLE", upgrade);
        c.set_energy(0);
        c.exhaust(index).unwrap();
        assert_eq!(c.energy(), gain, "upgrade {upgrade}");
    }
}

#[test]
fn drum_of_battle_ignores_other_cards_being_exhausted() {
    let mut c = fight(&[100]);
    add(&mut c, "DRUM_OF_BATTLE", 0);
    let strike = add(&mut c, "STRIKE_IRONCLAD", 0);
    c.set_energy(0);
    c.exhaust(strike).unwrap();
    assert_eq!(c.energy(), 0);
}

// Howl from Beyond

#[test]
fn howl_from_beyond_plays_from_the_exhaust_pile_at_the_end_of_the_turn() {
    for (upgrade, damage) in [(0, 18), (1, 24)] {
        let mut c = fight(&[100, 100]);
        let howl = c.make_card("HOWL_FROM_BEYOND", upgrade).unwrap();
        c.replace_pile(Exhaust, vec![howl]);
        c.set_energy(0);
        c.end_turn().unwrap();
        assert_eq!(
            enemy_hp(&c),
            [100 - damage, 100 - damage],
            "upgrade {upgrade}"
        );
        assert!(c.pile(Exhaust).is_empty(), "it left the exhaust pile");
        assert!(c.pile(Play).is_empty());
    }
}

#[test]
fn howl_from_beyond_does_nothing_from_the_hand_and_each_howl_in_exhaust_plays() {
    let mut c = fight(&[100]);
    add(&mut c, "HOWL_FROM_BEYOND", 0);
    c.end_turn().unwrap();
    assert_eq!(enemy_hp(&c), [100], "a Howl in the hand is only discarded");
    let mut c = fight(&[100]);
    let a = c.make_card("HOWL_FROM_BEYOND", 0).unwrap();
    let b = c.make_card("HOWL_FROM_BEYOND", 0).unwrap();
    c.replace_pile(Exhaust, vec![a, b]);
    c.end_turn().unwrap();
    assert_eq!(enemy_hp(&c), [64]);
}

// Midnight

#[test]
fn midnight_costs_12_and_deals_60_or_72() {
    let mut c = fight(&[100]);
    let index = add(&mut c, "MIDNIGHT", 0);
    assert_eq!(c.cost(&c.pile(Hand).cards()[index]), Cost::Energy(12));
    c.set_energy(11);
    assert!(c.play(index, Some(0)).is_err(), "11 energy is not enough");
    c.set_energy(12);
    assert_eq!(c.play(index, Some(0)), Ok(PlayOutcome::Done));
    assert_eq!((c.energy(), enemy_hp(&c)), (0, vec![40]));
    let mut c = fight(&[100]);
    let index = add(&mut c, "MIDNIGHT", 1);
    c.set_energy(12);
    c.play(index, Some(0)).unwrap();
    assert_eq!(enemy_hp(&c), [28]);
}

#[test]
fn midnight_costs_1_less_for_each_card_exhausted_for_the_rest_of_the_fight() {
    let mut c = fight(&[100]);
    let midnight = c.make_card("MIDNIGHT", 0).unwrap();
    c.replace_pile(Draw, vec![midnight]);
    for _ in 0..3 {
        let i = add(&mut c, "STRIKE_IRONCLAD", 0);
        c.exhaust(i).unwrap();
    }
    assert_eq!(
        cost_in(&c, Draw, "MIDNIGHT"),
        Cost::Energy(9),
        "in the draw pile too"
    );
    c.end_turn().unwrap();
    assert_eq!(
        cost_in(&c, Hand, "MIDNIGHT"),
        Cost::Energy(9),
        "it outlasts the turn"
    );
}

#[test]
fn midnight_that_enters_the_fight_late_counts_the_cards_exhausted_before_it() {
    let mut c = fight(&[100]);
    for _ in 0..4 {
        let i = add(&mut c, "STRIKE_IRONCLAD", 0);
        c.exhaust(i).unwrap();
    }
    let index = add(&mut c, "MIDNIGHT", 0);
    assert_eq!(c.cost(&c.pile(Hand).cards()[index]), Cost::Energy(8));
}

#[test]
fn midnight_never_costs_less_than_nothing() {
    let mut c = fight(&[100]);
    let midnight = c.make_card("MIDNIGHT", 0).unwrap();
    c.replace_pile(Draw, vec![midnight]);
    for _ in 0..14 {
        let i = add(&mut c, "STRIKE_IRONCLAD", 0);
        c.exhaust(i).unwrap();
    }
    assert_eq!(cost_in(&c, Draw, "MIDNIGHT"), Cost::Energy(0));
}

// Stomp

#[test]
fn stomp_costs_3_and_deals_12_to_everyone_or_15_upgraded() {
    let mut c = fight(&[100, 100]);
    play(&mut c, "STOMP", 0);
    assert_eq!((c.energy(), enemy_hp(&c)), (7, vec![88, 88]));
    let mut c = fight(&[100, 100]);
    play(&mut c, "STOMP", 1);
    assert_eq!(enemy_hp(&c), [85, 85]);
}

#[test]
fn stomp_costs_1_less_for_each_attack_played_this_turn_down_to_nothing() {
    let mut c = fight(&[1000]);
    add(&mut c, "STOMP", 0);
    let expected = [2, 1, 0, 0];
    for (n, cost) in expected.into_iter().enumerate() {
        play(&mut c, "STRIKE_IRONCLAD", 0);
        assert_eq!(
            cost_in(&c, Hand, "STOMP"),
            Cost::Energy(cost),
            "after {} Attacks",
            n + 1
        );
    }
}

#[test]
fn stomp_ignores_skills() {
    let mut c = fight(&[100]);
    add(&mut c, "STOMP", 0);
    play(&mut c, "DEFEND_IRONCLAD", 0);
    assert_eq!(cost_in(&c, Hand, "STOMP"), Cost::Energy(3));
}

#[test]
fn stomp_catches_up_when_it_enters_the_fight_after_attacks_were_played() {
    let mut c = fight(&[1000]);
    play(&mut c, "STRIKE_IRONCLAD", 0);
    play(&mut c, "STRIKE_IRONCLAD", 0);
    add(&mut c, "STOMP", 0);
    assert_eq!(cost_in(&c, Hand, "STOMP"), Cost::Energy(1));
}

#[test]
fn stomp_gets_its_discount_in_any_pile_and_loses_it_at_the_end_of_the_turn() {
    let mut c = fight(&[1000]);
    let stomp = c.make_card("STOMP", 0).unwrap();
    c.replace_pile(Draw, vec![stomp]);
    play(&mut c, "STRIKE_IRONCLAD", 0);
    assert_eq!(cost_in(&c, Draw, "STOMP"), Cost::Energy(2));
    c.end_turn().unwrap();
    assert_eq!(
        cost_in(&c, Hand, "STOMP"),
        Cost::Energy(3),
        "a new turn, full price"
    );
}

#[test]
fn stomp_that_was_played_costs_one_less_in_the_discard_pile_until_the_turn_ends() {
    let mut c = fight(&[1000]);
    play(&mut c, "STOMP", 0);
    assert_eq!(
        cost_in(&c, Discard, "STOMP"),
        Cost::Energy(2),
        "its own play counts"
    );
}

// Thrash

#[test]
fn thrash_hits_twice_for_4_or_6_upgraded_and_with_no_attack_in_hand_changes_nothing_else() {
    let mut c = fight(&[100]);
    play(&mut c, "THRASH", 0);
    assert_eq!(enemy_hp(&c), [92]);
    assert!(c.pile(Exhaust).is_empty());
    let mut c = fight(&[100]);
    play(&mut c, "THRASH", 1);
    assert_eq!(enemy_hp(&c), [88]);
}

#[test]
fn thrash_exhausts_an_attack_from_the_hand_and_grows_by_its_damage() {
    let mut c = fight(&[1000]);
    add(&mut c, "STRIKE_IRONCLAD", 0);
    play(&mut c, "THRASH", 0);
    assert_eq!(c.pile_ids(Exhaust), ["STRIKE_IRONCLAD"]);
    assert!(c.pile(Hand).is_empty());
    let thrash = c.pile(Discard).cards()[0];
    c.replace_pile(Discard, vec![]);
    c.replace_pile(Hand, vec![thrash]);
    let before = enemy_hp(&c)[0];
    c.play(0, Some(0)).unwrap();
    assert_eq!(before - enemy_hp(&c)[0], 20, "two hits of 4 + 6");
}

#[test]
fn thrash_picks_the_attack_with_the_card_selection_stream() {
    let seed = 987_654_321;
    let pick = Rng::from_seed(seed).next_item_index(2).unwrap();
    let mut c = fight(&[1000]);
    c.set_card_selection_rng(Rng::from_seed(seed));
    add(&mut c, "STRIKE_IRONCLAD", 0);
    add(&mut c, "BASH", 0);
    add(&mut c, "DEFEND_IRONCLAD", 0);
    play(&mut c, "THRASH", 0);
    let expected = ["STRIKE_IRONCLAD", "BASH"][pick];
    assert_eq!(c.pile_ids(Exhaust), [expected], "Skills are never picked");
}

#[test]
fn thrash_adds_the_damage_as_strength_changes_it_and_vulnerable_does_not() {
    let mut c = fight(&[1000]);
    c.player_mut().apply_power("STRENGTH_POWER", 2);
    c.enemies_mut()[0].apply_power("VULNERABLE_POWER", 2);
    add(&mut c, "STRIKE_IRONCLAD", 0);
    let before = enemy_hp(&c)[0];
    play(&mut c, "THRASH", 0);
    assert_eq!(before - enemy_hp(&c)[0], 18, "two hits of (4 + 2) x 1.5");
    let thrash = c.pile(Discard).cards()[0];
    c.replace_pile(Discard, vec![]);
    c.replace_pile(Hand, vec![thrash]);
    let before = enemy_hp(&c)[0];
    c.play(0, Some(0)).unwrap();
    // The Strike added 6 + 2 = 8 (Strength counts, Vulnerable does not): (4 + 8 + 2) x 1.5 = 21.
    assert_eq!(before - enemy_hp(&c)[0], 42);
}

#[test]
fn thrash_keeps_the_fraction_of_a_weakened_attack() {
    let mut c = fight(&[1000]);
    c.apply_player_power("WEAK_POWER", 1);
    add(&mut c, "STRIKE_IRONCLAD", 0);
    play(&mut c, "THRASH", 0);
    // The Strike was weakened to 6 x 0.75 = 4.5, and the 0.5 is kept in the card.
    c.player_mut().apply_power("WEAK_POWER", -1);
    c.player_mut().apply_power("STRENGTH_POWER", 1);
    c.enemies_mut()[0].apply_power("VULNERABLE_POWER", 1);
    let thrash = c.pile(Discard).cards()[0];
    c.replace_pile(Discard, vec![]);
    c.replace_pile(Hand, vec![thrash]);
    let before = enemy_hp(&c)[0];
    c.play(0, Some(0)).unwrap();
    // (4 + 4.5 + 1) x 1.5 = 14.25 per hit, and each hit loses its fraction: 14, not 13.
    assert_eq!(before - enemy_hp(&c)[0], 28);
}

#[test]
fn thrash_that_picks_a_calculated_attack_marks_the_fight_unmodelled() {
    let mut c = fight(&[1000]);
    add(&mut c, "BODY_SLAM", 0);
    play(&mut c, "THRASH", 0);
    assert_eq!(c.unmodelled(), ["BODY_SLAM"]);
    assert_eq!(c.pile_ids(Exhaust), ["BODY_SLAM"]);
}
