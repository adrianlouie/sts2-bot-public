//! The acceptance test of step 4.3d: every relic with a hook that fires in a fight is either
//! modelled or pinned in `PENDING` with the plan step that owns it. Each of 4.3d1 to 4.3d3 shrinks
//! the list; a patch that adds a relic, or gives one a new hook, fails here until someone reads the
//! decompiled class.

use std::collections::BTreeSet;
use std::path::Path;

use sts2_sim::relic::{OUT_OF_COMBAT_HOOKS, RelicDb, relic_hook_coverage};

/// Relics whose behaviour lives in another class, found by grepping the decompiled code for relic
/// class names outside `Models.Relics` (the data's `overrides` cannot show these, as with Cruelty
/// for powers). Refresh by grep after a patch.
const CODE_ELSEWHERE: &[&str] = &[
    "PAPER_PHROG",
    "PAPER_KRANE",
    "CHEMICAL_X",
    "UNCEASING_TOP",
    "PAELS_EYE",
    "WHISPERING_EARRING",
    "HISTORY_COURSE",
    "MUSIC_BOX",
    "HELICAL_DART",
    "REPTILE_TRINKET",
    "BOUND_PHYLACTERY",
];

/// Pools the game does not offer (retired or fallback relics).
const SKIPPED_POOLS: &[&str] = &["DEPRECATED_RELIC_POOL", "FALLBACK_RELIC_POOL"];

/// Relics not modelled yet, with the step that owns each.
const PENDING: &[(&str, &str)] = &[
    ("BIG_HAT", "4.7g3"),
    ("BONE_FLUTE", "4.7g3"),
    ("BOOKMARK", "4.7g3"),
    ("BOOK_REPAIR_KNIFE", "4.7g3"),
    ("BOUND_PHYLACTERY", "4.7g1"),
    ("BYRDPIP", "4.7g1"),
    ("CRACKED_CORE", "4.7e3"),
    ("DATA_DISK", "4.7e3"),
    ("DIVINE_DESTINY", "4.7f1"),
    ("DIVINE_RIGHT", "4.7f3"),
    ("EMOTION_CHIP", "4.7e3"),
    ("FENCING_MANUAL", "4.7f3"),
    ("FUNERARY_MASK", "4.7g3"),
    ("GALACTIC_DUST", "4.7f3"),
    ("GOLD_PLATED_CABLES", "4.7e3"),
    ("HELICAL_DART", "4.7d3"),
    ("INFUSED_CORE", "4.7e1"),
    ("IVORY_TILE", "4.7g3"),
    ("LUNAR_PASTRY", "4.7f3"),
    ("METRONOME", "4.7e3"),
    ("MINI_REGENT", "4.7f3"),
    ("NINJA_SCROLL", "4.7d3"),
    ("ORANGE_DOUGH", "4.7f3"),
    ("PHYLACTERY_UNBOUND", "4.7g1"),
    ("POWER_CELL", "4.7e3"),
    ("REGALITE", "4.7f3"),
    ("RING_OF_THE_SNAKE", "4.7d3"),
    ("RUNIC_CAPACITOR", "4.7e3"),
    ("SNECKO_SKULL", "4.7d3"),
    ("SYMBIOTIC_VIRUS", "4.7e3"),
    ("TINGSHA", "4.7d3"),
    ("TOUGH_BANDAGES", "4.7d3"),
    ("TWISTED_FUNNEL", "4.7d3"),
    ("UNDYING_SIGIL", "4.7g3"),
    ("VITRUVIAN_MINION", "4.7f3"),
];

fn load() -> RelicDb {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1/relics.json");
    RelicDb::load(&path).unwrap()
}

fn is_unmodelled(db: &RelicDb, id: &str) -> bool {
    let def = db.get(id).unwrap();
    let coverage = relic_hook_coverage(id);
    let hook_missing = def
        .overrides
        .iter()
        .filter(|o| !OUT_OF_COMBAT_HOOKS.contains(&o.as_str()))
        .any(|o| !coverage.iter().any(|(name, _)| name == o));
    let code_missing =
        CODE_ELSEWHERE.contains(&id) && !coverage.iter().any(|(name, _)| name.starts_with("Code:"));
    hook_missing || code_missing
}

#[test]
fn every_relic_is_modelled_or_pending() {
    let db = load();
    let unmodelled: BTreeSet<String> = db
        .iter()
        .filter(|d| !SKIPPED_POOLS.contains(&d.pool.as_str()))
        .filter(|d| is_unmodelled(&db, &d.id))
        .map(|d| d.id.clone())
        .collect();
    let pinned: BTreeSet<String> = PENDING.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(unmodelled, pinned, "the list of unmodelled relics changed");
}

#[test]
fn relics_read_by_other_classes_exist_and_are_modelled_or_pending() {
    let db = load();
    for id in CODE_ELSEWHERE {
        db.get(id)
            .unwrap_or_else(|_| panic!("{id} is not in the data"));
        let modelled = relic_hook_coverage(id)
            .iter()
            .any(|(name, _)| name.starts_with("Code:"));
        let pending = PENDING.iter().any(|(p, _)| p == id);
        assert!(modelled != pending, "{id} must be modelled xor pending");
    }
}

#[test]
fn relic_hook_coverage_names_only_overridden_hooks() {
    let db = load();
    for def in db.iter() {
        for (hook, _) in relic_hook_coverage(&def.id) {
            // `Code:Class` names behaviour another class reads off the relic.
            if hook.starts_with("Code:") {
                continue;
            }
            assert!(
                def.overrides.iter().any(|o| o == hook),
                "{} lists {hook}, which relics.json does not override",
                def.id
            );
        }
    }
}

#[test]
fn pending_list_has_no_stale_entries() {
    let db = load();
    let steps = [
        "4.3d1", "4.3d2a", "4.3d2b", "4.3d2c", "4.3d3a", "4.3d3b", "4.3d3c", "4.3d3d", "4.3d3e",
        "4.3d4a", "4.3d4d", "4.4", "4.7d3", "4.7e1", "4.7e3", "4.7f1", "4.7f3", "4.7g1", "4.7g3",
    ];
    for (id, step) in PENDING {
        db.get(id)
            .unwrap_or_else(|_| panic!("{id} is not in the data"));
        assert!(steps.contains(step), "{id} names unknown step {step}");
        assert!(is_unmodelled(&db, id), "{id} is modelled now: drop it");
    }
}

#[test]
fn nothing_is_pending_for_step_4_4() {
    // 4.4a models Bronze Scales, the one relic that waited for monsters to attack. The 35 left are
    // 4.7's (other characters' relics).
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.4")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.4: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3e() {
    // 4.3e models enchantments, and with them Mystic Lighter. A patch that makes a relic unmodelled
    // needs a person to read the class, not a quiet new entry here.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3e")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3e: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d4a() {
    // 4.3d4a models the potion belt and the four relics that wait for it; Delicate Frond needs
    // potion generation and moved to 4.3d4d.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d4a")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d4a: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d1() {
    // 4.3d1 models the relic machinery, the Ironclad pool and the Common relics, and the three the
    // old 4.3d markers named. A patch that makes one of them unmodelled needs a person to
    // read the class, not a quiet new entry here.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d1")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d1: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d2a() {
    // 4.3d2a models the turn-start, energy, draw and room relics; the three that act outside a
    // fight are `NoEffect`. A patch that makes one unmodelled needs a person to read the class.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d2a")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d2a: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d2b() {
    // 4.3d2b models the damage, block and HP relics. Mystic Lighter moved to 4.3e because the sim
    // has no enchantments. A patch that makes one unmodelled needs a person to read the class.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d2b")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d2b: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d2c() {
    // 4.3d2c models the card-play counter and exhaust relics. A patch that makes one unmodelled
    // needs a person to read the class, not a quiet new entry here.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d2c")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d2c: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d3a() {
    // 4.3d3a models Black Blood and Chosen Cheese; the other 15 are `NoEffect` for run step 6.2.
    // A patch that makes one unmodelled needs a person to read the class.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d3a")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d3a: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d3c() {
    // 4.3d3c models the turn start, draw and block relics; `Big Mushroom`'s pickup half is out of
    // combat. A patch that makes one unmodelled needs a person to read the class.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d3c")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d3c: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d3b() {
    // 4.3d3b models the combat start and max energy relics; what only acts on the run (map,
    // rewards, rest sites) is `NoEffect` for run step 6.2. A patch that makes one unmodelled
    // needs a person to read the class.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d3b")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d3b: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d3d() {
    // 4.3d3d models the card play, damage and block relics; Pael's Eye and Whispering Earring (an
    // extra turn and a first turn played by Vakuu) moved to 4.3d3e. A patch that makes one
    // unmodelled needs a person to read the class.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d3d")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d3d: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d3e() {
    // 4.3d3e models the turn structure relics: Pael's Eye (an extra player turn) and Whispering
    // Earring (Vakuu plays the first turn). A patch that makes one unmodelled needs a person to
    // read the class.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d3e")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d3e: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_3d4d() {
    // 4.3d4d models Delicate Frond, which fills the belt with generated potions.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.3d4d")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.3d4d: {owned:?}");
}
