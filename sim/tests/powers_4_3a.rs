//! Behaviour tests of step 4.3a: what Strength, Dexterity, Vulnerable, Weak and Frail do to
//! damage and block, and how debuffs wear off.
//!
//! Expected numbers are worked out by hand from the decompiled power classes
//! (`StrengthPower.ModifyDamageAdditive`, `VulnerablePower.ModifyDamageMultiplicative`,
//! `WeakPower`, `DexterityPower.ModifyBlockAdditive`, `FrailPower.ModifyBlockMultiplicative`) and
//! the order of `Hook.ModifyDamage`: additive first, then multiplicative.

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
const WEAK: &str = "WEAK_POWER";
const FRAIL: &str = "FRAIL_POWER";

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
fn vulnerable_multiplies_powered_attack_damage_by_1_5_and_truncates() {
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(VULNERABLE, 2);
    assert_eq!(strike_damage(&mut c), 9, "6 x 1.5");
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(VULNERABLE, 2);
    c.player_mut().apply_power(STRENGTH, 1);
    assert_eq!(
        strike_damage(&mut c),
        10,
        "7 x 1.5 = 10.5, and HP loss truncates"
    );
}

#[test]
fn vulnerable_damage_that_block_absorbs_with_a_fraction_left_loses_no_hp() {
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(VULNERABLE, 1);
    c.player_mut().apply_power(STRENGTH, 1);
    c.enemies_mut()[0].gain_block(10);
    assert_eq!(strike_damage(&mut c), 0, "10.5 into 10 block");
    assert_eq!(c.enemies()[0].block, 0);
}

#[test]
fn weak_multiplies_the_dealers_damage_by_0_75() {
    let mut c = fight(&[100]);
    c.player_mut().apply_power(WEAK, 1);
    assert_eq!(strike_damage(&mut c), 4, "6 x 0.75 = 4.5, truncated");
}

#[test]
fn weak_on_the_target_does_not_reduce_the_damage_it_takes() {
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(WEAK, 2);
    assert_eq!(strike_damage(&mut c), 6);
}

#[test]
fn strength_adds_before_vulnerable_multiplies() {
    let mut c = fight(&[100]);
    c.player_mut().apply_power(STRENGTH, 2);
    c.enemies_mut()[0].apply_power(VULNERABLE, 1);
    assert_eq!(strike_damage(&mut c), 12, "(6 + 2) x 1.5, not 6 x 1.5 + 2");
}

#[test]
fn strength_and_weak_together_add_then_multiply() {
    let mut c = fight(&[100]);
    c.player_mut().apply_power(STRENGTH, 2);
    c.player_mut().apply_power(WEAK, 1);
    assert_eq!(strike_damage(&mut c), 6, "(6 + 2) x 0.75");
}

#[test]
fn negative_strength_cannot_take_damage_below_zero() {
    let mut c = fight(&[100]);
    c.player_mut().apply_power(STRENGTH, -9);
    assert_eq!(strike_damage(&mut c), 0);
}

#[test]
fn strength_does_not_change_unpowered_damage() {
    // Bloodletting costs 3 HP as unblockable, unpowered damage: Strength and Vulnerable skip it.
    let mut c = fight(&[100]);
    c.player_mut().apply_power(STRENGTH, 5);
    c.player_mut().apply_power(VULNERABLE, 2);
    play(&mut c, "BLOODLETTING");
    assert_eq!(c.player().hp, 77);
}

#[test]
fn each_hit_of_a_multi_hit_attack_is_modified_and_truncated_alone() {
    let mut c = fight(&[100]);
    c.enemies_mut()[0].apply_power(VULNERABLE, 1);
    let before = c.enemies()[0].hp;
    play(&mut c, "TWIN_STRIKE");
    assert_eq!(
        before - c.enemies()[0].hp,
        14,
        "two hits of 5 x 1.5 = 7.5 -> 7"
    );
}

#[test]
fn dexterity_adds_and_frail_multiplies_card_block() {
    let mut c = fight(&[100]);
    c.player_mut().apply_power(DEXTERITY, 2);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.player().block, 7, "5 + 2");
    let mut c = fight(&[100]);
    c.player_mut().apply_power(FRAIL, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(
        c.player().block,
        3,
        "5 x 0.75 = 3.75, and block is a whole number"
    );
    let mut c = fight(&[100]);
    c.player_mut().apply_power(DEXTERITY, 2);
    c.player_mut().apply_power(FRAIL, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.player().block, 5, "(5 + 2) x 0.75 = 5.25");
}

#[test]
fn block_never_goes_below_zero() {
    let mut c = fight(&[100]);
    c.player_mut().apply_power(DEXTERITY, -9);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.player().block, 0);
}

#[test]
fn applying_through_a_card_stacks_and_removes_by_the_power_data() {
    let mut c = fight(&[100]);
    play(&mut c, "BASH");
    play(&mut c, "BASH");
    assert_eq!(c.enemies()[0].power(VULNERABLE), 4);
    c.player_mut().apply_power(STRENGTH, -3);
    play(&mut c, "INFLAME");
    assert_eq!(
        c.player().power(STRENGTH),
        -1,
        "Strength stays while negative (`AllowNegative`)"
    );
    play(&mut c, "INFLAME");
    assert_eq!(c.player().power(STRENGTH), 1);
}

#[test]
fn a_power_the_data_lacks_is_refused_when_the_fight_is_built() {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let empty = PowerDb::from_json_str(r#"{"powers":[]}"#).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 5];
    let setup = CombatSetup::with_dummy_enemy(&deck);
    let c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects));
    assert!(c.with_powers(Arc::new(empty)).is_err());
}

#[test]
fn debuffs_tick_down_at_the_end_of_the_enemy_turn_and_vanish_at_zero() {
    let mut c = fight(&[100, 100]);
    c.apply_enemy_power(0, VULNERABLE, 2);
    c.apply_enemy_power(0, WEAK, 1);
    c.apply_enemy_power(1, FRAIL, 3);
    c.apply_enemy_power(1, STRENGTH, 2);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(VULNERABLE), 1);
    assert_eq!(c.enemies()[0].power(WEAK), 0, "Weak 1 is gone");
    assert!(c.enemies()[0].power_instance(WEAK).is_none());
    assert_eq!(c.enemies()[1].power(FRAIL), 2);
    assert_eq!(c.enemies()[1].power(STRENGTH), 2, "buffs do not wear off");
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(VULNERABLE), 0);
}

#[test]
fn a_debuff_applied_to_the_player_skips_its_first_tick() {
    let mut c = fight(&[100]);
    c.apply_player_power(WEAK, 2);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(WEAK), 2, "the first tick is skipped");
    c.end_turn().unwrap();
    assert_eq!(c.player().power(WEAK), 1);
}

#[test]
fn stacking_onto_a_debuff_the_player_has_does_not_skip_another_tick() {
    let mut c = fight(&[100]);
    c.apply_player_power(WEAK, 1);
    c.end_turn().unwrap();
    c.apply_player_power(WEAK, 1);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(WEAK), 1, "2 stacks, one tick");
}

#[test]
fn strength_can_go_negative_and_vulnerable_cannot() {
    let mut c = fight(&[100]);
    c.apply_player_power(STRENGTH, -2);
    assert_eq!(c.player().power(STRENGTH), -2);
    c.apply_player_power(STRENGTH, 2);
    assert!(
        c.player().power_instance(STRENGTH).is_none(),
        "exactly 0 removes it"
    );
    c.apply_enemy_power(0, VULNERABLE, 2);
    c.apply_enemy_power(0, VULNERABLE, -5);
    assert!(c.enemies()[0].power_instance(VULNERABLE).is_none());
}
