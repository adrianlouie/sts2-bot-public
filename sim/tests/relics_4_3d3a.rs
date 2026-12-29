//! Behaviour tests of step 4.3d3a: the end-of-combat relics (Black Blood, Chosen Cheese). Expected numbers are
//! read from `relics.json` and worked out by hand from the decompiled relic classes named in each
//! test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn relic_db() -> RelicDb {
    RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap()
}

/// What a relic's var is in the data, e.g. `("KUNAI", "Cards")`.
fn var(relic: &str, name: &str) -> i32 {
    relic_db().var(relic, name).unwrap() as i32
}

/// A fight of `deck` holding `relics`, against enemies of the given HP, with turn 1 begun.
fn fight_of(deck: &[(&str, u8)], relics: &[&str], enemy_hp: &[u32]) -> Combat {
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    fight_held(deck, held, enemy_hp)
}

/// [`fight_of`] with relics that carry state from earlier fights.
fn fight_held(deck: &[(&str, u8)], held: Vec<RelicInstance>, enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(deck);
    setup.player_hp = 80;
    setup.enemies = enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect();
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held)
        .unwrap();
    c.start_turn();
    c
}

/// Plays a Strike on the first enemy, which must die to it.
fn win(c: &mut Combat) {
    let card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(card);
    let last = c.pile(PileKind::Hand).len() - 1;
    c.play(last, Some(0)).unwrap();
    assert_eq!(c.state(), FightState::Won);
}

const DECK: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];

#[test]
fn black_blood_heals_after_a_win() {
    let mut c = fight_of(&DECK, &["BLACK_BLOOD"], &[6]);
    c.player_mut().hp = 50;
    win(&mut c);
    assert_eq!(c.player().hp, 50 + var("BLACK_BLOOD", "Heal") as u32);
}

#[test]
fn black_blood_does_not_heal_on_a_loss() {
    let mut c = fight_of(&DECK, &["BLACK_BLOOD"], &[100]);
    c.player_mut().block = 0;
    c.lose_hp(1000);
    assert_eq!(c.state(), FightState::Lost);
    assert_eq!(c.player().hp, 0);
}

#[test]
fn black_blood_heal_stops_at_max_hp() {
    let mut c = fight_of(&DECK, &["BLACK_BLOOD"], &[6]);
    c.player_mut().hp = 75;
    win(&mut c);
    assert_eq!(c.player().hp, 80);
}

#[test]
fn black_blood_and_burning_blood_both_heal() {
    let mut c = fight_of(&DECK, &["BURNING_BLOOD", "BLACK_BLOOD"], &[6]);
    c.player_mut().hp = 30;
    win(&mut c);
    let heal = var("BURNING_BLOOD", "Heal") + var("BLACK_BLOOD", "Heal");
    assert_eq!(c.player().hp, 30 + heal as u32);
}

#[test]
fn chosen_cheese_raises_max_hp_and_hp_after_a_win() {
    let mut c = fight_of(&DECK, &["CHOSEN_CHEESE"], &[6]);
    c.player_mut().hp = 50;
    win(&mut c);
    let gain = var("CHOSEN_CHEESE", "MaxHp") as u32;
    assert_eq!(c.player().max_hp, 80 + gain);
    assert_eq!(c.player().hp, 50 + gain);
}

#[test]
fn chosen_cheese_does_nothing_on_a_loss() {
    let mut c = fight_of(&DECK, &["CHOSEN_CHEESE"], &[100]);
    c.player_mut().block = 0;
    c.lose_hp(1000);
    assert_eq!(c.state(), FightState::Lost);
    assert_eq!(c.player().max_hp, 80);
}

#[test]
fn chosen_cheese_runs_before_black_blood_so_its_heal_is_not_capped_early() {
    // Cheese raises max HP first, so Black Blood's heal has the room the new max HP gives.
    let mut c = fight_of(&DECK, &["BLACK_BLOOD", "CHOSEN_CHEESE"], &[6]);
    c.player_mut().hp = 75;
    win(&mut c);
    let gain = var("CHOSEN_CHEESE", "MaxHp") as u32;
    assert_eq!(c.player().max_hp, 80 + gain);
    assert_eq!(c.player().hp, 80 + gain);
}

#[test]
fn chosen_cheese_gains_once_however_often_the_fight_is_settled() {
    let mut c = fight_of(&DECK, &["CHOSEN_CHEESE"], &[1]);
    c.enemies_mut()[0].hp = 0;
    c.lose_hp(0);
    c.lose_hp(0);
    assert_eq!(c.player().max_hp, 80 + var("CHOSEN_CHEESE", "MaxHp") as u32);
}
