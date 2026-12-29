//! Step 4.5a acceptance: a sim fight built from the mod's snapshot of a live fight opens exactly
//! like the real one: the same hand, the same draw order, the same monsters with the same HP and
//! first moves. The fixtures are real Ironclad fights recorded on v0.111.1 by
//! `bot.tools.record_fights`; expected values come from the game's own state, never the sim.

use std::path::{Path, PathBuf};

use sts2_sim::replay::{self, Dbs, Fight, SlotMap, VERSION, view_of_logged, view_of_sim};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn fight_files() -> Vec<PathBuf> {
    let dir = root().join("tests/fixtures").join(VERSION).join("fights");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{dir:?}: {e}"))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
}

fn fights() -> Vec<(String, Fight)> {
    fight_files()
        .into_iter()
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, replay::load(&p).unwrap())
        })
        .collect()
}

#[test]
fn every_recorded_fight_starts_with_the_logged_hand_and_intents() {
    let dbs = Dbs::load(&root()).unwrap();
    let asserted = replay::asserted_groups(&root()).unwrap();
    let mut failures = Vec::new();
    for (name, fight) in fights() {
        // A group the sim does not model yet (steps 4.7b onward) cannot open like the game.
        if !asserted.groups.contains(&fight.group()) {
            continue;
        }
        let mut combat = match replay::setup(&fight, &dbs) {
            Ok(c) => c,
            Err(e) => {
                failures.push(format!("{name}: not replayable: {e}"));
                continue;
            }
        };
        combat.start_turn();
        let game = view_of_logged(&fight.steps[0].state)
            .expect("first step is a combat state")
            .core();
        let sim = view_of_sim(&combat, &SlotMap::of(&fight)).core();
        if sim != game {
            failures.push(format!("{name}:\n  game {game:?}\n  sim  {sim:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn fixtures_are_tagged_v0_111_1_with_their_character() {
    let all = fights();
    assert!(!all.is_empty(), "no fight fixtures");
    for (name, fight) in &all {
        assert_eq!(fight.game_version, VERSION, "{name}");
        assert_eq!(fight.snapshot.game_version, VERSION, "{name}");
        assert_eq!(fight.character, fight.snapshot.player.character, "{name}");
        assert!(fight.act >= 1, "{name}");
        assert!(!fight.steps.is_empty(), "{name} has no steps");
    }
}

#[test]
fn setup_refuses_a_character_the_data_lacks() {
    let dbs = Dbs::load(&root()).unwrap();
    let mut fight = fights().remove(0).1;
    fight.snapshot.player.character = "WATCHER".to_string();
    let Err(err) = replay::setup(&fight, &dbs) else {
        panic!("a fight of a character the data lacks was built");
    };
    assert!(err.to_string().contains("WATCHER"), "{err}");
}

#[test]
fn a_fixture_of_another_game_version_is_refused() {
    let file = fight_files().remove(0);
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replacen(VERSION, "v0.113.1", 1);
    let dir = std::env::temp_dir().join("sts2_sim_replay_version_test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("other.json");
    std::fs::write(&path, text).unwrap();
    assert!(matches!(
        replay::load(&path),
        Err(replay::ReplayError::Version { .. })
    ));
}

#[test]
fn a_wrong_shuffle_state_makes_the_opening_differ_so_the_comparison_can_fail() {
    let dbs = Dbs::load(&root()).unwrap();
    let (_, mut fight) = fights().remove(0);
    let logged = view_of_logged(&fight.steps[0].state).unwrap();
    fight.snapshot.rngs.get_mut("shuffle").unwrap().state[0] = "12345".to_string();
    let mut combat = replay::setup(&fight, &dbs).unwrap();
    combat.start_turn();
    let sim = view_of_sim(&combat, &SlotMap::of(&fight)).core();
    assert_ne!((sim.hand, sim.draw), (logged.hand, logged.draw));
}
