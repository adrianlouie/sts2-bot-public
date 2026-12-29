//! Behaviour tests of step 4.3d3b: the combat start and max energy relics. Expected numbers are
//! read from `relics.json` and worked out by hand from the decompiled relic classes named in each
//! test (`MegaCrit.Sts2.Core.Models.Relics`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, Cost};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

const STRENGTH: &str = "STRENGTH_POWER";
const BLUR: &str = "BLUR_POWER";

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn relic_db() -> RelicDb {
    RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap()
}

/// What a relic's var is in the data, e.g. `("EMBER_TEA", "Combats")`.
fn var(relic: &str, name: &str) -> i32 {
    relic_db().var(relic, name).unwrap() as i32
}

/// A fight of `deck` for a player of `hp` against enemies of the given HP, holding `held`, with
/// turn 1 not yet begun.
fn build(deck: &[(&str, u8)], held: Vec<RelicInstance>, enemy_hp: &[u32], hp: u32) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(deck);
    setup.player_hp = hp;
    setup.enemies = enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect();
    Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held)
        .unwrap()
}

fn fresh(relics: &[&str]) -> Vec<RelicInstance> {
    relics.iter().map(|id| RelicInstance::new(id)).collect()
}

/// A fight of the ten-Strike deck holding `relics`, with turn 1 begun.
fn fight_of(relics: &[&str]) -> Combat {
    fight_held(fresh(relics))
}

/// [`fight_of`] with relics that carry state from earlier fights.
fn fight_held(held: Vec<RelicInstance>) -> Combat {
    let mut c = build(&DECK, held, &[1000], 80);
    c.start_turn();
    c
}

const DECK: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];

/// How many cards of this id are in the hand and the draw pile.
fn count_in_hand_and_draw(c: &Combat, id: &str) -> usize {
    [PileKind::Hand, PileKind::Draw]
        .iter()
        .flat_map(|k| c.pile_ids(*k))
        .filter(|i| *i == id)
        .count()
}

/// Plays a Strike on the first enemy, which must die to it.
fn win(c: &mut Combat) {
    let card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(card);
    let last = c.pile(PileKind::Hand).len() - 1;
    c.play(last, Some(0)).unwrap();
    assert_eq!(c.state(), FightState::Won);
}

#[test]
fn fake_anchor_gives_unpowered_block_before_turn_one() {
    // `FakeAnchor.BeforeCombatStart`: `BlockVar(4m, ValueProp.Unpowered)`.
    let c = fight_of(&["FAKE_ANCHOR"]);
    assert_eq!(c.block(), var("FAKE_ANCHOR", "Block") as u32);
}

#[test]
fn sword_of_jade_gives_strength_on_room_entry() {
    let c = fight_of(&["SWORD_OF_JADE"]);
    assert_eq!(
        c.player().power(STRENGTH),
        var("SWORD_OF_JADE", "StrengthPower")
    );
}

#[test]
fn ember_tea_gives_strength_until_its_combats_run_out() {
    let strength = var("EMBER_TEA", "StrengthPower");
    let combats = var("EMBER_TEA", "Combats");

    let c = fight_of(&["EMBER_TEA"]);
    assert_eq!(c.player().power(STRENGTH), strength);
    assert_eq!(c.relics()[0].counter, 1);
    assert!(!c.relics()[0].used_up);

    // The last fight it works in uses it up.
    let mut last = RelicInstance::new("EMBER_TEA");
    last.counter = combats - 1;
    let c = fight_held(vec![last]);
    assert_eq!(c.player().power(STRENGTH), strength);
    assert!(c.relics()[0].used_up);

    // A used-up tea does nothing.
    let mut spent = RelicInstance::new("EMBER_TEA");
    spent.counter = combats;
    spent.used_up = true;
    let c = fight_held(vec![spent]);
    assert_eq!(c.player().power(STRENGTH), 0);
}

#[test]
fn royal_poison_hurts_the_player_through_block_on_turn_one_only() {
    // `RoyalPoison.AfterPlayerTurnStart`: `DamageVar(4m, Unblockable | Unpowered)`, turn 1 only.
    // Fake Anchor's block comes first and is left alone.
    let mut c = fight_of(&["FAKE_ANCHOR", "ROYAL_POISON"]);
    assert_eq!(c.player().hp, 80 - var("ROYAL_POISON", "Damage") as u32);
    assert_eq!(c.block(), var("FAKE_ANCHOR", "Block") as u32);
    let hp = c.player().hp;
    c.end_turn().unwrap();
    assert_eq!(c.turn(), 2);
    assert_eq!(c.player().hp, hp);
}

#[test]
fn royal_poison_can_lose_the_fight() {
    let mut c = build(&DECK, fresh(&["ROYAL_POISON"]), &[1000], 4);
    c.start_turn();
    assert_eq!(c.state(), FightState::Lost);
}

#[test]
fn fake_blood_vial_heals_on_turn_one_only() {
    let mut c = build(&DECK, fresh(&["FAKE_BLOOD_VIAL"]), &[1000], 80);
    c.player_mut().hp = 50;
    c.start_turn();
    assert_eq!(c.player().hp, 50 + var("FAKE_BLOOD_VIAL", "Heal") as u32);
    let hp = c.player().hp;
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, hp);
}

#[test]
fn tea_of_discourtesy_shuffles_dazed_once() {
    let count = var("TEA_OF_DISCOURTESY", "DazedCount") as usize;
    let c = fight_of(&["TEA_OF_DISCOURTESY"]);
    assert_eq!(count_in_hand_and_draw(&c, "DAZED"), count);
    assert_eq!(
        c.pile(PileKind::Hand).len() + c.pile(PileKind::Draw).len(),
        DECK.len() + count
    );
    assert!(c.relics()[0].used_up);

    // The next fight, with the relic as the last one left it, adds none.
    let c = fight_held(c.relics().to_vec());
    assert_eq!(count_in_hand_and_draw(&c, "DAZED"), 0);
}

#[test]
fn dazed_lands_at_the_seeded_shuffle_position() {
    // `CardPilePosition.Random` is `Rng.Shuffle.NextInt(count + 1)` per card (`CardPileCmd:510`).
    // The hand is drawn off the top, so hand then draw pile is the pile's order.
    let mut c = build(&DECK, fresh(&["TEA_OF_DISCOURTESY"]), &[1000], 80);
    let mut rng = c.shuffle_rng().clone();
    let mut expected = vec![false; DECK.len()];
    for _ in 0..var("TEA_OF_DISCOURTESY", "DazedCount") {
        let at = rng.next_int(expected.len() as i32 + 1) as usize;
        expected.insert(at, true);
    }
    c.start_turn();
    let actual: Vec<bool> = [PileKind::Hand, PileKind::Draw]
        .iter()
        .flat_map(|k| c.pile_ids(*k))
        .map(|id| id == "DAZED")
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn bone_tea_upgrades_the_first_hand_once() {
    let c = fight_of(&["BONE_TEA"]);
    assert!(
        c.pile(PileKind::Hand)
            .cards()
            .iter()
            .all(|k| k.upgrade == 1)
    );
    assert!(
        c.pile(PileKind::Draw)
            .cards()
            .iter()
            .all(|k| k.upgrade == 0)
    );
    assert!(c.relics()[0].used_up);

    let c = fight_held(c.relics().to_vec());
    assert!(
        c.pile(PileKind::Hand)
            .cards()
            .iter()
            .all(|k| k.upgrade == 0)
    );
}

#[test]
fn very_hot_cocoa_gives_energy_on_turn_one_only() {
    let mut c = fight_of(&["VERY_HOT_COCOA"]);
    assert_eq!(c.energy(), 3 + var("VERY_HOT_COCOA", "Energy") as u32);
    c.end_turn().unwrap();
    assert_eq!(c.energy(), 3);
}

#[test]
fn diamond_diadem_gives_block_and_blur_that_keeps_it_into_turn_two() {
    let mut c = fight_of(&["DIAMOND_DIADEM"]);
    let block = var("DIAMOND_DIADEM", "Block") as u32;
    assert_eq!(c.block(), block);
    assert_eq!(c.player().power(BLUR), 1);
    c.end_turn().unwrap();
    // Blur kept the block through the turn change and wore off at turn 2's start.
    assert_eq!(c.block(), block);
    assert_eq!(c.player().power(BLUR), 0);
}

#[test]
fn fake_venerable_tea_set_gives_energy_once_after_a_rest_site() {
    let mut set = RelicInstance::new("FAKE_VENERABLE_TEA_SET");
    set.flag = true;
    let mut c = fight_held(vec![set]);
    assert_eq!(
        c.energy(),
        3 + var("FAKE_VENERABLE_TEA_SET", "Energy") as u32
    );
    assert!(!c.relics()[0].flag);
    c.end_turn().unwrap();
    assert_eq!(c.energy(), 3);

    // With no rest site before the fight it gives nothing.
    assert_eq!(fight_of(&["FAKE_VENERABLE_TEA_SET"]).energy(), 3);
}

#[test]
fn fur_coat_sets_enemies_to_one_hp_in_a_marked_room_only() {
    let marked = build(&DECK, fresh(&["FUR_COAT"]), &[30, 40], 80).with_marked_room(true);
    let mut marked = marked;
    marked.start_turn();
    assert!(marked.enemies().iter().all(|e| e.hp == 1));

    let mut plain = build(&DECK, fresh(&["FUR_COAT"]), &[30, 40], 80);
    plain.start_turn();
    assert_eq!(plain.enemies()[0].hp, 30);
    assert_eq!(plain.enemies()[1].hp, 40);
}

#[test]
fn philosophers_stone_gives_energy_and_enemy_strength() {
    let mut c = build(&DECK, fresh(&["PHILOSOPHERS_STONE"]), &[30, 40], 80);
    c.start_turn();
    assert_eq!(c.energy(), 3 + var("PHILOSOPHERS_STONE", "Energy") as u32);
    let strength = var("PHILOSOPHERS_STONE", "StrengthPower");
    assert!(c.enemies().iter().all(|e| e.power(STRENGTH) == strength));
    assert_eq!(c.player().power(STRENGTH), 0);
}

#[test]
fn blessed_antler_adds_dazed_before_the_first_draw() {
    let cards = var("BLESSED_ANTLER", "Cards") as usize;
    let c = fight_of(&["BLESSED_ANTLER"]);
    assert_eq!(c.energy(), 3 + var("BLESSED_ANTLER", "Energy") as u32);
    assert_eq!(count_in_hand_and_draw(&c, "DAZED"), cards);
    assert_eq!(
        c.pile(PileKind::Hand).len() + c.pile(PileKind::Draw).len(),
        DECK.len() + cards
    );
}

#[test]
fn max_energy_relics_add_one_each() {
    for relic in [
        "BLOOD_SOAKED_ROSE",
        "ECTOPLASM",
        "PRISMATIC_GEM",
        "SPIKED_GAUNTLETS",
    ] {
        let mut c = fight_of(&[relic]);
        let energy = var(relic, "Energy") as u32;
        assert_eq!(c.energy(), 3 + energy, "{relic} on turn 1");
        c.end_turn().unwrap();
        assert_eq!(c.energy(), 3 + energy, "{relic} on turn 2");
    }
}

#[test]
fn pumpkin_candle_burns_one_charge_per_won_fight() {
    let mut candle = RelicInstance::new("PUMPKIN_CANDLE");
    candle.counter = 5;
    let mut c = build(&DECK, vec![candle], &[6], 80);
    c.start_turn();
    assert_eq!(c.energy(), 3 + var("PUMPKIN_CANDLE", "Energy") as u32);
    win(&mut c);
    assert_eq!(c.relics()[0].counter, 4);

    // With no charges left it gives nothing, and the count stays at 0.
    let mut c = build(&DECK, fresh(&["PUMPKIN_CANDLE"]), &[6], 80);
    c.start_turn();
    assert_eq!(c.energy(), 3);
    win(&mut c);
    assert_eq!(c.relics()[0].counter, 0);
}

#[test]
fn paels_flesh_adds_energy_from_turn_three() {
    let mut c = fight_of(&["PAELS_FLESH"]);
    assert_eq!(c.energy(), 3);
    c.end_turn().unwrap();
    assert_eq!(c.energy(), 3);
    c.end_turn().unwrap();
    assert_eq!(c.turn(), 3);
    assert_eq!(c.energy(), 3 + var("PAELS_FLESH", "Energy") as u32);
}

#[test]
fn spiked_gauntlets_make_powers_cost_one_more() {
    let mut c = fight_of(&["SPIKED_GAUNTLETS"]);
    let inflame = c.make_card("INFLAME", 0).unwrap();
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    assert_eq!(c.cost(&inflame), Cost::Energy(2));
    assert_eq!(c.cost(&strike), Cost::Energy(1));

    let c = fight_of(&[]);
    assert_eq!(c.cost(&inflame), Cost::Energy(1));
}

#[test]
fn seal_of_gold_trades_gold_for_energy_each_turn() {
    let price = var("SEAL_OF_GOLD", "Gold") as u32;
    let energy = var("SEAL_OF_GOLD", "Energy") as u32;
    // Gold for two payments and part of a third.
    let gold = price * 2 + price - 1;
    let mut c = build(&DECK, fresh(&["SEAL_OF_GOLD"]), &[1000], 80).with_gold(gold);
    c.start_turn();
    assert_eq!((c.energy(), c.gold()), (3 + energy, gold - price));
    c.end_turn().unwrap();
    assert_eq!((c.energy(), c.gold()), (3 + energy, gold - 2 * price));
    c.end_turn().unwrap();
    assert_eq!((c.energy(), c.gold()), (3, gold - 2 * price));
}
