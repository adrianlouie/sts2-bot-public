//! Behaviour tests of step 4.3d4d: the potions that generate potions (Entropic Brew, Delicate
//! Frond), prevent death (Fairy in a Bottle), hit everyone (Foul Potion) or give an extra turn
//! (Ambergris). Expected numbers are worked out by hand from the decompiled classes named in each
//! test (`PotionFactory`, `EntropicBrew`, `FairyInABottle`, `CreatureCmd.Kill`, `AmbergrisPower`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState, PlayError, Side};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::potion::{PotionDb, PotionDbError, PotionEffectDb};
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicDbError, RelicInstance};
use sts2_sim::rng::{CombatRngs, Rng};

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn potion_db() -> PotionDb {
    PotionDb::load(&root().join("../data/v0.111.1/potions.json")).unwrap()
}

// ---- generation options and the roll ----

#[test]
fn potions_are_offered_in_character_then_shared_pool_order() {
    // `PotionFactory.GetPotionOptions`: the character pool, then `SharedPotionPool`, each in the
    // class's own order (Ironclad4Epoch.Potions; the shared pool starts with Attack Potion).
    let db = potion_db();
    let options = db.generation_options("IRONCLAD_POTION_POOL", &[]).unwrap();
    assert_eq!(options.len(), 3 + 45);
    assert_eq!(&options[..3], ["BLOOD_POTION", "SOLDIERS_STEW", "ASHWATER"]);
    assert_eq!(options[3], "ATTACK_POTION");
    assert_eq!(options[4], "BEETLE_JUICE");
}

#[test]
fn a_locked_epoch_removes_the_character_potions() {
    // `IroncladPotionPool.GetUnlockedPotions` gives nothing until the epoch is revealed.
    let db = potion_db();
    let locked = ["BLOOD_POTION", "SOLDIERS_STEW", "ASHWATER"];
    let options = db
        .generation_options("IRONCLAD_POTION_POOL", &locked)
        .unwrap();
    assert_eq!(options.len(), 45);
    assert_eq!(options[0], "ATTACK_POTION");
}

#[test]
fn an_unknown_locked_potion_is_an_error() {
    let db = potion_db();
    assert!(matches!(
        db.generation_options("IRONCLAD_POTION_POOL", &["NOT_A_POTION"]),
        Err(PotionDbError::UnknownPotion(_))
    ));
}

#[test]
fn generation_without_pool_order_is_an_error() {
    // Data from before the dump wrote `pool_index`: id order would roll different potions.
    let text = std::fs::read_to_string(root().join("../data/v0.111.1/potions.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    for p in json["potions"].as_array_mut().unwrap() {
        p.as_object_mut().unwrap().remove("pool_index");
    }
    let db = PotionDb::from_json_str(&json.to_string()).unwrap();
    assert!(matches!(
        db.generation_options("IRONCLAD_POTION_POOL", &[]),
        Err(PotionDbError::MissingPoolOrder(_))
    ));
}

#[test]
fn the_roll_picks_the_rarity_from_a_float_then_an_item_of_that_rarity() {
    // `PotionFactory.CreateRandomPotions`: at most 0.1 is Rare, at most 0.35 Uncommon, else Common.
    // Mirror the draw on a clone for 2000 seeds and check both the rarity and the item picked.
    let db = potion_db();
    let options = db.generation_options("IRONCLAD_POTION_POOL", &[]).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..2000u64 {
        let mut rng = CombatRngs::from_run_seed(seed).potion_generation;
        let mut mirror = rng.clone();
        let f = mirror.next_float();
        let rarity = if f <= 0.1 {
            "Rare"
        } else if f <= 0.35 {
            "Uncommon"
        } else {
            "Common"
        };
        let of_rarity: Vec<&String> = options
            .iter()
            .filter(|id| db.get(id).unwrap().rarity.as_deref() == Some(rarity))
            .collect();
        let want = of_rarity[mirror.next_item_index(of_rarity.len()).unwrap()];
        assert_eq!(&db.roll_potion(&options, &mut rng).unwrap(), want);
        seen.insert(rarity);
    }
    assert_eq!(seen.len(), 3, "2000 seeds should reach every rarity");
}

#[test]
fn the_roll_draws_the_item_even_when_one_potion_has_the_rarity() {
    // `Rng.NextItem` draws for a single item; with no item of the rarity it does not draw.
    let db = potion_db();
    let only_rare = vec!["ENTROPIC_BREW".to_string()];
    let mut rng = Rng::new(3, "combat_potion_generation");
    let mut mirror = rng.clone();
    let f = mirror.next_float();
    let got = db.roll_potion(&only_rare, &mut rng);
    if f <= 0.1 {
        assert_eq!(got.as_deref(), Some("ENTROPIC_BREW"));
        mirror.next_item_index(1);
    } else {
        assert_eq!(got, None);
    }
    assert_eq!(rng.next_ulong(), mirror.next_ulong());
}

// ---- fights ----

/// Everything a fight needs, so a test can change one piece (the seed, the potion data).
struct Rig {
    seed: u64,
    potions: PotionDb,
    player_hp: u32,
    enemies: Vec<u32>,
}

impl Rig {
    fn new() -> Self {
        Rig {
            seed: 1,
            potions: potion_db(),
            player_hp: 80,
            enemies: vec![1000],
        }
    }

    /// Builds the fight and begins turn 1 with `belt` (`None` is an empty slot) and `relics` held,
    /// thirty Strikes in the deck.
    fn build(self, belt: &[Option<&str>], relics: &[&str]) -> Result<Combat, RelicDbError> {
        let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
        let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
        let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
        let fx = PotionEffectDb::load(&root().join("effects/potions.toml"), &self.potions).unwrap();
        let relic_db = RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap();
        let mut setup = CombatSetup::with_dummy_enemy(&[("STRIKE_IRONCLAD", 0); 30]);
        setup.player_hp = self.player_hp;
        setup.enemies = self.enemies.iter().map(|&hp| EnemySetup { hp }).collect();
        let slots = belt.iter().map(|p| p.map(str::to_string)).collect();
        let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
        let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(self.seed))
            .unwrap()
            .with_effects(Arc::new(effects))
            .with_powers(Arc::new(powers))
            .unwrap()
            .with_potions(Arc::new(self.potions), Arc::new(fx), slots)
            .unwrap()
            .with_relics(Arc::new(relic_db), held)?;
        c.start_turn();
        Ok(c)
    }
}

fn fight(belt: &[Option<&str>], relics: &[&str]) -> Combat {
    Rig::new().build(belt, relics).unwrap()
}

fn belt_of(c: &Combat) -> Vec<&str> {
    c.belt()
        .iter()
        .map(|p| p.as_deref().unwrap_or(""))
        .collect()
}

/// What the next `n` rolls of seed `seed` give, mirrored on a fresh stream.
fn rolls(seed: u64, n: usize) -> Vec<String> {
    let db = potion_db();
    let options = db.generation_options("IRONCLAD_POTION_POOL", &[]).unwrap();
    let mut rng = CombatRngs::from_run_seed(seed).potion_generation;
    (0..n)
        .map(|_| db.roll_potion(&options, &mut rng).unwrap())
        .collect()
}

fn hit(c: &mut Combat, damage: u32, hits: u32) -> u32 {
    c.enemy_attack(0, damage, hits)
}

// ---- Entropic Brew ----

const PINNED: [&str; 3] = ["LIQUID_BRONZE", "VULNERABLE_POTION", "POTION_OF_BINDING"];

#[test]
fn entropic_brew_fills_every_empty_slot_including_its_own() {
    // `EntropicBrew.OnUse`: the brew's slot is emptied first (`RemoveBeforeUse`), so all three
    // slots are open; each roll goes into the first empty slot.
    let mut c = fight(&[Some("ENTROPIC_BREW"), None, None], &[]);
    c.use_potion(0, None).unwrap();
    assert_eq!(belt_of(&c), rolls(1, 3));
}

#[test]
fn entropic_brew_roll_is_pinned_for_seed_1() {
    // Pinned against the sim only: the ids a seeded roll gives need a live log to confirm
    // (`TODO(4.7b1a)`), like `stoke_generation_is_pinned_for_seed_1`.
    assert_eq!(rolls(1, 3), PINNED);
}

#[test]
fn entropic_brew_leaves_a_held_potion_and_fills_only_the_gaps() {
    let mut c = fight(&[Some("BLOCK_POTION"), Some("ENTROPIC_BREW"), None], &[]);
    c.use_potion(1, None).unwrap();
    let got = rolls(1, 2);
    assert_eq!(
        belt_of(&c),
        vec!["BLOCK_POTION", got[0].as_str(), got[1].as_str()]
    );
}

#[test]
fn entropic_brew_stops_at_sozus_veto_after_one_roll() {
    // `TryToProcure` fails with `NotAllowed`, so the loop breaks; the roll was already drawn
    // (a float and an item: two draws), so the stream is exactly one roll further on.
    let mut c = fight(&[Some("ENTROPIC_BREW"), None, None], &["SOZU"]);
    let mut mirror = c.potion_generation_rng().clone();
    c.use_potion(0, None).unwrap();
    assert_eq!(belt_of(&c), vec!["", "", ""]);
    let db = potion_db();
    let options = db.generation_options("IRONCLAD_POTION_POOL", &[]).unwrap();
    db.roll_potion(&options, &mut mirror);
    assert_eq!(
        c.potion_generation_rng().clone().next_ulong(),
        mirror.next_ulong()
    );
}

#[test]
fn entropic_brew_can_generate_fairy_in_a_bottle() {
    // The out-of-combat roll does not filter `CanBeGeneratedInCombat` (`PotionFactory`).
    let seed = (0..5000)
        .find(|&s| rolls(s, 1)[0] == "FAIRY_IN_A_BOTTLE")
        .expect("some seed rolls a Fairy");
    let rig = Rig { seed, ..Rig::new() };
    let mut c = rig
        .build(&[Some("ENTROPIC_BREW"), None, None], &[])
        .unwrap();
    c.use_potion(0, None).unwrap();
    assert_eq!(c.belt()[0].as_deref(), Some("FAIRY_IN_A_BOTTLE"));
}

/// The potion data as an older dump wrote it: no `pool_index`.
fn potions_without_pool_order() -> PotionDb {
    let text = std::fs::read_to_string(root().join("../data/v0.111.1/potions.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    for p in json["potions"].as_array_mut().unwrap() {
        p.as_object_mut().unwrap().remove("pool_index");
    }
    PotionDb::from_json_str(&json.to_string()).unwrap()
}

#[test]
fn older_data_still_builds_a_fight_that_never_rolls_a_potion() {
    let rig = Rig {
        potions: potions_without_pool_order(),
        ..Rig::new()
    };
    assert!(rig.build(&[Some("BLOCK_POTION")], &[]).is_ok());
}

#[test]
fn a_fight_holding_entropic_brew_needs_the_pool_order() {
    let old = potions_without_pool_order();
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let fx = PotionEffectDb::load(&root().join("effects/potions.toml"), &old).unwrap();
    let setup = CombatSetup::with_dummy_enemy(&[("STRIKE_IRONCLAD", 0); 30]);
    let built = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_potions(
            Arc::new(old),
            Arc::new(fx),
            vec![Some("ENTROPIC_BREW".to_string())],
        );
    assert!(matches!(built, Err(PotionDbError::MissingPoolOrder(_))));
}

#[test]
fn a_fight_holding_delicate_frond_needs_the_pool_order() {
    let rig = Rig {
        potions: potions_without_pool_order(),
        ..Rig::new()
    };
    let built = rig.build(&[None], &["DELICATE_FROND"]);
    assert!(matches!(built, Err(RelicDbError::Potions(_))));
}

// ---- Delicate Frond ----

#[test]
fn delicate_frond_fills_the_belt_before_the_first_turn() {
    // `DelicateFrond.BeforeCombatStart`: roll and procure until no slot is open.
    let c = fight(&[None, None, None], &["DELICATE_FROND"]);
    assert_eq!(belt_of(&c), rolls(1, 3));
}

#[test]
fn delicate_frond_with_a_full_belt_rolls_nothing() {
    let c = fight(
        &[
            Some("BLOCK_POTION"),
            Some("BLOCK_POTION"),
            Some("BLOCK_POTION"),
        ],
        &["DELICATE_FROND"],
    );
    assert_eq!(c.potion_generation_rng().clone().next_ulong(), {
        CombatRngs::from_run_seed(1).potion_generation.next_ulong()
    });
}

#[test]
fn belt_buckle_before_frond_gives_the_dexterity_then_takes_it_back() {
    // Buckle sees the empty belt and gives +2 Dexterity; the first potion procured takes it away
    // (`BeltBuckle.AfterPotionProcured`).
    let c = fight(&[None, None, None], &["BELT_BUCKLE", "DELICATE_FROND"]);
    assert_eq!(c.player().power("DEXTERITY_POWER"), 0);
}

#[test]
fn belt_buckle_keeps_its_dexterity_when_sozu_stops_the_frond() {
    let c = fight(
        &[None, None, None],
        &["DELICATE_FROND", "BELT_BUCKLE", "SOZU"],
    );
    assert_eq!(belt_of(&c), vec!["", "", ""]);
    assert_eq!(c.player().power("DEXTERITY_POWER"), 2);
}

// ---- Foul Potion ----

fn two_enemies() -> Rig {
    Rig {
        enemies: vec![100, 100],
        ..Rig::new()
    }
}

#[test]
fn foul_potion_hits_the_player_and_every_enemy_for_twelve() {
    // `FoulPotion.OnUse`: `CreatureCmd.Damage` on every creature that is not a pet.
    let mut c = two_enemies().build(&[Some("FOUL_POTION")], &[]).unwrap();
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().hp, 68);
    assert_eq!(c.enemies()[0].hp, 88);
    assert_eq!(c.enemies()[1].hp, 88);
}

#[test]
fn foul_potion_is_stopped_by_block() {
    let mut c = fight(&[Some("FOUL_POTION")], &[]);
    c.gain_block(5);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().hp, 80 - 7);
}

#[test]
fn foul_potion_ignores_strength_and_vulnerable() {
    // `ValueProp.Unpowered`: neither the player's Strength nor an enemy's Vulnerable changes it.
    let mut c = fight(&[Some("FOUL_POTION")], &[]);
    c.apply_player_power("STRENGTH_POWER", 5);
    c.apply_enemy_power(0, "VULNERABLE_POWER", 2);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().hp, 68);
    assert_eq!(c.enemies()[0].hp, 988);
}

#[test]
fn foul_potion_can_kill_the_player() {
    let mut c = fight(&[Some("FOUL_POTION")], &[]);
    c.player_mut().hp = 12;
    c.use_potion(0, None).unwrap();
    assert_eq!(c.state(), FightState::Lost);
}

#[test]
fn foul_potion_can_win_the_fight() {
    let rig = Rig {
        enemies: vec![12],
        ..Rig::new()
    };
    let mut c = rig.build(&[Some("FOUL_POTION")], &[]).unwrap();
    c.use_potion(0, None).unwrap();
    assert_eq!(c.state(), FightState::Won);
}

#[test]
fn foul_potion_takes_no_target() {
    let mut c = fight(&[Some("FOUL_POTION")], &[]);
    assert_eq!(
        c.use_potion(0, Some(0)).unwrap_err(),
        PlayError::InvalidTarget
    );
}

// ---- Fairy in a Bottle ----

#[test]
fn fairy_saves_the_player_and_heals_thirty_percent() {
    // `FairyInABottle.ShouldDie` refuses; `OnUse` heals `Max(MaxHp * 0.3, 1)`.
    let mut c = fight(&[Some("FAIRY_IN_A_BOTTLE")], &[]);
    c.player_mut().hp = 5;
    hit(&mut c, 50, 1);
    assert_eq!(c.player().hp, 24);
    assert_eq!(c.state(), FightState::Ongoing);
    assert_eq!(belt_of(&c), vec![""]);
}

#[test]
fn fairy_drops_the_fraction_of_its_heal() {
    // 75 * 0.3 = 22.5, truncated by `SetCurrentHpInternal`.
    let rig = Rig {
        player_hp: 75,
        ..Rig::new()
    };
    let mut c = rig.build(&[Some("FAIRY_IN_A_BOTTLE")], &[]).unwrap();
    c.player_mut().hp = 1;
    hit(&mut c, 50, 1);
    assert_eq!(c.player().hp, 22);
}

#[test]
fn fairy_heals_at_least_one_hp() {
    let rig = Rig {
        player_hp: 3,
        ..Rig::new()
    };
    let mut c = rig.build(&[Some("FAIRY_IN_A_BOTTLE")], &[]).unwrap();
    hit(&mut c, 50, 1);
    assert_eq!(c.player().hp, 1);
    assert_eq!(c.state(), FightState::Ongoing);
}

#[test]
fn fairy_saves_the_player_from_hp_a_card_costs() {
    let mut c = fight(&[Some("FAIRY_IN_A_BOTTLE")], &[]);
    c.player_mut().hp = 5;
    c.lose_hp(5);
    assert_eq!(c.player().hp, 24);
}

#[test]
fn fairy_goes_before_lizard_tail() {
    // `Hook.ShouldDie` asks every `ShouldDie` before any `ShouldDieLate`: the Fairy acts first
    // although relics listen before potions, and the tail stays for the next death.
    let mut c = fight(&[Some("FAIRY_IN_A_BOTTLE")], &["LIZARD_TAIL"]);
    c.player_mut().hp = 5;
    hit(&mut c, 50, 1);
    assert_eq!(c.player().hp, 24);
    assert!(!c.relics()[0].used_up);
    c.player_mut().hp = 5;
    hit(&mut c, 50, 1);
    assert_eq!(c.player().hp, 40);
    assert!(c.relics()[0].used_up);
}

#[test]
fn only_the_first_fairy_is_used() {
    let mut c = fight(&[Some("FAIRY_IN_A_BOTTLE"), Some("FAIRY_IN_A_BOTTLE")], &[]);
    c.player_mut().hp = 5;
    hit(&mut c, 50, 1);
    assert_eq!(belt_of(&c), vec!["", "FAIRY_IN_A_BOTTLE"]);
}

#[test]
fn a_fairy_that_is_used_runs_the_after_potion_hooks() {
    // The belt is empty again, so Belt Buckle gives its Dexterity (`AfterPotionUsed`).
    let mut c = fight(&[Some("FAIRY_IN_A_BOTTLE")], &["BELT_BUCKLE"]);
    assert_eq!(c.player().power("DEXTERITY_POWER"), 0);
    c.player_mut().hp = 5;
    hit(&mut c, 50, 1);
    assert_eq!(c.player().power("DEXTERITY_POWER"), 2);
}

#[test]
fn a_player_with_no_fairy_still_dies() {
    let mut c = fight(&[Some("BLOCK_POTION")], &[]);
    c.player_mut().hp = 5;
    hit(&mut c, 50, 1);
    assert_eq!(c.state(), FightState::Lost);
}

// ---- Ambergris ----

fn hand(c: &Combat) -> usize {
    c.pile(PileKind::Hand).len()
}

#[test]
fn ambergris_heals_half_of_max_hp_and_gives_one_extra_turn() {
    let mut c = fight(&[Some("AMBERGRIS")], &[]);
    c.player_mut().hp = 10;
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().hp, 50);
    assert_eq!(c.player().power("AMBERGRIS_POWER"), 1);
    c.end_turn().unwrap();
    // The round stays and the enemy side is skipped: the player is on turn 2 of round 1.
    assert_eq!((c.turn(), c.round()), (2, 1));
    assert_eq!(c.side(), Side::Player);
    assert_eq!(c.player().power("AMBERGRIS_POWER"), 0);
    assert_eq!(hand(&c), 5);
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (3, 2));
}

#[test]
fn ambergris_drops_the_fraction_of_its_heal() {
    let rig = Rig {
        player_hp: 75,
        ..Rig::new()
    };
    let mut c = rig.build(&[Some("AMBERGRIS")], &[]).unwrap();
    c.player_mut().hp = 1;
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().hp, 1 + 37);
}

#[test]
fn two_ambergris_give_two_extra_turns() {
    let mut c = fight(&[Some("AMBERGRIS"), Some("AMBERGRIS")], &[]);
    c.use_potion(0, None).unwrap();
    c.use_potion(1, None).unwrap();
    assert_eq!(c.player().power("AMBERGRIS_POWER"), 2);
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (2, 1));
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (3, 1));
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (4, 2));
}

#[test]
fn ambergris_and_paels_eye_share_one_extra_turn_and_both_are_spent() {
    // `Hook.ShouldTakeExtraTurn` is any listener; `Hook.AfterTakingExtraTurn` reaches all of them.
    let mut c = fight(&[Some("AMBERGRIS")], &["PAELS_EYE"]);
    c.use_potion(0, None).unwrap();
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (2, 1));
    assert_eq!(c.player().power("AMBERGRIS_POWER"), 0);
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (3, 2));
}

#[test]
fn the_extra_turn_skips_the_enemy_side() {
    let mut c = fight(&[Some("AMBERGRIS")], &[]);
    c.enemies_mut()[0].block = 7;
    c.use_potion(0, None).unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].block, 7);
}
