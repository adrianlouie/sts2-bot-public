//! Behaviour tests of step 4.3b: what the other powers that Ironclad cards apply do. Expected
//! numbers are worked out by hand from the decompiled power classes named in each test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, PlayOutcome};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::CombatRngs;

const STRENGTH: &str = "STRENGTH_POWER";
const DEXTERITY: &str = "DEXTERITY_POWER";
const VULNERABLE: &str = "VULNERABLE_POWER";
const TANK: &str = "TANK_POWER";
const COLOSSUS: &str = "COLOSSUS_POWER";
const CRUELTY: &str = "CRUELTY_POWER";
const UNMOVABLE: &str = "UNMOVABLE_POWER";
const BARRICADE: &str = "BARRICADE_POWER";
const DEMON_FORM: &str = "DEMON_FORM_POWER";
const PLATING: &str = "PLATING_POWER";
const PYRE: &str = "PYRE_POWER";
const AGGRESSION: &str = "AGGRESSION_POWER";
const NO_DRAW: &str = "NO_DRAW_POWER";
const FLAME_BARRIER: &str = "FLAME_BARRIER_POWER";
const SETUP_STRIKE: &str = "SETUP_STRIKE_POWER";
const MANGLE: &str = "MANGLE_POWER";

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight against enemies of the given HP, turn 1 started, 10 energy and empty piles, with the
/// power data loaded.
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

/// Plays a new card from the hand at enemy 0.
fn play(c: &mut Combat, id: &str) {
    let card = c.make_card(id, 0).unwrap();
    c.add_to_hand(card);
    let index = c.pile(Hand).len() - 1;
    let target = (c.db().def(card.def).target == sts2_sim::card::TargetType::AnyEnemy).then_some(0);
    assert_eq!(c.play(index, target), Ok(PlayOutcome::Done), "{id}");
}

/// HP the first enemy lost to one Strike (6 damage).
fn strike_damage(c: &mut Combat) -> u32 {
    let before = c.enemies()[0].hp;
    play(c, "STRIKE_IRONCLAD");
    before - c.enemies()[0].hp
}

#[test]
fn tank_makes_its_owner_take_one_and_a_half_times_the_damage_of_attacks() {
    let mut c = fight(&[100]);
    c.apply_player_power(TANK, 1);
    assert_eq!(
        c.enemy_attack(0, 10, 1),
        15,
        "10 x 1.5 (TankPower.ModifyDamageMultiplicative)"
    );
    assert_eq!(c.player().hp, 65);
}

#[test]
fn colossus_halves_what_a_vulnerable_attacker_deals_to_its_owner() {
    let mut c = fight(&[100, 100]);
    c.apply_player_power(COLOSSUS, 1);
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert_eq!(c.enemy_attack(0, 10, 1), 5, "a Vulnerable dealer");
    assert_eq!(c.enemy_attack(1, 10, 1), 10, "a healthy dealer");
}

#[test]
fn colossus_loses_a_stack_at_the_end_of_each_enemy_turn() {
    let mut c = fight(&[100]);
    c.apply_player_power(COLOSSUS, 2);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(COLOSSUS), 1);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(COLOSSUS), 0);
    assert!(c.player().powers.is_empty(), "removed at 0");
}

#[test]
fn cruelty_adds_its_percentage_to_the_vulnerable_multiplier_of_its_owners_attacks() {
    let mut c = fight(&[100]);
    c.apply_enemy_power(0, VULNERABLE, 2);
    c.apply_player_power(CRUELTY, 25);
    assert_eq!(
        strike_damage(&mut c),
        10,
        "6 x (1.5 + 0.25) = 10.5, truncated"
    );
    let mut c = fight(&[100]);
    c.apply_player_power(CRUELTY, 25);
    assert_eq!(strike_damage(&mut c), 6, "no Vulnerable, no change");
}

#[test]
fn cruelty_reads_the_dealer_not_the_owner_of_the_vulnerable() {
    let mut c = fight(&[100]);
    c.apply_enemy_power(0, CRUELTY, 25);
    c.apply_player_power(VULNERABLE, 2);
    assert_eq!(
        c.enemy_attack(0, 10, 1),
        17,
        "10 x (1.5 + 0.25) = 17.5: the dealer's own Cruelty"
    );
}

#[test]
fn unmovable_doubles_the_block_of_the_first_card_plays_of_the_turn() {
    let mut c = fight(&[100]);
    c.apply_player_power(UNMOVABLE, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 10, "the first block of the turn doubles");
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 15, "the second does not");
}

#[test]
fn unmovable_with_two_stacks_doubles_two_plays_and_resets_next_turn() {
    let mut c = fight(&[100]);
    c.apply_player_power(UNMOVABLE, 2);
    for _ in 0..3 {
        play(&mut c, "DEFEND_IRONCLAD");
    }
    assert_eq!(c.block(), 25, "10 + 10 + 5");
    c.end_turn().unwrap();
    assert_eq!(c.block(), 0);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 10, "a new turn counts from 0");
}

#[test]
fn unmovable_doubles_after_dexterity_is_added() {
    let mut c = fight(&[100]);
    c.apply_player_power(UNMOVABLE, 1);
    c.apply_player_power(DEXTERITY, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 12, "(5 + 1) x 2: additive before multiplicative");
}

/// Puts new cards of one kind in a pile.
fn fill(c: &mut Combat, kind: sts2_sim::pile::PileKind, id: &str, upgrade: u8, n: usize) {
    let cards: Vec<_> = (0..n).map(|_| c.make_card(id, upgrade).unwrap()).collect();
    c.replace_pile(kind, cards);
}

#[test]
fn barricade_keeps_the_players_block_between_turns() {
    let mut c = fight(&[100]);
    play(&mut c, "DEFEND_IRONCLAD");
    c.end_turn().unwrap();
    assert_eq!(
        c.block(),
        0,
        "without Barricade it is cleared (ShouldClearBlock)"
    );
    c.apply_player_power(BARRICADE, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    c.end_turn().unwrap();
    assert_eq!(c.block(), 5);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 5, "and keeps it for as many turns as it likes");
}

#[test]
fn demon_form_gives_its_stacks_of_strength_at_the_start_of_every_turn() {
    let mut c = fight(&[100]);
    c.apply_player_power(DEMON_FORM, 2);
    assert_eq!(
        c.player().power(STRENGTH),
        0,
        "nothing on the turn it is played"
    );
    c.end_turn().unwrap();
    assert_eq!(c.player().power(STRENGTH), 2);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(STRENGTH), 4);
}

#[test]
fn plating_gives_block_at_end_of_turn_and_loses_a_stack_at_the_start_of_the_next() {
    let mut c = fight(&[100]);
    c.apply_player_power(BARRICADE, 1);
    c.apply_player_power(PLATING, 3);
    c.apply_player_power(DEXTERITY, 2);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 3, "Unpowered: Dexterity leaves it alone");
    assert_eq!(c.player().power(PLATING), 2);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 5);
    assert_eq!(c.player().power(PLATING), 1);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 6);
    assert_eq!(c.player().power(PLATING), 0);
    assert!(
        c.player().powers.iter().all(|p| p.id != PLATING),
        "gone at 0"
    );
}

#[test]
fn pyre_raises_the_energy_of_the_next_turns_not_the_current_one() {
    let mut c = fight(&[100]);
    c.apply_player_power(PYRE, 1);
    assert_eq!(c.energy(), 10, "set by the test; Pyre does not add now");
    c.end_turn().unwrap();
    assert_eq!(c.energy(), 4, "3 + 1");
    assert_eq!(c.max_energy(), 4);
}

#[test]
fn aggression_moves_upgraded_attacks_from_the_discard_pile_to_the_hand_before_the_draw() {
    let mut c = fight(&[100]);
    fill(&mut c, Discard, "STRIKE_IRONCLAD", 0, 3);
    c.apply_player_power(AGGRESSION, 2);
    c.end_turn().unwrap();
    let upgraded = c
        .pile(Hand)
        .cards()
        .iter()
        .filter(|x| x.upgrade == 1)
        .count();
    assert_eq!(upgraded, 2, "two of the three Strikes, upgraded");
    assert_eq!(c.pile(Hand).len(), 3, "the third is drawn by the hand draw");
}

#[test]
fn aggression_takes_only_attacks_and_does_nothing_without_any() {
    let mut c = fight(&[100]);
    fill(&mut c, Discard, "DEFEND_IRONCLAD", 0, 4);
    c.apply_player_power(AGGRESSION, 2);
    c.end_turn().unwrap();
    assert!(
        c.pile(Hand).cards().iter().all(|x| x.upgrade == 0),
        "Skills are left alone"
    );
    let mut c = fight(&[100]);
    c.apply_player_power(AGGRESSION, 2);
    c.end_turn().unwrap();
    assert_eq!(c.pile(Hand).len(), 0, "an empty discard pile is no error");
}

#[test]
fn aggression_leaves_an_already_upgraded_attack_upgraded_once() {
    let mut c = fight(&[100]);
    fill(&mut c, Discard, "STRIKE_IRONCLAD", 1, 1);
    c.apply_player_power(AGGRESSION, 1);
    c.end_turn().unwrap();
    assert_eq!(c.pile(Hand).cards()[0].upgrade, 1);
}

#[test]
fn no_draw_stops_draws_during_the_turn_but_not_the_next_hand_draw() {
    let mut c = fight(&[100]);
    fill(&mut c, Draw, "STRIKE_IRONCLAD", 0, 8);
    c.apply_player_power(NO_DRAW, 1);
    assert_eq!(c.draw(2), 0);
    assert_eq!(c.pile(Hand).len(), 0);
    c.end_turn().unwrap();
    assert_eq!(c.pile(Hand).len(), 5, "the hand draw goes through");
    assert!(
        c.player().powers.iter().all(|p| p.id != NO_DRAW),
        "and No Draw is gone"
    );
    assert_eq!(c.draw(1), 1);
}

#[test]
fn flame_barrier_hits_the_attacker_back_even_when_block_absorbs_the_hit() {
    let mut c = fight(&[100]);
    c.apply_player_power(FLAME_BARRIER, 4);
    c.gain_block(20);
    assert_eq!(c.enemy_attack(0, 10, 2), 0, "all blocked");
    assert_eq!(c.enemies()[0].hp, 92, "two hits, 4 each");
}

#[test]
fn flame_barrier_is_gone_after_the_enemy_turn() {
    let mut c = fight(&[100]);
    c.apply_player_power(FLAME_BARRIER, 4);
    c.end_turn().unwrap();
    assert_eq!(c.enemy_attack(0, 10, 1), 10);
    assert_eq!(c.enemies()[0].hp, 100, "nothing reflected");
}

#[test]
fn setup_strike_gives_strength_for_one_turn_and_takes_it_back() {
    let mut c = fight(&[100]);
    c.apply_player_power(SETUP_STRIKE, 3);
    assert_eq!(c.player().power(STRENGTH), 3);
    assert_eq!(strike_damage(&mut c), 9);
    c.apply_player_power(SETUP_STRIKE, 3);
    assert_eq!(c.player().power(STRENGTH), 6, "two plays stack");
    c.end_turn().unwrap();
    assert_eq!(c.player().power(STRENGTH), 0);
    assert!(
        c.player().powers.is_empty(),
        "Strength at 0 is removed with it"
    );
}

#[test]
fn mangle_lowers_an_enemys_strength_until_the_end_of_its_turn() {
    let mut c = fight(&[100]);
    c.apply_enemy_power(0, MANGLE, 4);
    assert_eq!(
        c.enemies()[0].power(STRENGTH),
        -4,
        "negative Strength is allowed"
    );
    assert_eq!(c.enemy_attack(0, 10, 1), 6);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(STRENGTH), 0);
    assert!(c.enemies()[0].powers.is_empty());
}

#[test]
fn a_fight_without_power_data_ignores_every_new_modifier() {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let setup = CombatSetup {
        deck: &deck,
        player_hp: 80,
        enemies: vec![EnemySetup { hp: 100 }],
        card_pool: "IRONCLAD_CARD_POOL",
        locked_cards: &[],
    };
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1)).unwrap();
    c.start_turn();
    c.player_mut().apply_power(TANK, 1);
    c.player_mut().apply_power(STRENGTH, 3);
    assert_eq!(c.enemy_attack(0, 10, 1), 10);
}
