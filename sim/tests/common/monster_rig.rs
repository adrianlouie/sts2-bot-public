//! The shared rig of the monster behaviour tests (`monsters_4_4a.rs`, `monsters_4_4b.rs`): fields a
//! fight against real monsters, and checks a random-move monster turn by turn against a
//! hand-written table. Expected numbers always come from the decompiled class, never from the sim.

#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, MonsterSpawn};
use sts2_sim::effect::EffectDb;
use sts2_sim::monster::{IntentKind, MonsterDb, MonsterEffectDb};
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::CombatRngs;

pub const SEED: u64 = 7;
pub const STRENGTH: &str = "STRENGTH_POWER";
pub const THORNS: &str = "THORNS_POWER";
pub const VULNERABLE: &str = "VULNERABLE_POWER";
pub const WEAK: &str = "WEAK_POWER";
pub const FRAIL: &str = "FRAIL_POWER";
pub const SHRINK: &str = "SHRINK_POWER";
pub const RITUAL: &str = "RITUAL_POWER";
pub const ARTIFACT: &str = "ARTIFACT_POWER";
pub const SLIPPERY: &str = "SLIPPERY_POWER";

pub fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight against the given monsters at an Ascension, turn 1 started.
pub fn fight(spawns: &[MonsterSpawn], ascension: u8) -> Combat {
    try_fight(spawns, ascension).unwrap()
}

pub fn try_fight(
    spawns: &[MonsterSpawn],
    ascension: u8,
) -> Result<Combat, sts2_sim::combat::MonsterSetupError> {
    fight_seeded(spawns, ascension, SEED)
}

pub fn fight_seeded(
    spawns: &[MonsterSpawn],
    ascension: u8,
    seed: u64,
) -> Result<Combat, sts2_sim::combat::MonsterSetupError> {
    let dir = root().join("../data/v0.111.1");
    let cards = CardDb::load(&dir.join("cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&dir.join("powers.json")).unwrap();
    let monsters = MonsterDb::load(&dir.join("monsters.json")).unwrap();
    let monster_fx = MonsterEffectDb::load(
        &root().join("effects/monsters.toml"),
        &monsters,
        &cards,
        &powers,
    )
    .unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let mut c = Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(&deck),
        CombatRngs::from_run_seed(seed),
    )
    .unwrap()
    .with_effects(Arc::new(effects))
    .with_powers(Arc::new(powers))
    .unwrap()
    .with_monsters(&monsters, Arc::new(monster_fx), spawns, ascension)?;
    c.start_turn();
    Ok(c)
}

/// A lone monster of this id, with a player who cannot die in the turns a test runs.
pub fn lone(id: &str, seed: u64) -> Combat {
    let mut c = fight_seeded(&[MonsterSpawn::new(id)], 0, seed).unwrap();
    c.player_mut().hp = 10_000;
    c
}

/// How many copies of a card exist in the player's piles.
pub fn count_card(c: &Combat, id: &str) -> usize {
    [Draw, Hand, Discard, Exhaust, Play]
        .iter()
        .map(|k| c.pile_ids(*k).iter().filter(|x| **x == id).count())
        .sum()
}

/// The player plays a Strike from the hand at an enemy and the damage it did to that enemy is
/// returned.
pub fn strike(c: &mut Combat, enemy: usize) -> u32 {
    c.set_energy(10);
    let at = c
        .pile_ids(Hand)
        .iter()
        .position(|id| *id == "STRIKE_IRONCLAD")
        .expect("a Strike is in the hand");
    let before = c.enemies()[enemy].hp;
    c.play(at, Some(enemy)).unwrap();
    before - c.enemies()[enemy].hp
}

/// Runs `n` turns, returning the player's HP after each and the monster's next move after each.
pub fn turns(c: &mut Combat, n: usize) -> (Vec<u32>, Vec<String>) {
    let (mut hps, mut moves) = (Vec::new(), Vec::new());
    for _ in 0..n {
        c.end_turn().unwrap();
        hps.push(c.player().hp);
        moves.push(c.next_move(0).unwrap_or("-").to_string());
    }
    (hps, moves)
}

/// What one move should do, worked out by hand from the monster's class at Ascension 0.
#[derive(Default)]
pub struct Exp {
    /// The base damage of each hit.
    pub hits: Vec<u32>,
    /// Slimed or Dazed added: (card, count).
    pub cards: Option<(&'static str, usize)>,
    /// A power the player should gain: (power, stacks).
    pub player: Option<(&'static str, i32)>,
    /// A power the monster should gain.
    pub own: Option<(&'static str, i32)>,
}

/// Runs a lone random-move monster for `n` turns from a seed. Every turn, before the enemy side
/// runs, the announced move's intent and then its effect are checked against `exp`, which is the
/// hand-written table of that monster. Returns the moves in order.
pub fn run_checked(id: &str, seed: u64, n: usize, exp: fn(&str) -> Exp) -> Vec<String> {
    let mut c = lone(id, seed);
    let mut moves = Vec::new();
    for turn in 0..n {
        let m = c.next_move(0).unwrap().to_string();
        let e = exp(&m);
        let hp = c.player().hp;
        let strength = c.enemies()[0].power(STRENGTH);
        let vulnerable = c.player().power(VULNERABLE) > 0;
        let per_hit = |base: u32| {
            let mult = if vulnerable { 1.5 } else { 1.0 };
            ((f64::from(base) + f64::from(strength)) * mult) as u32
        };
        let cards = e.cards.map(|(card, _)| count_card(&c, card));
        let player_before = e.player.map(|(p, _)| c.player().power(p));
        let own_before = e.own.map(|(p, _)| c.enemies()[0].power(p));
        let shown: Vec<_> = c
            .intents(0)
            .iter()
            .filter(|i| i.kind == IntentKind::Attack)
            .map(|i| (i.damage, i.hits))
            .collect();
        match e.hits.first() {
            Some(&base) => assert_eq!(
                shown,
                [(Some(per_hit(base)), e.hits.len() as u32)],
                "{id} seed {seed} turn {turn}: intent of {m}"
            ),
            None => assert!(shown.is_empty(), "{id} {m} shows no attack"),
        }
        c.end_turn().unwrap();
        let lost: u32 = e.hits.iter().map(|b| per_hit(*b)).sum();
        assert_eq!(
            hp - c.player().hp,
            lost,
            "{id} seed {seed} turn {turn}: damage of {m}"
        );
        if let (Some((card, count)), Some(before)) = (e.cards, cards) {
            assert_eq!(
                count_card(&c, card),
                before + count,
                "{id} {m}: cards added"
            );
        }
        if let (Some((power, stacks)), Some(0)) = (e.player, player_before) {
            assert_eq!(
                c.player().power(power),
                stacks,
                "{id} {m}: {power} on the player"
            );
        }
        if let (Some((power, stacks)), Some(before)) = (e.own, own_before) {
            assert_eq!(
                c.enemies()[0].power(power),
                before + stacks,
                "{id} {m}: {power}"
            );
        }
        moves.push(m);
    }
    moves
}

pub fn no_repeat(moves: &[String]) -> bool {
    moves.windows(2).all(|w| w[0] != w[1])
}

/// A fight against monsters while holding relics, turn 1 started.
pub fn fight_holding(spawns: &[MonsterSpawn], relics: &[&str]) -> Combat {
    use sts2_sim::relic::{RelicDb, RelicInstance};
    let dir = root().join("../data/v0.111.1");
    let cards = CardDb::load(&dir.join("cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&dir.join("powers.json")).unwrap();
    let monsters = MonsterDb::load(&dir.join("monsters.json")).unwrap();
    let monster_fx = MonsterEffectDb::load(
        &root().join("effects/monsters.toml"),
        &monsters,
        &cards,
        &powers,
    )
    .unwrap();
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    let deck = [("STRIKE_IRONCLAD", 0); 30];
    let mut c = Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(&deck),
        CombatRngs::from_run_seed(SEED),
    )
    .unwrap()
    .with_effects(Arc::new(effects))
    .with_powers(Arc::new(powers))
    .unwrap()
    .with_relics(
        Arc::new(RelicDb::load(&dir.join("relics.json")).unwrap()),
        held,
    )
    .unwrap()
    .with_monsters(&monsters, Arc::new(monster_fx), spawns, 0)
    .unwrap();
    c.start_turn();
    c
}

/// A fight whose `monsters.toml` is the given text instead of the committed file, turn 1 *not*
/// started, so a test can check what the setup does at the start. For a schema or a wiring test
/// that must not depend on which monsters the file models yet.
pub fn build_with_toml(
    toml: &str,
    spawns: &[MonsterSpawn],
    ascension: u8,
) -> Result<Combat, sts2_sim::combat::MonsterSetupError> {
    let dir = root().join("../data/v0.111.1");
    let cards = CardDb::load(&dir.join("cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&dir.join("powers.json")).unwrap();
    let monsters = MonsterDb::load(&dir.join("monsters.json")).unwrap();
    let monster_fx = MonsterEffectDb::from_toml_str(toml, &monsters, &cards, &powers).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(&deck),
        CombatRngs::from_run_seed(SEED),
    )
    .unwrap()
    .with_effects(Arc::new(effects))
    .with_powers(Arc::new(powers))
    .unwrap()
    .with_monsters(&monsters, Arc::new(monster_fx), spawns, ascension)
}

/// [`build_with_toml`] while holding relics (the fight is not started).
pub fn build_holding_with_toml(toml: &str, spawns: &[MonsterSpawn], relics: &[&str]) -> Combat {
    use sts2_sim::relic::{RelicDb, RelicInstance};
    let dir = root().join("../data/v0.111.1");
    let cards = CardDb::load(&dir.join("cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&dir.join("powers.json")).unwrap();
    let monsters = MonsterDb::load(&dir.join("monsters.json")).unwrap();
    let monster_fx = MonsterEffectDb::from_toml_str(toml, &monsters, &cards, &powers).unwrap();
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(&deck),
        CombatRngs::from_run_seed(SEED),
    )
    .unwrap()
    .with_effects(Arc::new(effects))
    .with_powers(Arc::new(powers))
    .unwrap()
    .with_relics(
        Arc::new(RelicDb::load(&dir.join("relics.json")).unwrap()),
        held,
    )
    .unwrap()
    .with_monsters(&monsters, Arc::new(monster_fx), spawns, 0)
    .unwrap()
}

/// A fight with everything a spawn test may need, turn 1 started: monsters in encounter slots (in
/// `EncounterModel.Slots` order), a chosen deck, held relics and the Fur Coat's marked room.
pub fn build_fight(
    spawns: &[MonsterSpawn],
    slots: &[&str],
    ascension: u8,
    deck: &[(&str, u8)],
    relics: &[&str],
    marked_room: bool,
) -> Combat {
    use sts2_sim::relic::{RelicDb, RelicInstance};
    let dir = root().join("../data/v0.111.1");
    let cards = CardDb::load(&dir.join("cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&dir.join("powers.json")).unwrap();
    let monsters = MonsterDb::load(&dir.join("monsters.json")).unwrap();
    let monster_fx = MonsterEffectDb::load(
        &root().join("effects/monsters.toml"),
        &monsters,
        &cards,
        &powers,
    )
    .unwrap();
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    let mut c = Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(deck),
        CombatRngs::from_run_seed(SEED),
    )
    .unwrap()
    .with_effects(Arc::new(effects))
    .with_powers(Arc::new(powers))
    .unwrap()
    .with_relics(
        Arc::new(RelicDb::load(&dir.join("relics.json")).unwrap()),
        held,
    )
    .unwrap()
    .with_marked_room(marked_room)
    .with_encounter_slots(slots)
    .with_monsters(&monsters, Arc::new(monster_fx), spawns, ascension)
    .unwrap();
    c.player_mut().hp = 10_000;
    c.start_turn();
    c
}

/// A fight against monsters of a synthetic `monsters.toml`, in encounter slots, on a chosen seed,
/// player at 10 000 HP and turn 1 started. For a wiring test that must not depend on which monsters
/// the committed file models.
pub fn build_toml_seeded(
    toml: &str,
    spawns: &[MonsterSpawn],
    slots: &[&str],
    ascension: u8,
    seed: u64,
) -> Combat {
    let dir = root().join("../data/v0.111.1");
    let cards = CardDb::load(&dir.join("cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&dir.join("powers.json")).unwrap();
    let monsters = MonsterDb::load(&dir.join("monsters.json")).unwrap();
    let monster_fx = MonsterEffectDb::from_toml_str(toml, &monsters, &cards, &powers).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let mut c = Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(&deck),
        CombatRngs::from_run_seed(seed),
    )
    .unwrap()
    .with_effects(Arc::new(effects))
    .with_powers(Arc::new(powers))
    .unwrap()
    .with_encounter_slots(slots)
    .with_monsters(&monsters, Arc::new(monster_fx), spawns, ascension)
    .unwrap();
    c.player_mut().hp = 10_000;
    c.start_turn();
    c
}

/// A fight against monsters of the committed `monsters.toml` in encounter slots, on a chosen seed,
/// player at 10 000 HP and turn 1 started.
pub fn build_seeded(spawns: &[MonsterSpawn], slots: &[&str], ascension: u8, seed: u64) -> Combat {
    let toml = std::fs::read_to_string(root().join("effects/monsters.toml")).unwrap();
    build_toml_seeded(&toml, spawns, slots, ascension, seed)
}
