//! The acceptance test of step 4.3b: every power that an Ironclad card applies has all of its hooks
//! modelled, except the powers pinned in `STACK_ONLY`, which shrank to empty over 4.3b1 to 4.3b3.
//!
//! The data (`powers.json`, from the decompiled classes) says which hooks each power overrides;
//! `sts2_sim::power::hook_coverage` says which of them the sim handles. A patch that gives a power
//! a new hook makes the two disagree and fails here.

use std::collections::BTreeSet;
use std::path::Path;

use sts2_sim::card::CardDb;
use sts2_sim::effect::EffectDb;
use sts2_sim::power::{PowerDb, hook_coverage};

/// Powers `ironclad.toml` applies that still have unmodelled hooks. 4.3b1 removed thirteen, 4.3b2
/// nine and 4.3b3 the last three; a patch that adds a power with hooks lists it here until modelled.
const STACK_ONLY: &[&str] = &[];

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn load() -> (PowerDb, Vec<String>) {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    (powers, effects.referenced_powers())
}

#[test]
fn every_power_ironclad_applies_has_its_hooks_modelled_except_the_pinned_stack_only_list() {
    let (db, referenced) = load();
    let mut unmodelled = BTreeSet::new();
    for id in &referenced {
        let def = db.get(id).unwrap();
        let coverage = hook_coverage(id);
        let missing = def
            .overrides
            .iter()
            .any(|hook| !coverage.iter().any(|(name, _)| name == hook));
        // Cruelty overrides nothing (Vulnerable reads it), so an empty entry is not "modelled".
        if missing || coverage.is_empty() {
            unmodelled.insert(id.clone());
        }
    }
    let pinned: BTreeSet<String> = STACK_ONLY.iter().map(|s| s.to_string()).collect();
    assert_eq!(unmodelled, pinned, "the stack-only list changed");
}

#[test]
fn hook_coverage_names_no_hook_the_data_lacks() {
    let (db, referenced) = load();
    for id in &referenced {
        let def = db.get(id).unwrap();
        for (hook, _) in hook_coverage(id) {
            // `Code:...` names behaviour that lives in another class (Cruelty is read by
            // Vulnerable, Setup Strike inherits Temporary Strength), not in an override.
            if hook.starts_with("Code:") {
                continue;
            }
            assert!(
                def.overrides.iter().any(|o| o == hook),
                "{id} lists {hook}, which powers.json does not override"
            );
        }
    }
}
