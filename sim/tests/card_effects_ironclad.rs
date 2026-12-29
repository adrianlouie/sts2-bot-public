//! Acceptance test of step 4.2: every Ironclad card either simulates or is listed as
//! unimplemented, and the effect file agrees with the extracted card data.
//!
//! The unimplemented list is pinned here, so it can only shrink on purpose: implementing a card
//! means deleting its line below, and a patch that drops a card from the data fails the
//! agreement test instead of going unnoticed.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, TargetType};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState, PlayError, PlayOutcome};
use sts2_sim::effect::{EffectDb, EffectStatus};
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::{CombatRngs, Rng};

const POOL: &str = "IRONCLAD_CARD_POOL";

/// Ironclad cards the sim cannot play yet, each with its reason in `sim/effects/ironclad.toml`.
/// None since step 4.3a; a card a patch adds without a program shows up here.
const UNIMPLEMENTED: &[&str] = &[];

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn load() -> (CardDb, EffectDb) {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).expect("cards.json");
    let effects =
        EffectDb::load(&root().join("effects/ironclad.toml"), &cards).expect("ironclad.toml");
    (cards, effects)
}

fn ironclad_ids(cards: &CardDb) -> Vec<String> {
    (0..cards.len() as u32)
        .map(|i| cards.def(i))
        .filter(|d| d.pool == POOL)
        .map(|d| d.id.clone())
        .collect()
}

#[test]
fn every_ironclad_card_simulates_or_is_listed_unimplemented() {
    let (cards, effects) = load();
    let ids = ironclad_ids(&cards);
    assert_eq!(ids.len(), 90, "the Ironclad pool of v0.111.1");
    let mut unimplemented = BTreeSet::new();
    for id in &ids {
        match effects.status(cards.idx(id).unwrap()) {
            EffectStatus::Simulated => {}
            EffectStatus::Unimplemented(reason) => {
                assert!(!reason.is_empty(), "{id} has an empty reason");
                println!("unimplemented: {id}: {reason}");
                unimplemented.insert(id.clone());
            }
        }
    }
    let pinned: BTreeSet<String> = UNIMPLEMENTED.iter().map(|s| s.to_string()).collect();
    assert_eq!(unimplemented, pinned, "the unimplemented list changed");
}

#[test]
fn effect_file_agrees_with_card_data() {
    // Loading validates every id, every named var at both upgrade levels and the version tag.
    let (cards, effects) = load();
    assert_eq!(effects.verified_against(), cards.game_version());
}

/// A fight with `enemy_hp` for each enemy, ten Strikes in the deck (five in the opening hand),
/// plenty of energy and the card under test added to the end of the hand.
fn fixture(id: &str, upgrade: u8, enemy_hp: &[u32]) -> (Combat, usize) {
    let (cards, effects) = load();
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
        .with_powers(Arc::new(
            PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap(),
        ))
        .unwrap();
    c.start_turn();
    c.set_energy(10);
    let card = c.make_card(id, upgrade).unwrap();
    c.add_to_hand(card);
    let index = c.pile(Hand).len() - 1;
    (c, index)
}

fn target_for(c: &Combat, index: usize) -> Option<usize> {
    let card = c.pile(Hand).cards()[index];
    (c.db().def(card.def).target == TargetType::AnyEnemy).then_some(0)
}

/// Plays the card under test against the usual target and returns the fight afterwards.
fn play(id: &str, upgrade: u8, enemy_hp: &[u32]) -> Combat {
    let (mut c, index) = fixture(id, upgrade, enemy_hp);
    let target = target_for(&c, index);
    assert_eq!(
        c.play(index, target),
        Ok(PlayOutcome::Done),
        "{id}+{upgrade}"
    );
    c
}

fn hp(c: &Combat) -> Vec<u32> {
    c.enemies().iter().map(|e| e.hp).collect()
}

#[test]
fn every_simulated_ironclad_card_plays_at_both_upgrade_levels() {
    let (cards, effects) = load();
    for id in ironclad_ids(&cards) {
        let idx = cards.idx(&id).unwrap();
        if effects.status(idx) != EffectStatus::Simulated {
            continue;
        }
        for upgrade in 0..=cards.def(idx).upgraded.is_some() as u8 {
            let (mut c, index) = fixture(&id, upgrade, &[100, 100]);
            let cost = match cards.def(idx).stats(upgrade).cost {
                sts2_sim::card::Cost::Energy(n) => n,
                sts2_sim::card::Cost::X => 10,
                sts2_sim::card::Cost::None => 0,
            };
            // Midnight costs 12 of the 10 the fixture gives.
            c.set_energy(cost.max(10));
            let target = target_for(&c, index);
            let mut outcome = c
                .play(index, target)
                .unwrap_or_else(|e| panic!("{id}+{upgrade}: {e}"));
            while let PlayOutcome::NeedsChoice(choice) = outcome {
                outcome = c
                    .choose(&[choice.options[0]])
                    .unwrap_or_else(|e| panic!("{id}+{upgrade} choose: {e}"));
            }
            assert!(
                c.energy() + cost >= cost.max(10),
                "{id}+{upgrade} spent more than its cost"
            );
            assert!(c.pile(Play).is_empty(), "{id}+{upgrade} left the play pile");
            let in_piles = [Hand, Draw, Discard, Exhaust]
                .iter()
                .flat_map(|k| c.pile(*k).cards())
                .any(|x| x.uid == 10 && x.def == idx);
            let is_power = c.db().def(idx).card_type == sts2_sim::card::CardType::Power;
            assert_eq!(
                in_piles, !is_power,
                "{id}+{upgrade}: powers leave combat, others do not"
            );
        }
    }
}

#[test]
fn every_power_an_effect_applies_exists_in_the_power_data() {
    let (_, effects) = load();
    let text = std::fs::read_to_string(root().join("../data/v0.111.1/powers.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let known: BTreeSet<&str> = json["powers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    for power in effects.referenced_powers() {
        assert!(known.contains(power.as_str()), "unknown power id {power}");
    }
}

#[test]
fn bash_deals_8_and_applies_2_vulnerable_and_upgraded_10_and_3() {
    let c = play("BASH", 0, &[100, 100]);
    assert_eq!(hp(&c), [92, 100]);
    assert_eq!(c.enemies()[0].power("VULNERABLE_POWER"), 2);
    assert_eq!(c.enemies()[1].power("VULNERABLE_POWER"), 0);
    assert_eq!(c.energy(), 8, "Bash costs 2 of 10");
    assert_eq!(c.pile_ids(Discard), ["BASH"]);
    let c = play("BASH", 1, &[100, 100]);
    assert_eq!(hp(&c), [90, 100]);
    assert_eq!(c.enemies()[0].power("VULNERABLE_POWER"), 3);
}

#[test]
fn block_is_spent_before_hp_when_an_attack_lands() {
    let (mut c, index) = fixture("STRIKE_IRONCLAD", 0, &[100]);
    c.enemies_mut()[0].gain_block(4);
    c.play(index, Some(0)).unwrap();
    assert_eq!((c.enemies()[0].hp, c.enemies()[0].block), (98, 0));
}

#[test]
fn defend_gains_5_block_and_8_upgraded() {
    assert_eq!(play("DEFEND_IRONCLAD", 0, &[100]).block(), 5);
    assert_eq!(play("DEFEND_IRONCLAD", 1, &[100]).block(), 8);
}

#[test]
fn pommel_strike_deals_9_and_draws_1_and_upgraded_10_and_2() {
    let (mut c, index) = fixture("POMMEL_STRIKE", 0, &[100]);
    let before = c.pile(Hand).len();
    c.play(index, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 91);
    assert_eq!(c.pile(Hand).len(), before - 1 + 1);
    let (mut c, index) = fixture("POMMEL_STRIKE", 1, &[100]);
    c.play(index, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 90);
    assert_eq!(c.pile(Hand).len(), 6 - 1 + 2);
}

#[test]
fn twin_strike_hits_twice() {
    assert_eq!(hp(&play("TWIN_STRIKE", 0, &[100])), [90]);
    assert_eq!(hp(&play("TWIN_STRIKE", 1, &[100])), [86]);
}

#[test]
fn an_attack_stops_when_its_target_is_dead_and_the_fight_is_won() {
    let c = play("TWIN_STRIKE", 0, &[5]);
    assert_eq!(hp(&c), [0]);
    assert_eq!(c.state(), FightState::Won);
}

#[test]
fn thunderclap_hits_and_weakens_every_living_enemy_only() {
    let c = play("THUNDERCLAP", 0, &[100, 100]);
    assert_eq!(hp(&c), [96, 96]);
    assert!(c.enemies().iter().all(|e| e.power("VULNERABLE_POWER") == 1));
    let (mut c, index) = fixture("THUNDERCLAP", 0, &[100, 100]);
    c.enemies_mut()[1].hp = 0;
    c.play(index, None).unwrap();
    assert_eq!(hp(&c), [96, 0]);
    assert_eq!(
        c.enemies()[1].power("VULNERABLE_POWER"),
        0,
        "the dead get no powers"
    );
}

#[test]
fn bloodletting_loses_3_hp_through_block_and_gains_2_energy() {
    let (mut c, index) = fixture("BLOODLETTING", 0, &[100]);
    c.gain_block(10);
    c.set_energy(3);
    c.play(index, None).unwrap();
    assert_eq!((c.player().hp, c.block()), (77, 10));
    assert_eq!(c.energy(), 5);
}

#[test]
fn iron_wave_and_blood_wall_do_both_halves() {
    let c = play("IRON_WAVE", 0, &[100]);
    assert_eq!((c.block(), hp(&c)), (5, vec![95]));
    let c = play("BLOOD_WALL", 0, &[100]);
    assert_eq!((c.player().hp, c.block()), (78, 16));
}

#[test]
fn offering_costs_6_hp_gains_2_energy_draws_3_and_exhausts() {
    let (mut c, index) = fixture("OFFERING", 0, &[100]);
    let hand = c.pile(Hand).len();
    c.play(index, None).unwrap();
    assert_eq!(c.player().hp, 74);
    assert_eq!(c.energy(), 12);
    assert_eq!(c.pile(Hand).len(), hand - 1 + 3);
    assert_eq!(c.pile_ids(Exhaust), ["OFFERING"]);
}

#[test]
fn battle_trance_draws_3_and_applies_no_draw() {
    let (mut c, index) = fixture("BATTLE_TRANCE", 0, &[100]);
    let hand = c.pile(Hand).len();
    c.play(index, None).unwrap();
    assert_eq!(c.pile(Hand).len(), hand - 1 + 3);
    assert_eq!(c.player().power("NO_DRAW_POWER"), 1);
}

#[test]
fn not_yet_heals_but_not_above_max_hp() {
    let (mut c, index) = fixture("NOT_YET", 0, &[100]);
    c.player_mut().hp = 60;
    c.play(index, None).unwrap();
    assert_eq!(c.player().hp, 70);
    let (mut c, index) = fixture("NOT_YET", 0, &[100]);
    c.player_mut().hp = 75;
    c.play(index, None).unwrap();
    assert_eq!(c.player().hp, 80);
}

#[test]
fn powers_leave_combat_and_stack_on_the_player() {
    let c = play("INFLAME", 0, &[100]);
    assert_eq!(c.player().power("STRENGTH_POWER"), 2);
    assert!(c.pile_ids(Discard).is_empty() && c.pile_ids(Exhaust).is_empty());
    let (mut c, index) = fixture("INFLAME", 0, &[100]);
    c.play(index, None).unwrap();
    let card = c.make_card("INFLAME", 0).unwrap();
    c.add_to_hand(card);
    let index = c.pile(Hand).len() - 1;
    c.play(index, None).unwrap();
    assert_eq!(c.player().power("STRENGTH_POWER"), 4);
}

#[test]
fn a_card_aimed_at_an_ally_applies_to_the_player_in_a_one_player_fight() {
    let c = play("BLAZE", 0, &[100]);
    assert_eq!(c.player().power("STRENGTH_POWER"), 5);
}

#[test]
fn fight_me_attacks_twice_and_both_sides_gain_strength() {
    let c = play("FIGHT_ME", 0, &[100]);
    assert_eq!(hp(&c), [90]);
    assert_eq!(c.player().power("STRENGTH_POWER"), 3);
    assert_eq!(c.enemies()[0].power("STRENGTH_POWER"), 1);
}

/// `shuffle` of run seed 0 in `rng_vectors.json` (stream seed `3085484133485156116`) gives
/// `NextInt(2)` = 1, 1, 0, 0, ... straight from the game's DLL, so a random attack at two living
/// enemies must pick enemy 1, 1, 0, 0.
#[test]
fn sword_boomerang_picks_random_targets_from_the_targets_stream() {
    let picks_rng = || Rng::from_seed(3_085_484_133_485_156_116);
    let (mut c, index) = fixture("SWORD_BOOMERANG", 0, &[100, 100]);
    c.set_targets_rng(picks_rng());
    c.play(index, None).unwrap();
    assert_eq!(hp(&c), [97, 94], "3 hits of 3: enemy 1, 1, 0");
    let (mut c, index) = fixture("SWORD_BOOMERANG", 1, &[100, 100]);
    c.set_targets_rng(picks_rng());
    c.play(index, None).unwrap();
    assert_eq!(hp(&c), [94, 94], "4 hits of 3: enemy 1, 1, 0, 0");
}

#[test]
fn a_random_attack_skips_enemies_that_died_earlier_in_the_same_attack() {
    let (mut c, index) = fixture("SWORD_BOOMERANG", 0, &[100, 3]);
    c.set_targets_rng(Rng::from_seed(3_085_484_133_485_156_116));
    c.play(index, None).unwrap();
    assert_eq!(
        hp(&c),
        [94, 0],
        "enemy 1 dies on the first hit, the other two land on enemy 0"
    );
}

#[test]
fn a_card_with_no_program_is_refused_without_changing_anything() {
    // Every Ironclad card has a program now, so give the fight an effect file that lacks Stomp's.
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let only_strike = "verified_against = \"v0.111.1\"\n[cards.STRIKE_IRONCLAD]\nsource = \"s\"\n\
                       effects = [{ op = \"damage\", amount = \"Damage\", target = \"chosen\" }]";
    let effects = EffectDb::from_toml_str(only_strike, &cards).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let mut c = Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(&deck),
        CombatRngs::from_run_seed(1),
    )
    .unwrap()
    .with_effects(Arc::new(effects));
    c.start_turn();
    c.set_energy(10);
    let card = c.make_card("STOMP", 0).unwrap();
    c.add_to_hand(card);
    let index = c.pile(Hand).len() - 1;
    assert_eq!(
        c.play(index, None),
        Err(PlayError::Unimplemented("STOMP".to_string()))
    );
    assert_eq!(c.energy(), 10);
    assert!(c.pile_ids(Hand).contains(&"STOMP"));
}

#[test]
fn targets_are_checked_before_anything_is_spent() {
    let (mut c, index) = fixture("STRIKE_IRONCLAD", 0, &[100, 100]);
    assert_eq!(c.play(index, None), Err(PlayError::NeedsTarget));
    assert_eq!(c.play(index, Some(2)), Err(PlayError::InvalidTarget));
    c.enemies_mut()[1].hp = 0;
    assert_eq!(c.play(index, Some(1)), Err(PlayError::InvalidTarget));
    assert_eq!(c.energy(), 10);
    let (mut c, index) = fixture("DEFEND_IRONCLAD", 0, &[100]);
    assert_eq!(c.play(index, Some(0)), Err(PlayError::InvalidTarget));
    assert_eq!(c.energy(), 10);
}
