//! Behaviour tests of step 4.3d4a: the potion belt, using a potion, and the potions and relics
//! that need nothing beyond it. Expected numbers are worked out by hand from the decompiled
//! classes named in each test (`MegaCrit.Sts2.Core.Models.Potions`, `PotionModel`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState, PlayError, ProcureFailure};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::potion::{PotionDb, PotionEffectDb};
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// What a potion's var is in the data, e.g. `("BLOCK_POTION", "Block")`.
fn var(potion: &str, name: &str) -> i32 {
    let db = PotionDb::load(&root().join("../data/v0.111.1/potions.json")).unwrap();
    db.var(potion, name).unwrap() as i32
}

/// A fight of thirty Strikes against enemies of the given HP, with the potions in the belt slots
/// (`None` is an empty slot) and `relics` held, and turn 1 begun.
fn fight(belt: &[Option<&str>], relics: &[&str], enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let potions = PotionDb::load(&root().join("../data/v0.111.1/potions.json")).unwrap();
    let fx = PotionEffectDb::load(&root().join("effects/potions.toml"), &potions).unwrap();
    let relic_db = RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(&[("STRIKE_IRONCLAD", 0); 30]);
    setup.player_hp = 80;
    setup.enemies = enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect();
    let slots = belt.iter().map(|p| p.map(str::to_string)).collect();
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_potions(Arc::new(potions), Arc::new(fx), slots)
        .unwrap()
        .with_relics(Arc::new(relic_db), held)
        .unwrap();
    c.start_turn();
    c
}

// ---- Using a potion (`PotionModel.OnUseWrapper`) ----

#[test]
fn using_block_potion_gains_its_block_and_empties_the_slot() {
    // `BlockPotion.OnUse`; `PotionModel.RemoveBeforeUse` empties the slot first.
    let mut c = fight(&[None, Some("BLOCK_POTION"), None], &[], &[1000]);
    c.use_potion(1, None).unwrap();
    assert_eq!(c.player().block as i32, var("BLOCK_POTION", "Block"));
    assert_eq!(c.belt(), &[None, None, None]);
}

#[test]
fn a_potion_block_ignores_dexterity_because_it_is_unpowered() {
    // `BlockVar(12, ValueProp.Unpowered)`: Dexterity and Frail do not touch it.
    let mut c = fight(&[Some("BLOCK_POTION")], &[], &[1000]);
    c.apply_player_power("DEXTERITY_POWER", 5);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().block as i32, var("BLOCK_POTION", "Block"));
}

#[test]
fn an_empty_slot_or_a_slot_past_the_belt_is_refused() {
    let mut c = fight(&[None, Some("BLOCK_POTION")], &[], &[1000]);
    assert_eq!(c.use_potion(0, None), Err(PlayError::NoPotion));
    assert_eq!(c.use_potion(5, None), Err(PlayError::NoPotion));
    assert_eq!(c.belt()[1].as_deref(), Some("BLOCK_POTION"));
}

#[test]
fn a_potion_cannot_be_used_once_the_fight_is_decided() {
    // `NPotionPopup.RefreshButtons` enables a combat potion only while the fight is in progress.
    let mut c = fight(&[Some("BLOCK_POTION")], &[], &[1]);
    let hand = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.replace_pile(PileKind::Hand, vec![hand]);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.use_potion(0, None), Err(PlayError::NotPlayerTurn));
    assert_eq!(c.belt()[0].as_deref(), Some("BLOCK_POTION"));
}

#[test]
fn a_potion_that_takes_no_target_refuses_one() {
    let mut c = fight(&[Some("BLOCK_POTION")], &[], &[1000]);
    assert_eq!(c.use_potion(0, Some(0)), Err(PlayError::InvalidTarget));
    assert_eq!(c.belt()[0].as_deref(), Some("BLOCK_POTION"));
}

#[test]
fn a_potion_with_no_program_is_refused_and_stays_in_its_slot() {
    // Bone Brew (Necrobinder) waits for step 4.7.
    let mut c = fight(&[Some("BONE_BREW")], &[], &[1000]);
    assert!(matches!(
        c.use_potion(0, None),
        Err(PlayError::Unimplemented(_))
    ));
    assert_eq!(c.belt()[0].as_deref(), Some("BONE_BREW"));
}

#[test]
fn an_automatic_potion_cannot_be_used_by_hand() {
    // `PotionUsage.Automatic` (Fairy in a Bottle): the popup never enables Use.
    let mut c = fight(&[Some("FAIRY_IN_A_BOTTLE")], &[], &[1000]);
    assert_eq!(c.use_potion(0, None), Err(PlayError::NotUsable));
}

#[test]
fn using_a_potion_that_empties_the_hand_runs_the_hand_emptied_hooks() {
    // `PotionModel.OnUseWrapper` ends with `CombatManager.CheckForEmptyHand`, which Unceasing Top
    // listens to (`AfterHandEmptied`): it draws a card when the hand is empty.
    let mut c = fight(&[Some("BLOCK_POTION")], &["UNCEASING_TOP"], &[1000]);
    c.replace_pile(PileKind::Hand, vec![]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 1);
}

#[test]
fn a_potion_leaves_a_hand_that_still_has_cards_alone() {
    let mut c = fight(&[Some("BLOCK_POTION")], &["UNCEASING_TOP"], &[1000]);
    let before = c.pile(PileKind::Hand).len();
    c.use_potion(0, None).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), before);
}

#[test]
fn a_belt_with_an_unknown_potion_fails_when_the_fight_is_built() {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let potions = PotionDb::load(&root().join("../data/v0.111.1/potions.json")).unwrap();
    let fx = PotionEffectDb::load(&root().join("effects/potions.toml"), &potions).unwrap();
    let setup = CombatSetup::with_dummy_enemy(&[("STRIKE_IRONCLAD", 0); 10]);
    let built = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_potions(
            Arc::new(potions),
            Arc::new(fx),
            vec![Some("NOT_A_POTION".to_string())],
        );
    assert!(built.is_err());
}

fn strength(c: &Combat) -> i32 {
    c.player().power("STRENGTH_POWER")
}

fn dexterity(c: &Combat) -> i32 {
    c.player().power("DEXTERITY_POWER")
}

fn enemy_hp(c: &Combat, i: usize) -> u32 {
    c.enemies()[i].hp
}

// ---- Potions that act on the player ----

#[test]
fn blood_potion_heals_a_fifth_of_max_hp_and_truncates() {
    // `BloodPotion.OnUse`: `Heal(MaxHp * 20 / 100)`; the game truncates the new HP
    // (`Creature.SetCurrentHpInternal`), so 77 max HP heals 15.
    let mut c = fight(&[Some("BLOOD_POTION")], &[], &[1000]);
    c.player_mut().max_hp = 77;
    c.player_mut().hp = 10;
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().hp, 25);
}

#[test]
fn blood_potion_does_not_heal_past_max_hp() {
    let mut c = fight(&[Some("BLOOD_POTION")], &[], &[1000]);
    c.player_mut().hp = 75;
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().hp, c.player().max_hp);
}

#[test]
fn cure_all_gives_energy_and_draws_cards() {
    let mut c = fight(&[Some("CURE_ALL")], &[], &[1000]);
    let (energy, hand) = (c.energy(), c.pile(PileKind::Hand).len());
    c.use_potion(0, None).unwrap();
    assert_eq!(c.energy(), energy + var("CURE_ALL", "Energy") as u32);
    assert_eq!(
        c.pile(PileKind::Hand).len(),
        hand + var("CURE_ALL", "Cards") as usize
    );
}

#[test]
fn energy_potion_gives_two_energy() {
    let mut c = fight(&[Some("ENERGY_POTION")], &[], &[1000]);
    let energy = c.energy();
    c.use_potion(0, None).unwrap();
    assert_eq!(c.energy(), energy + 2);
}

#[test]
fn swift_potion_draws_three_cards() {
    let mut c = fight(&[Some("SWIFT_POTION")], &[], &[1000]);
    let hand = c.pile(PileKind::Hand).len();
    c.use_potion(0, None).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), hand + 3);
}

#[test]
fn strength_dexterity_and_fysh_oil_apply_their_vars() {
    let mut c = fight(
        &[
            Some("STRENGTH_POTION"),
            Some("DEXTERITY_POTION"),
            Some("FYSH_OIL"),
        ],
        &[],
        &[1000],
    );
    c.use_potion(0, None).unwrap();
    assert_eq!((strength(&c), dexterity(&c)), (2, 0));
    c.use_potion(1, None).unwrap();
    assert_eq!((strength(&c), dexterity(&c)), (2, 2));
    c.use_potion(2, None).unwrap();
    assert_eq!((strength(&c), dexterity(&c)), (3, 3));
}

#[test]
fn heart_of_iron_gives_seven_plating() {
    let mut c = fight(&[Some("HEART_OF_IRON")], &[], &[1000]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().power("PLATING_POWER"), 7);
}

#[test]
fn fortifier_triples_the_block_the_player_has() {
    // `Fortifier.OnUse`: `GainBlock(target, target.Block * 2, Unpowered)`.
    let mut c = fight(&[Some("FORTIFIER"), Some("FORTIFIER")], &[], &[1000]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().block, 0);
    c.player_mut().block = 10;
    c.use_potion(1, None).unwrap();
    assert_eq!(c.player().block, 30);
}

#[test]
fn fruit_juice_raises_max_hp_and_hp_together() {
    let mut c = fight(&[Some("FRUIT_JUICE")], &[], &[1000]);
    c.player_mut().hp = 40;
    c.use_potion(0, None).unwrap();
    assert_eq!((c.player().max_hp, c.player().hp), (85, 45));
}

#[test]
fn blessing_of_the_forge_upgrades_every_card_in_hand() {
    let mut c = fight(&[Some("BLESSING_OF_THE_FORGE")], &[], &[1000]);
    c.use_potion(0, None).unwrap();
    assert!(
        c.pile(PileKind::Hand)
            .cards()
            .iter()
            .all(|k| k.upgrade == 1)
    );
}

#[test]
fn flex_potion_gives_strength_for_this_turn_only() {
    // `FlexPotionPower` is `TemporaryStrengthPower`: Strength now, removed at the end of the turn.
    let mut c = fight(&[Some("FLEX_POTION")], &[], &[1000]);
    c.use_potion(0, None).unwrap();
    assert_eq!(strength(&c), var("FLEX_POTION", "StrengthPower"));
    c.end_turn().unwrap();
    assert_eq!(strength(&c), 0);
    assert_eq!(c.player().power("FLEX_POTION_POWER"), 0);
}

#[test]
fn speed_potion_gives_dexterity_for_this_turn_only() {
    // `SpeedPotionPower` is `TemporaryDexterityPower`.
    let mut c = fight(&[Some("SPEED_POTION")], &[], &[1000]);
    c.use_potion(0, None).unwrap();
    assert_eq!(dexterity(&c), var("SPEED_POTION", "DexterityPower"));
    c.end_turn().unwrap();
    assert_eq!(dexterity(&c), 0);
}

// ---- Potions that act on enemies ----

#[test]
fn fire_potion_deals_its_damage_whatever_strength_and_vulnerable_say() {
    // `DamageVar(20, Unpowered)`: not a powered attack, so Strength and Vulnerable skip it.
    let mut c = fight(&[Some("FIRE_POTION")], &[], &[1000]);
    c.apply_player_power("STRENGTH_POWER", 5);
    c.apply_enemy_power(0, "VULNERABLE_POWER", 2);
    c.use_potion(0, Some(0)).unwrap();
    assert_eq!(enemy_hp(&c, 0), 1000 - var("FIRE_POTION", "Damage") as u32);
}

#[test]
fn fire_potion_needs_a_living_target() {
    let mut c = fight(&[Some("FIRE_POTION")], &[], &[1000, 1]);
    assert_eq!(c.use_potion(0, None), Err(PlayError::NeedsTarget));
    assert_eq!(c.use_potion(0, Some(9)), Err(PlayError::InvalidTarget));
    c.enemies_mut()[1].hp = 0;
    assert_eq!(c.use_potion(0, Some(1)), Err(PlayError::InvalidTarget));
    assert_eq!(c.belt()[0].as_deref(), Some("FIRE_POTION"));
}

#[test]
fn a_potion_that_kills_the_last_enemy_wins_the_fight() {
    let mut c = fight(&[Some("POTION_SHAPED_ROCK")], &[], &[15]);
    c.use_potion(0, Some(0)).unwrap();
    assert_eq!(c.state(), FightState::Won);
}

#[test]
fn explosive_ampoule_hits_every_living_enemy_once() {
    let mut c = fight(&[Some("EXPLOSIVE_AMPOULE")], &[], &[1000, 500, 100]);
    c.enemies_mut()[2].hp = 0;
    c.use_potion(0, None).unwrap();
    assert_eq!(enemy_hp(&c, 0), 990);
    assert_eq!(enemy_hp(&c, 1), 490);
    assert_eq!(enemy_hp(&c, 2), 0);
}

#[test]
fn vulnerable_and_weak_potions_hit_only_the_chosen_enemy() {
    let mut c = fight(
        &[Some("VULNERABLE_POTION"), Some("WEAK_POTION")],
        &[],
        &[1000, 1000],
    );
    c.use_potion(0, Some(1)).unwrap();
    c.use_potion(1, Some(1)).unwrap();
    assert_eq!(c.enemies()[1].power("VULNERABLE_POWER"), 3);
    assert_eq!(c.enemies()[1].power("WEAK_POWER"), 3);
    assert_eq!(c.enemies()[0].power("VULNERABLE_POWER"), 0);
}

#[test]
fn potion_of_binding_weakens_and_exposes_every_enemy() {
    let mut c = fight(&[Some("POTION_OF_BINDING")], &[], &[1000, 1000]);
    c.use_potion(0, None).unwrap();
    for e in c.enemies() {
        assert_eq!((e.power("WEAK_POWER"), e.power("VULNERABLE_POWER")), (1, 1));
    }
}

#[test]
fn shackling_potion_takes_strength_from_every_enemy_until_its_turn_ends() {
    // `ShacklingPotionPower` is negative `TemporaryStrengthPower`; it wears off at the end of the
    // enemies' side turn.
    let mut c = fight(&[Some("SHACKLING_POTION")], &[], &[1000, 1000]);
    c.use_potion(0, None).unwrap();
    for e in c.enemies() {
        assert_eq!(e.power("STRENGTH_POWER"), -7);
    }
    c.end_turn().unwrap();
    for e in c.enemies() {
        assert_eq!(e.power("STRENGTH_POWER"), 0);
    }
}

// ---- The belt relics: Belt Buckle, Reptile Trinket, Petrified Toad, Sozu ----

fn dex_of_buckle() -> i32 {
    RelicDb::load(&root().join("../data/v0.111.1/relics.json"))
        .unwrap()
        .var("BELT_BUCKLE", "DexterityPower")
        .unwrap() as i32
}

#[test]
fn sozu_stops_every_potion_and_gives_one_energy() {
    // `Sozu.ShouldProcurePotion` is false for its owner; `ModifyMaxEnergy` adds `Energy`.
    let mut c = fight(&[None, None, None], &["SOZU"], &[1000]);
    assert_eq!(
        c.try_to_procure("BLOCK_POTION"),
        Err(ProcureFailure::NotAllowed)
    );
    assert_eq!(c.belt(), &[None, None, None]);
    assert_eq!(c.energy(), 4);
}

#[test]
fn a_full_belt_loses_the_new_potion() {
    let mut c = fight(&[Some("BLOCK_POTION"), Some("BLOCK_POTION")], &[], &[1000]);
    assert_eq!(
        c.try_to_procure("FIRE_POTION"),
        Err(ProcureFailure::TooFull)
    );
    assert_eq!(c.belt()[0].as_deref(), Some("BLOCK_POTION"));
}

#[test]
fn a_potion_goes_into_the_first_empty_slot() {
    let mut c = fight(&[Some("BLOCK_POTION"), None, None], &[], &[1000]);
    assert_eq!(c.try_to_procure("FIRE_POTION"), Ok(1));
    assert_eq!(c.belt()[1].as_deref(), Some("FIRE_POTION"));
}

#[test]
fn petrified_toad_procures_a_potion_shaped_rock_at_the_start_of_the_fight() {
    let c = fight(
        &[Some("BLOCK_POTION"), None, None],
        &["PETRIFIED_TOAD"],
        &[1000],
    );
    assert_eq!(c.belt()[1].as_deref(), Some("POTION_SHAPED_ROCK"));
}

#[test]
fn petrified_toad_fails_quietly_with_a_full_belt_or_sozu() {
    let full = fight(&[Some("BLOCK_POTION")], &["PETRIFIED_TOAD"], &[1000]);
    assert_eq!(full.belt(), &[Some("BLOCK_POTION".to_string())]);
    let sozu = fight(&[None, None], &["SOZU", "PETRIFIED_TOAD"], &[1000]);
    assert_eq!(sozu.belt(), &[None, None]);
}

#[test]
fn the_potion_shaped_rock_deals_fifteen_unpowered_damage() {
    let mut c = fight(&[None], &["PETRIFIED_TOAD"], &[1000]);
    c.use_potion(0, Some(0)).unwrap();
    assert_eq!(
        enemy_hp(&c, 0),
        1000 - var("POTION_SHAPED_ROCK", "Damage") as u32
    );
}

#[test]
fn a_fight_with_petrified_toad_needs_the_rock_in_the_potion_data() {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let relics = RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap();
    let setup = CombatSetup::with_dummy_enemy(&[("STRIKE_IRONCLAD", 0); 10]);
    let built = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relics), vec![RelicInstance::new("PETRIFIED_TOAD")]);
    assert!(built.is_err());
}

#[test]
fn belt_buckle_gives_dexterity_only_while_the_belt_is_empty() {
    let empty = fight(&[None, None, None], &["BELT_BUCKLE"], &[1000]);
    assert_eq!(dexterity(&empty), dex_of_buckle());
    let held = fight(&[None, Some("BLOCK_POTION")], &["BELT_BUCKLE"], &[1000]);
    assert_eq!(dexterity(&held), 0);
}

#[test]
fn belt_buckle_gives_dexterity_for_the_last_potion_used() {
    // The slot empties before `AfterPotionUsed`, so the belt is already empty (`OnUseWrapper`).
    let mut c = fight(
        &[Some("BLOCK_POTION"), Some("ENERGY_POTION")],
        &["BELT_BUCKLE"],
        &[1000],
    );
    c.use_potion(0, None).unwrap();
    assert_eq!(dexterity(&c), 0);
    c.use_potion(1, None).unwrap();
    assert_eq!(dexterity(&c), dex_of_buckle());
}

#[test]
fn belt_buckle_gives_dexterity_when_the_last_potion_is_discarded() {
    let mut c = fight(&[Some("BLOCK_POTION")], &["BELT_BUCKLE"], &[1000]);
    c.discard_potion(0).unwrap();
    assert_eq!(dexterity(&c), dex_of_buckle());
    assert_eq!(c.discard_potion(0), Err(PlayError::NoPotion));
}

#[test]
fn belt_buckle_takes_its_dexterity_back_when_a_potion_arrives_and_never_stacks() {
    let mut c = fight(&[None, None], &["BELT_BUCKLE"], &[1000]);
    assert_eq!(dexterity(&c), dex_of_buckle());
    c.try_to_procure("BLOCK_POTION").unwrap();
    assert_eq!(dexterity(&c), 0);
    c.try_to_procure("BLOCK_POTION").unwrap();
    assert_eq!(dexterity(&c), 0);
    c.use_potion(0, None).unwrap();
    assert_eq!(dexterity(&c), 0);
    c.use_potion(1, None).unwrap();
    assert_eq!(dexterity(&c), dex_of_buckle());
}

#[test]
fn belt_buckle_with_petrified_toad_ends_with_the_rock_and_no_dexterity() {
    // Buckle's `BeforeCombatStart` gives Dexterity on the empty belt; Toad's late pass then
    // procures the rock, and `AfterPotionProcured` takes the Dexterity away again.
    let c = fight(&[None, None], &["BELT_BUCKLE", "PETRIFIED_TOAD"], &[1000]);
    assert_eq!(c.belt()[0].as_deref(), Some("POTION_SHAPED_ROCK"));
    assert_eq!(dexterity(&c), 0);
}

#[test]
fn reptile_trinket_gives_strength_after_a_potion_for_this_turn_only() {
    let mut c = fight(&[Some("BLOCK_POTION")], &["REPTILE_TRINKET"], &[1000]);
    c.use_potion(0, None).unwrap();
    let strength_var = RelicDb::load(&root().join("../data/v0.111.1/relics.json"))
        .unwrap()
        .var("REPTILE_TRINKET", "StrengthPower")
        .unwrap() as i32;
    assert_eq!(strength(&c), strength_var);
    c.end_turn().unwrap();
    assert_eq!(strength(&c), 0);
}

#[test]
fn reptile_trinket_does_nothing_when_the_potion_ends_the_fight() {
    // `ReptileTrinket.AfterPotionUsed` checks `CombatManager.IsInProgress`.
    let mut c = fight(&[Some("FIRE_POTION")], &["REPTILE_TRINKET"], &[10]);
    c.use_potion(0, Some(0)).unwrap();
    assert_eq!(c.state(), FightState::Won);
    assert_eq!(strength(&c), 0);
}
