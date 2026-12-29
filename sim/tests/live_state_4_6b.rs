//! Step 4.6b acceptance: every player-turn state of the recorded fights rebuilds into a sim fight
//! (`live::from_live_state`) that shows what the game showed, with the draw pile as a multiset
//! because its order is shuffled from the caller's seed, and the rebuilt fight then steps. Expected
//! values come from the game's own logged state, never from the sim.

use std::path::Path;

use serde_json::Value;
use sts2_sim::card::Cost;
use sts2_sim::live::from_live_state;
use sts2_sim::pile::PileKind;
use sts2_sim::replay::{self, Dbs, diff, view_of_logged, view_of_sim};

const SEED: u64 = 7;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// A state the rebuild can take: the player's play phase, no card screen open, with a debug block.
fn rebuildable(state: &Value) -> bool {
    let battle = &state["battle"];
    battle["turn"] == "player"
        && battle["is_play_phase"] == true
        && state["player"]["debug"].is_object()
        && ["hand_select", "card_select", "bundle_select"]
            .iter()
            .all(|k| state.get(*k).is_none())
}

#[test]
fn every_player_turn_state_rebuilds_to_the_logged_view_and_then_steps() {
    let dbs = Dbs::load(root()).unwrap();
    let asserted = replay::asserted_groups(root()).unwrap();
    let (mut failures, mut rebuilt) = (Vec::new(), 0);
    for path in replay::fixture_files(root()) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let fight = replay::load(&path).unwrap();
        // A group the sim does not model yet (steps 4.7b onward) cannot rebuild its states.
        if !asserted.groups.contains(&fight.group()) {
            continue;
        }
        for step in fight.steps.iter().filter(|s| rebuildable(&s.state)) {
            let (combat, map) = match from_live_state(&step.state, &fight.snapshot, SEED, &dbs) {
                Ok(built) => built,
                Err(e) => {
                    failures.push(format!("{name} step {}: {e}", step.step));
                    continue;
                }
            };
            let mut sim = view_of_sim(&combat, &map);
            let mut game = view_of_logged(&step.state).unwrap();
            sim.draw.sort();
            game.draw.sort();
            let diffs = diff(&sim, &game);
            if !diffs.is_empty() {
                failures.push(format!("{name} step {}: {}", step.step, diffs.join("; ")));
                continue;
            }
            let shown: Vec<Option<u32>> = step.state["player"]["hand"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["cost"].as_str().and_then(|t| t.parse().ok()))
                .collect();
            let costs: Vec<Option<u32>> = combat
                .pile(PileKind::Hand)
                .cards()
                .iter()
                .map(|c| match combat.cost(c) {
                    Cost::Energy(n) => Some(n),
                    _ => None,
                })
                .collect();
            // A card with no cost (a curse, a status) shows 0 in the game and `None` in the sim.
            let same = costs
                .iter()
                .zip(&shown)
                .all(|(sim, game)| sim.is_none() || sim == game);
            if !same {
                failures.push(format!(
                    "{name} step {}: hand costs sim {costs:?}, game {shown:?}",
                    step.step
                ));
                continue;
            }
            let mut stepped = combat.clone();
            if let Err(e) = stepped.end_turn() {
                failures.push(format!("{name} step {}: end_turn: {e}", step.step));
                continue;
            }
            rebuilt += 1;
        }
    }
    assert!(
        failures.is_empty(),
        "{} failed, {rebuilt} ok:\n{}",
        failures.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(rebuilt > 2000, "only {rebuilt} states were rebuilt");
}
