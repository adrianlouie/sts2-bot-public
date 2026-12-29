//! The acceptance test of steps 4.4 and 4.7b: every monster of an encounter in any act, or of an
//! event fight, is either modelled or pinned in `PENDING` with the sub-step that owns it. Each of
//! 4.4a to 4.4e shrank the list to nothing for Act 1; 4.7a pinned the 57 monsters of Acts 2 and 3
//! and the event fights, and each of 4.7b1 to 4.7b5 shrinks it again. A patch that adds a monster
//! to any pool fails here until someone reads the decompiled class.
//!
//! The walk uses `possible_monsters`, not the lineups: five monsters only spawn mid-fight (Eye With
//! Teeth, Wriggler, Gas Bomb, Fat Gremlin, Sneaky Gremlin) and the plan counts them too.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;
use sts2_sim::card::CardDb;
use sts2_sim::monster::{
    MonsterCond, MonsterDb, MonsterEffectDb, MonsterStatus, monster_hook_coverage,
};
use sts2_sim::power::{PowerDb, hook_coverage};

/// Monsters not modelled yet, with the sub-step that owns each. There is
/// no Act 4 in v0.111.1: `acts.json` has Overgrowth and Underdocks (Act 1), Hive (2) and Glory (3).
const PENDING: &[(&str, &str)] = &[
    // 4.7b1a: Hive weak and normal fights with plain mechanics; 4.7b1b: the stun, hatch and theft family.
    ("BOWLBUG_ROCK", "4.7b1b"),
    ("OVICOPTER", "4.7b1b"),
    ("SLUMBERING_BEETLE", "4.7b1b"),
    ("THIEVING_HOPPER", "4.7b1b"),
    ("TOUGH_EGG", "4.7b1b"),
    ("TUNNELER", "4.7b1b"),
    // 4.7b2: Hive elites and bosses.
    ("CRUSHER", "4.7b2"),
    ("DECIMILLIPEDE_SEGMENT_BACK", "4.7b2"),
    ("DECIMILLIPEDE_SEGMENT_FRONT", "4.7b2"),
    ("DECIMILLIPEDE_SEGMENT_MIDDLE", "4.7b2"),
    ("ENTOMANCER", "4.7b2"),
    ("INFESTED_PRISM", "4.7b2"),
    ("KNOWLEDGE_DEMON", "4.7b2"),
    ("ROCKET", "4.7b2"),
    ("THE_INSATIABLE", "4.7b2"),
    // 4.7b3: Glory weak and normal fights.
    ("AXEBOT", "4.7b3"),
    ("DEVOTED_SCULPTOR", "4.7b3"),
    ("FABRICATOR", "4.7b3"),
    ("FROG_KNIGHT", "4.7b3"),
    ("GLOBE_HEAD", "4.7b3"),
    ("GUARDBOT", "4.7b3"),
    ("LIVING_SHIELD", "4.7b3"),
    ("NOISEBOT", "4.7b3"),
    ("OWL_MAGISTRATE", "4.7b3"),
    ("SCROLL_OF_BITING", "4.7b3"),
    ("SLIMED_BERSERKER", "4.7b3"),
    ("STABBOT", "4.7b3"),
    ("THE_FORGOTTEN", "4.7b3"),
    ("THE_LOST", "4.7b3"),
    ("TURRET_OPERATOR", "4.7b3"),
    ("ZAPBOT", "4.7b3"),
    // 4.7b4: Glory elites and bosses.
    ("AEONGLASS", "4.7b4"),
    ("FLAIL_KNIGHT", "4.7b4"),
    ("MAGI_KNIGHT", "4.7b4"),
    ("MECHA_KNIGHT", "4.7b4"),
    ("QUEEN", "4.7b4"),
    ("SOUL_NEXUS", "4.7b4"),
    ("SPECTRAL_KNIGHT", "4.7b4"),
    ("TEST_SUBJECT", "4.7b4"),
    ("TORCH_HEAD_AMALGAM", "4.7b4"),
    // 4.7b5: the monsters only event fights field.
    ("ARCHITECT", "4.7b5"),
    ("BATTLE_FRIEND_V1", "4.7b5"),
    ("BATTLE_FRIEND_V2", "4.7b5"),
    ("BATTLE_FRIEND_V3", "4.7b5"),
    ("FAKE_MERCHANT_MONSTER", "4.7b5"),
    ("MYSTERIOUS_KNIGHT", "4.7b5"),
];

const STEPS: &[&str] = &[
    "4.4c1", "4.4c2", "4.4d", "4.4e1", "4.4e2", "4.7b1a", "4.7b1b", "4.7b2", "4.7b3", "4.7b4",
    "4.7b5",
];

fn read(file: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../data/v0.111.1")
        .join(file);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Every monster any encounter can field or spawn, by id: the encounters of every act's pools and
/// the ones in no pool (event fights, and Tunneler's extra encounter). `possible_monsters`, not the
/// lineups, because some monsters only spawn mid-fight.
fn covered_monsters() -> BTreeSet<String> {
    read("encounters.json")["encounters"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|e| e["possible_monsters"].as_array().unwrap())
        .map(|m| m.as_str().unwrap().to_string())
        .collect()
}

struct Data {
    monsters: MonsterDb,
    powers: PowerDb,
    effects: MonsterEffectDb,
}

fn data() -> Data {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = root.join("../data/v0.111.1");
    let cards = CardDb::load(&dir.join("cards.json")).unwrap();
    let powers = PowerDb::load(&dir.join("powers.json")).unwrap();
    let monsters = MonsterDb::load(&dir.join("monsters.json")).unwrap();
    let effects = MonsterEffectDb::load(
        &root.join("effects/monsters.toml"),
        &monsters,
        &cards,
        &powers,
    )
    .unwrap();
    Data {
        monsters,
        powers,
        effects,
    }
}

/// True once a monster has a program for every move and a condition for every branch
/// (`MonsterEffectDb`'s loader checks both) and every hook its class overrides is in
/// `monster_hook_coverage`.
fn is_modelled(data: &Data, id: &str) -> bool {
    let covered = monster_hook_coverage(id);
    let def = data.monsters.get(id).unwrap();
    data.effects.status(id) == MonsterStatus::Simulated
        && def
            .overrides
            .iter()
            .all(|hook| covered.iter().any(|(name, _)| name == hook))
}

#[test]
fn every_monster_of_an_act_or_event_fight_is_modelled_or_pending() {
    let data = data();
    let unmodelled: BTreeSet<String> = covered_monsters()
        .into_iter()
        .filter(|id| !is_modelled(&data, id))
        .collect();
    let pinned: BTreeSet<String> = PENDING.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(
        unmodelled, pinned,
        "the list of unmodelled monsters changed"
    );
}

#[test]
fn pending_list_has_no_stale_entries() {
    let data = data();
    let mut seen = BTreeSet::new();
    for (id, step) in PENDING {
        data.monsters
            .get(id)
            .unwrap_or_else(|_| panic!("{id} is not in monsters.json"));
        assert!(STEPS.contains(step), "{id} names unknown step {step}");
        assert!(seen.insert(*id), "{id} is pinned twice");
        assert!(!is_modelled(&data, id), "{id} is modelled now: drop it");
    }
}

#[test]
fn pending_names_only_4_7b_sub_steps() {
    // A monster a 4.7b sub-step cannot finish is re-pinned to a later 4.7b sub-step, not dropped
    // silently; Act 1 is done, so no 4.4 pin is left.
    assert!(PENDING.iter().all(|(_, step)| step.starts_with("4.7b")));
}

#[test]
fn nothing_is_pending_for_step_4_7b1a() {
    // 4.7b1a models the Hive monsters that need only Hard To Kill, Tender, Curl Up, cards into
    // the hand and a buff for every teammate.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.7b1a")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.7b1a: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_4c1() {
    // 4.4c1 models the four monsters that need mid-fight spawns, removal after death, Minion and
    // Illusion: Fogmog with Eye With Teeth, and Living Fog with Gas Bomb.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.4c1")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.4c1: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_4e2() {
    // 4.4e2 models the last two Act 1 bosses: Ceremonial Beast (Plow, Ringing) and Waterfall Giant
    // (Steam Eruption's revive, DeathBlow intents), which emptied the list for Act 1.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.4e2")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.4e2: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_4e1() {
    // 4.4e1 models the Kin (Minion, StartsWithDance), Vantom (Slippery, Wounds), Soul Fysh
    // (Intangible, Beckon) and Lagavulin Matriarch (Asleep, the SLEEP_BRANCH power condition).
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.4e1")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.4e1: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_4d() {
    // 4.4d models the Act 1 elites: Bygone Effigy, Byrdonis, Phantasmal Gardener, Phrog Parasite,
    // Skulking Colony, Terror Eel and Wriggler.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.4d")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.4d: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_4c2() {
    // 4.4c2 models the rats and gremlins: Two-Tailed Rat (lambda weights, counters), Gremlin Merc
    // (Surprise, Thievery), Fat Gremlin (Heist, escape) and Sneaky Gremlin.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.4c2")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.4c2: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_4b() {
    // 4.4b models the 10 monsters that need a new monster power or a start-of-fight setup.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.4b")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.4b: {owned:?}");
}

#[test]
fn nothing_is_pending_for_step_4_4a() {
    // 4.4a models the engine and the 19 monsters that need no new power or lifecycle hook.
    let owned: Vec<&str> = PENDING
        .iter()
        .filter(|(_, step)| *step == "4.4a")
        .map(|(id, _)| *id)
        .collect();
    assert!(owned.is_empty(), "still pending for 4.4a: {owned:?}");
}

#[test]
fn every_power_a_modelled_monster_applies_has_its_hooks_modelled() {
    // The rule of `powers_coverage.rs`, for the powers `monsters.toml` applies: a power with a hook
    // the sim does not handle would act wrongly in a fight, so it fails here until it is read.
    let data = data();
    let applied = data.effects.referenced_powers();
    assert!(!applied.is_empty(), "the monsters apply powers");
    for id in applied {
        let def = data
            .powers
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
fn monster_hook_coverage_names_only_overridden_hooks() {
    let data = data();
    for def in data.monsters.iter() {
        for (hook, _) in monster_hook_coverage(&def.id) {
            assert!(
                def.overrides.iter().any(|o| o == hook),
                "{} lists {hook}, which monsters.json does not override",
                def.id
            );
        }
    }
}

#[test]
fn an_after_added_to_room_is_modelled_exactly_when_the_monster_has_a_setup_program() {
    // `AfterAddedToRoom` that only plays a sound or calls the base is `NoEffect`; one with effects
    // is `Modelled` and must come with a `setup` in `monsters.toml`, so neither a missing program
    // nor a program for a hook nobody listed can slip through.
    let data = data();
    for def in data.monsters.iter() {
        let Some(program) = data.effects.program(&def.id) else {
            continue;
        };
        let modelled = monster_hook_coverage(&def.id).iter().any(|(hook, status)| {
            *hook == "AfterAddedToRoom" && matches!(status, sts2_sim::power::HookStatus::Modelled)
        });
        assert_eq!(
            modelled,
            !program.setup.is_empty(),
            "{}: AfterAddedToRoom modelled = {modelled}, setup ops = {}",
            def.id,
            program.setup.len()
        );
    }
}

#[test]
fn every_slot_a_condition_names_is_a_slot_of_an_encounter_that_fields_the_monster() {
    // `PhantasmalGardener` and `Wriggler` pick their first move by `Creature.SlotName`. A slot
    // name the toml misspells, or one a patch renamed, would leave the node with no true branch.
    let data = data();
    let encounters = read("encounters.json");
    for id in covered_monsters() {
        let Some(program) = data.effects.program(&id) else {
            continue;
        };
        for (node, conds) in &program.conditions {
            for cond in conds {
                let MonsterCond::Slot(name) = cond else {
                    continue;
                };
                let found = encounters["encounters"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| {
                        e["possible_monsters"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|m| m.as_str() == Some(id.as_str()))
                            && e["slots"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|s| s.as_str() == Some(name.as_str()))
                    });
                assert!(found, "{id} {node}: no encounter has the slot {name}");
            }
        }
    }
}
