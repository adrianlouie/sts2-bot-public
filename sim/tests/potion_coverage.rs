//! The acceptance test of step 4.3d4: every potion with a hook that fires in a fight is either
//! modelled or pinned in `PENDING` with the plan step that owns it. Each of 4.3d4a to 4.3d4d shrinks
//! the list; a patch that adds a potion, or gives one a new hook, fails here until someone reads
//! the decompiled class.

use std::collections::BTreeSet;
use std::path::Path;

use sts2_sim::potion::{PotionDb, PotionEffectDb, potion_hook_coverage};
use sts2_sim::power::{PowerDb, hook_coverage};

/// Pools the game does not offer (the retired placeholder).
const SKIPPED_POOLS: &[&str] = &["DEPRECATED_POTION_POOL"];

/// Potions not modelled yet, with the step that owns each.
const PENDING: &[(&str, &str)] = &[
    ("BONE_BREW", "4.7g3"),
    ("COSMIC_CONCOCTION", "4.7f3"),
    ("CUNNING_POTION", "4.7d3"),
    ("ESSENCE_OF_DARKNESS", "4.7e3"),
    ("FOCUS_POTION", "4.7e3"),
    ("GHOST_IN_A_JAR", "4.7d3"),
    ("KINGS_COURAGE", "4.7f3"),
    ("POISON_POTION", "4.7d3"),
    ("POTION_OF_CAPACITY", "4.7e3"),
    ("POTION_OF_DOOM", "4.7g3"),
    ("POT_OF_GHOULS", "4.7g3"),
    ("STAR_POTION", "4.7f3"),
];

fn load() -> PotionDb {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1/potions.json");
    PotionDb::load(&path).unwrap()
}

fn is_unmodelled(db: &PotionDb, id: &str) -> bool {
    let coverage = potion_hook_coverage(id);
    db.get(id)
        .unwrap()
        .overrides
        .iter()
        .any(|o| !coverage.iter().any(|(name, _)| name == o))
}

#[test]
fn every_potion_is_modelled_or_pending() {
    let db = load();
    let unmodelled: BTreeSet<String> = db
        .iter()
        .filter(|d| !SKIPPED_POOLS.contains(&d.pool.as_str()))
        .filter(|d| is_unmodelled(&db, &d.id))
        .map(|d| d.id.clone())
        .collect();
    let pinned: BTreeSet<String> = PENDING.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(unmodelled, pinned, "the list of unmodelled potions changed");
}

#[test]
fn potion_hook_coverage_names_only_overridden_hooks() {
    let db = load();
    for def in db.iter() {
        for (hook, _) in potion_hook_coverage(&def.id) {
            assert!(
                def.overrides.iter().any(|o| o == hook),
                "{} lists {hook}, which potions.json does not override",
                def.id
            );
        }
    }
}

#[test]
fn pending_list_has_no_stale_entries() {
    let db = load();
    let steps = [
        "4.3d4a", "4.3d4b", "4.3d4c", "4.3d4d", "4.7d3", "4.7e3", "4.7f3", "4.7g3",
    ];
    for (id, step) in PENDING {
        db.get(id)
            .unwrap_or_else(|_| panic!("{id} is not in the data"));
        assert!(steps.contains(step), "{id} names unknown step {step}");
        assert!(is_unmodelled(&db, id), "{id} is modelled now: drop it");
    }
}

#[test]
fn potion_data_parses_every_usage_and_target() {
    // An unknown usage or target in a future patch must be an error, not a guess.
    let db = load();
    assert_eq!(db.iter().count(), 65);
    assert!(PotionDb::from_json_str(
        r#"{"potions":[{"id":"X","pool":"P","rarity":null,"usage":"Sometimes","target":"AnyPlayer","overrides":[],"vars":[],"can_be_generated_in_combat":true}]}"#
    )
    .is_err());
}

#[test]
fn a_potion_has_a_program_exactly_when_its_use_hook_is_modelled() {
    let db = load();
    let fx = PotionEffectDb::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("effects/potions.toml"),
        &db,
    )
    .unwrap();
    for def in db.iter() {
        let modelled = potion_hook_coverage(&def.id)
            .iter()
            .any(|(name, _)| *name == "OnUse");
        assert_eq!(
            fx.program(&def.id).is_some(),
            modelled,
            "{}: the program and the coverage entry disagree",
            def.id
        );
    }
}

#[test]
fn every_power_a_modelled_potion_applies_has_its_hooks_modelled() {
    // The rule of `powers_coverage.rs`, for the powers `potions.toml` applies: a power with a hook
    // the sim does not handle would act wrongly in a fight, so it fails here until it is read.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let db = load();
    let fx = PotionEffectDb::load(&root.join("effects/potions.toml"), &db).unwrap();
    let powers = PowerDb::load(&root.join("../data/v0.111.1/powers.json")).unwrap();
    for id in fx.referenced_powers() {
        let def = powers
            .get(&id)
            .unwrap_or_else(|_| panic!("{id} is not in the power data"));
        let coverage = hook_coverage(&id);
        let missing = def
            .overrides
            .iter()
            .any(|hook| !coverage.iter().any(|(name, _)| name == hook));
        assert!(
            !missing && !(coverage.is_empty() && !def.overrides.is_empty()),
            "{id} has a hook the sim does not model"
        );
    }
}

#[test]
fn nothing_is_pending_for_step_4_3d4a() {
    // The acceptance test of 4.3d4a: its 21 potions are modelled (their `PENDING` entries are
    // gone), and the four relics that need the belt are checked by the same test in
    // `relic_coverage.rs`.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d4a")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d4a: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d4b() {
    // The acceptance test of 4.3d4b: the 12 potions that apply a new power are modelled, so no
    // `PENDING` entry names this step.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d4b")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d4b: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d4c() {
    // The acceptance test of 4.3d4c: the 15 potions that make or pick cards are modelled, so no
    // `PENDING` entry names this step.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d4c")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d4c: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d4d() {
    // The acceptance test of 4.3d4d: the four potions that generate potions, prevent death, hit
    // everyone or give an extra turn are modelled, so no `PENDING` entry names this step.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d4d")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d4d: {owned:?}");
}
