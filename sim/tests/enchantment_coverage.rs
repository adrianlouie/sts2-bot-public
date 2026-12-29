//! The acceptance test of step 4.3e: every enchantment with a hook that fires in a fight is either
//! modelled or pinned in `PENDING` with the plan step that owns it. Each build commit of 4.3e
//! shrinks the list; a patch that adds an enchantment, or gives one a new hook, fails here until
//! someone reads the decompiled class (`Models/Enchantments`).

use std::collections::BTreeSet;
use std::path::Path;

use sts2_sim::enchantment::{EnchantmentDb, enchantment_hook_coverage};

/// Enchantments whose behaviour lives in another class, found by grepping the decompiled code for
/// enchantment class names outside `Models.Enchantments` (the data's `overrides` cannot show these).
/// Events, relics and the rest site apply enchantments out of combat (step 6.2); the one combat
/// reader is Thieving Hopper, which refuses a card that is already `Imbued` (`ThievingHopper.cs:33-68`)
/// and waits for step 4.4. Refresh by grep after a patch.
const CODE_ELSEWHERE: &[(&str, &str)] = &[("IMBUED", "4.4")];

/// Enchantments not modelled yet, with the step that owns each.
const PENDING: &[(&str, &str)] = &[];

fn load() -> EnchantmentDb {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1/enchantments.json");
    EnchantmentDb::load(&path).unwrap()
}

fn is_unmodelled(db: &EnchantmentDb, id: &str) -> bool {
    let coverage = enchantment_hook_coverage(id);
    db.get(id)
        .unwrap()
        .overrides
        .iter()
        .any(|o| !coverage.iter().any(|(name, _)| name == o))
}

#[test]
fn every_enchantment_is_modelled_or_pending() {
    let db = load();
    let unmodelled: BTreeSet<String> = db
        .iter()
        .filter(|d| is_unmodelled(&db, &d.id))
        .map(|d| d.id.clone())
        .collect();
    let pinned: BTreeSet<String> = PENDING.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(
        unmodelled, pinned,
        "the list of unmodelled enchantments changed"
    );
}

#[test]
fn the_game_has_twenty_three_enchantments_and_two_have_no_hooks() {
    // Clone is a rest-site option that other code applies; the deprecated one is a placeholder.
    // Neither has behaviour in a fight, which the coverage rule relies on.
    let db = load();
    assert_eq!(db.iter().count(), 23);
    for id in ["CLONE", "DEPRECATED_ENCHANTMENT"] {
        assert!(
            db.get(id).unwrap().overrides.is_empty(),
            "{id} has a hook now"
        );
    }
    assert!(db.get("DEPRECATED_ENCHANTMENT").unwrap().deprecated);
}

#[test]
fn enchantment_hook_coverage_names_only_overridden_hooks() {
    let db = load();
    for def in db.iter() {
        for (hook, _) in enchantment_hook_coverage(&def.id) {
            assert!(
                def.overrides.iter().any(|o| o == hook),
                "{} lists {hook}, which enchantments.json does not override",
                def.id
            );
        }
    }
}

#[test]
fn enchantments_read_by_other_classes_exist() {
    let db = load();
    for (id, step) in CODE_ELSEWHERE {
        db.get(id)
            .unwrap_or_else(|_| panic!("{id} is not in the data"));
        assert!(
            ["4.4", "6.2"].contains(step),
            "{id} names unknown step {step}"
        );
    }
}

#[test]
fn pending_list_has_no_stale_entries() {
    let db = load();
    for (id, step) in PENDING {
        db.get(id)
            .unwrap_or_else(|_| panic!("{id} is not in the data"));
        assert_eq!(*step, "4.3e", "{id} names unknown step {step}");
        assert!(is_unmodelled(&db, id), "{id} is modelled now: drop it");
    }
}

#[test]
fn nothing_is_pending_for_step_4_3e() {
    // 4.3e models every in-combat hook of the 23 enchantments. A patch that adds one needs a person
    // to read the class, not a quiet new entry in `PENDING`.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3e")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3e: {owned:?}");
}
