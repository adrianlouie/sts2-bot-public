//! Acceptance test of step 4.3c: every status and curse card is either modelled or deferred to a
//! named plan step. A patch that adds one, or gives one a new hook, fails here until a person reads
//! the decompiled class.

use std::collections::BTreeSet;
use std::path::Path;

use sts2_sim::card::{CardDb, CardType, Cost, Keyword};
use sts2_sim::combat::modelled_card_hooks;
use sts2_sim::effect::EffectDb;

/// Cards left for a later step, with the step that owns each: the monster-power tokens (Hive's Knowledge Demon and The Insatiable, 4.7b2), and
/// the cards that need gold or the run (6.2).
const DEFERRED: &[(&str, &str)] = &[
    (
        "SLOTH",
        "4.7b2: a token a monster move adds; its power limits plays",
    ),
    (
        "MIND_ROT",
        "4.7b2: a token a monster move adds; its power draws less",
    ),
    (
        "WASTE_AWAY",
        "4.7b2: a token a monster move adds; its power gives less energy",
    ),
    (
        "DISINTEGRATION",
        "4.7b2: a token a monster move adds; its power hurts at turn end",
    ),
    (
        "FRANTIC_ESCAPE",
        "4.7b2: its effect is on the Sandpit monster power",
    ),
    (
        "GUILTY",
        "6.2: leaves the deck after N combats, which needs the run",
    ),
    (
        "DEBT",
        "6.2: loses gold at turn end, and the sim has no gold",
    ),
];

/// Cards whose hooks are not modelled yet; each commit of step 4.3c empties some of it.
const PENDING: &[&str] = &[];

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn load() -> (CardDb, EffectDb) {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load_all(
        &[
            &root().join("effects/ironclad.toml"),
            &root().join("effects/status_curse.toml"),
        ],
        &cards,
    )
    .unwrap();
    (cards, effects)
}

fn is_deferred(id: &str) -> bool {
    DEFERRED.iter().any(|(d, _)| *d == id)
}

#[test]
fn every_status_and_curse_card_is_modelled_or_deferred() {
    let (cards, effects) = load();
    let mut unmodelled = BTreeSet::new();
    for idx in 0..cards.len() as u32 {
        let def = cards.def(idx);
        if !matches!(def.card_type, CardType::Status | CardType::Curse)
            || def.id == "DEPRECATED_CARD"
            || is_deferred(&def.id)
        {
            continue;
        }
        let modelled = modelled_card_hooks(&def.id);
        let missing_hook = def
            .overrides
            .iter()
            .filter(|o| !matches!(o.as_str(), "OnPlay" | "OnUpgrade"))
            .any(|o| !modelled.contains(&o.as_str()));
        let playable = !def.base.keywords.contains(&Keyword::Unplayable)
            && matches!(def.base.cost, Cost::Energy(_));
        let missing_program = playable && effects.program(idx, 0).is_none();
        assert!(
            !missing_program,
            "{} is playable and has no effect program in status_curse.toml",
            def.id
        );
        if missing_hook {
            unmodelled.insert(def.id.clone());
        }
    }
    let pinned: BTreeSet<String> = PENDING.iter().map(|s| s.to_string()).collect();
    assert_eq!(unmodelled, pinned, "the list of unmodelled cards changed");
}

#[test]
fn deferred_list_has_no_stale_entries() {
    let (cards, effects) = load();
    for (id, reason) in DEFERRED {
        let idx = cards
            .idx(id)
            .unwrap_or_else(|_| panic!("{id} is not in the data"));
        let def = cards.def(idx);
        assert!(
            matches!(def.card_type, CardType::Status | CardType::Curse),
            "{id} is not a status or curse"
        );
        assert!(
            modelled_card_hooks(id).is_empty(),
            "{id} is modelled now: drop it ({reason})"
        );
        assert!(
            effects.program(idx, 0).is_none(),
            "{id} has a program now: drop it ({reason})"
        );
    }
}

#[test]
fn modelled_hooks_name_only_hooks_the_card_overrides() {
    let (cards, _) = load();
    for idx in 0..cards.len() as u32 {
        let def = cards.def(idx);
        for hook in modelled_card_hooks(&def.id) {
            assert!(
                def.overrides.iter().any(|o| o == hook),
                "{} does not override {hook}",
                def.id
            );
        }
    }
}
