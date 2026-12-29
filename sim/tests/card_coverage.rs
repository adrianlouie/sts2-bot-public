//! The acceptance test of step 4.7a for cards: every playable card outside the Ironclad, status
//! and curse pools is either simulated or pinned with the sub-step of step 4.7 that owns it, so no
//! card goes unmodelled unnoticed once a fight of another character, or an event or shop, hands
//! it to a deck. Each sub-step of 4.7c to 4.7g shrinks the pins; a patch that adds a card fails
//! here until someone reads the decompiled class.
//!
//! "Playable" means the class overrides `OnPlay`: quest cards, and the monster tokens that are
//! only ever Unplayable, have no effect to model. Ironclad is `card_effects_ironclad.rs`, status
//! and curse cards are `status_curse_coverage.rs`.

use std::collections::BTreeSet;
use std::path::Path;

use sts2_sim::card::{CardDb, CardDef};
use sts2_sim::effect::{EffectDb, EffectStatus};

/// Pools another test owns, or that hold no playable card.
const OTHER_TESTS: &[&str] = &[
    "IRONCLAD_CARD_POOL",
    "STATUS_CARD_POOL",
    "CURSE_CARD_POOL",
    "QUEST_CARD_POOL",
    "DEPRECATED_CARD_POOL",
];

/// A whole pool not modelled yet, with the sub-step that owns it. The
/// letter alone (`4.7d`) names every sub-step of that character; its plan splits it when it starts.
const PENDING_POOLS: &[(&str, &str)] = &[
    ("COLORLESS_CARD_POOL", "4.7c1"),
    ("DEFECT_CARD_POOL", "4.7e"),
    ("EVENT_CARD_POOL", "4.7c2"),
    ("NECROBINDER_CARD_POOL", "4.7g"),
    ("REGENT_CARD_POOL", "4.7f"),
    ("SILENT_CARD_POOL", "4.7d"),
    ("TOKEN_CARD_POOL", "4.7c2"),
];

/// A card pinned on its own because the pool it sits in is not its character's: the tokens a
/// character's cards create. A card here overrides its pool's pin.
const PENDING_CARDS: &[(&str, &str)] = &[
    ("FUEL", "4.7e"),
    ("MINION_DIVE_BOMB", "4.7g"),
    ("MINION_SACRIFICE", "4.7g"),
    ("MINION_STRIKE", "4.7g"),
    ("SHIV", "4.7d"),
    ("SOUL", "4.7g"),
    ("SOVEREIGN_BLADE", "4.7f"),
    ("SWEEPING_GAZE", "4.7g"),
];

const STEPS: &[&str] = &["4.7c1", "4.7c2", "4.7d", "4.7e", "4.7f", "4.7g"];

fn load() -> (CardDb, EffectDb) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cards = CardDb::load(&root.join("../data/v0.111.1/cards.json")).unwrap();
    // Every card effect file, so a new character's file counts without an edit here.
    let mut files: Vec<_> = std::fs::read_dir(root.join("effects"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n == "monsters.toml" || n == "potions.toml")
        })
        .collect();
    files.sort();
    let refs: Vec<&Path> = files.iter().map(|p| p.as_path()).collect();
    let effects = EffectDb::load_all(&refs, &cards).unwrap();
    (cards, effects)
}

fn needs_program(def: &CardDef) -> bool {
    !OTHER_TESTS.contains(&def.pool.as_str()) && def.overrides.iter().any(|o| o == "OnPlay")
}

fn pin_of(def: &CardDef) -> Option<&'static str> {
    PENDING_CARDS
        .iter()
        .find(|(id, _)| *id == def.id)
        .or_else(|| PENDING_POOLS.iter().find(|(pool, _)| *pool == def.pool))
        .map(|(_, step)| *step)
}

fn simulated(cards: &CardDb, effects: &EffectDb, def: &CardDef) -> bool {
    matches!(
        effects.status(cards.idx(&def.id).unwrap()),
        EffectStatus::Simulated
    )
}

#[test]
fn every_card_is_simulated_or_pending() {
    let (cards, effects) = load();
    let mut unpinned = Vec::new();
    for i in 0..cards.len() as u32 {
        let def = cards.def(i);
        if needs_program(def) && !simulated(&cards, &effects, def) && pin_of(def).is_none() {
            unpinned.push(def.id.clone());
        }
    }
    assert!(
        unpinned.is_empty(),
        "{} cards have no program and no pin: {unpinned:?}",
        unpinned.len()
    );
}

#[test]
fn pending_list_has_no_stale_entries() {
    let (cards, effects) = load();
    let mut seen = BTreeSet::new();
    for (id, step) in PENDING_CARDS {
        let def = cards.def(
            cards
                .idx(id)
                .unwrap_or_else(|_| panic!("{id} is not a card")),
        );
        assert!(STEPS.contains(step), "{id} names unknown step {step}");
        assert!(seen.insert(*id), "{id} is pinned twice");
        assert!(needs_program(def), "{id} has no OnPlay: drop its pin");
        assert!(
            !simulated(&cards, &effects, def),
            "{id} is simulated now: drop its pin"
        );
    }
    for (pool, step) in PENDING_POOLS {
        assert!(STEPS.contains(step), "{pool} names unknown step {step}");
        let open = (0..cards.len() as u32)
            .map(|i| cards.def(i))
            .any(|d| d.pool == *pool && needs_program(d) && !simulated(&cards, &effects, d));
        assert!(open, "every card of {pool} is simulated now: drop its pin");
    }
}

#[test]
fn pending_names_only_4_7_sub_steps() {
    assert!(
        PENDING_POOLS
            .iter()
            .chain(PENDING_CARDS)
            .all(|(_, step)| step.starts_with("4.7"))
    );
}

#[test]
fn the_characters_pools_are_the_ones_that_are_pinned() {
    // A pool the walk covers but nobody pinned would fail `every_card_is_simulated_or_pending` only
    // while it holds an unprogrammed card; this names the five characters' pools so a patch that
    // renames one is caught on its own.
    let (cards, _) = load();
    for (pool, character) in [
        ("SILENT_CARD_POOL", "SILENT"),
        ("DEFECT_CARD_POOL", "DEFECT"),
        ("REGENT_CARD_POOL", "REGENT"),
        ("NECROBINDER_CARD_POOL", "NECROBINDER"),
    ] {
        assert_eq!(cards.character_pool(character).unwrap(), pool);
        assert!(PENDING_POOLS.iter().any(|(p, _)| *p == pool), "{pool}");
    }
}
