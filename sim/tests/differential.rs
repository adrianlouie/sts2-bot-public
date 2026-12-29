//! The standing differential test (steps 4.5b, 4.5c2 and 4.7a): every recorded fight is stepped
//! through its logged actions in the sim, the sim is compared with the next logged state after
//! each one, and every divergence is listed with its fight and step in
//! `results/<version>/differential.txt`. The expected values come from the game's own logged
//! state, never the sim. Fights are judged by (character, act) group: each group named in
//! `tests/fixtures/<version>/asserted_groups.json` must agree on at least 99% of its comparisons
//! and build every fixture; the other groups are only reported. A sub-step of step 4.7 adds its
//! group to that file in the PR that first reaches the floor.

use std::path::{Path, PathBuf};

use sts2_sim::card::CardDb;
use sts2_sim::monster::{MonsterDb, MonsterEffectDb, MonsterStatus};
use sts2_sim::power::PowerDb;
use sts2_sim::replay::{self, Dbs, Fight, Group, GroupTotals, VERSION};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn fights() -> Vec<(String, Fight)> {
    replay::fixture_files(&root())
        .into_iter()
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let fight = replay::load(&p).unwrap();
            (name, fight)
        })
        .collect()
}

fn replay_all(dbs: &Dbs) -> replay::Replayed {
    replay::replay_fights(&fights(), dbs)
}

#[test]
fn every_asserted_group_agrees_on_at_least_99_percent_of_its_steps() {
    let dbs = Dbs::load(&root()).unwrap();
    let all = fights();
    assert!(!all.is_empty(), "no fight fixtures");
    let replayed = replay::replay_fights(&all, &dbs);
    let asserted = replay::asserted_groups(&root()).unwrap();
    let text = replay::render_report(&replayed, &asserted);

    for (name, fight) in &all {
        let Some(report) = replayed.reports.iter().find(|r| &r.name == name) else {
            assert!(
                replayed.not_built.iter().any(|n| &n.name == name),
                "{name} is neither replayed nor listed as not built"
            );
            continue;
        };
        let unknown = usize::from(fight.outcome == "unknown");
        assert_eq!(
            report.planned,
            1 + fight.steps.len() - unknown,
            "{name}: one comparison for the opening and one per action"
        );
        assert_eq!(
            report.compared + report.not_reached(),
            report.planned,
            "{name}"
        );
        match &report.divergence {
            None => assert_eq!(report.agreed, report.planned, "{name}"),
            Some(d) => {
                assert_eq!(
                    report.agreed + 1,
                    report.compared,
                    "{name}: stops at the first"
                );
                assert!(!d.diffs.is_empty(), "{name}: a divergence names its fields");
                assert!(
                    text.contains(name.as_str()),
                    "{name} is missing from the report"
                );
            }
        }
    }

    let dir = root().join("..").join("results").join(VERSION);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("differential.txt"), &text).unwrap();
    let totals = replay::group_totals(&replayed);
    for (group, t) in &totals {
        println!(
            "{} act {}: {} of {} steps, {} fights",
            group.character, group.act, t.agreed, t.planned, t.fights
        );
    }
    // The acceptance: every asserted group has enough fixtures, builds them all and agrees on 99%.
    let failures = replay::floor_failures(&totals, &asserted);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_fixture_names_a_known_character_and_an_act() {
    use std::collections::{BTreeMap, BTreeSet};
    let dbs = Dbs::load(&root()).unwrap();
    let acts: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("../data").join(VERSION).join("acts.json")).unwrap(),
    )
    .unwrap();
    // Which act id's encounter pools hold an encounter; event fights are in none.
    let act_id_of = |encounter: &str| -> Option<String> {
        acts["acts"].as_array().unwrap().iter().find_map(|a| {
            ["weak", "regular", "elite", "boss"]
                .iter()
                .any(|pool| {
                    a[*pool]
                        .as_array()
                        .is_some_and(|l| l.iter().any(|e| e == encounter))
                })
                .then(|| a["id"].as_str().unwrap().to_string())
        })
    };
    let mut numbers: BTreeMap<String, BTreeSet<u8>> = BTreeMap::new();
    for (name, fight) in fights() {
        assert_eq!(fight.character, fight.snapshot.player.character, "{name}");
        replay::pools_of(&fight.character, &dbs).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!((1..=3).contains(&fight.act), "{name}: act {}", fight.act);
        if let Some(id) = act_id_of(&fight.encounter_id) {
            numbers.entry(id).or_default().insert(fight.act);
        }
    }
    // The act number comes from the run, the act id from the data: they must agree, so a fixture
    // filed under the wrong act (or a schema 2 file that was not Act 1) is caught.
    for (id, found) in &numbers {
        assert_eq!(found.len(), 1, "act {id} is filed under acts {found:?}");
    }
}

#[test]
fn no_fight_is_refused_for_a_monster_the_sim_models() {
    // A fight can stay "Not built" for a card or a relic a later sub-step owns, but never for one
    // of its monsters once `monsters.toml` has a program for it: that would hide a regression in
    // the monster behind a report line that looks like the usual gap.
    let data = root().join("../data").join(VERSION);
    let cards = CardDb::load(&data.join("cards.json")).unwrap();
    let powers = PowerDb::load(&data.join("powers.json")).unwrap();
    let monsters = MonsterDb::load(&data.join("monsters.json")).unwrap();
    let effects = MonsterEffectDb::load(
        &root().join("effects/monsters.toml"),
        &monsters,
        &cards,
        &powers,
    )
    .unwrap();
    let dbs = Dbs::load(&root()).unwrap();
    let all = fights();
    let replayed = replay::replay_fights(&all, &dbs);
    for entry in &replayed.not_built {
        let (_, fight) = all.iter().find(|(name, _)| *name == entry.name).unwrap();
        for monster in &fight.snapshot.monsters {
            let modelled = matches!(effects.status(&monster.id), MonsterStatus::Simulated);
            assert!(
                !(modelled && entry.reason.contains(&monster.id)),
                "{} was refused for {}, which the sim models: {}",
                entry.name,
                monster.id,
                entry.reason
            );
        }
    }
}

#[test]
fn a_fight_the_sim_cannot_build_is_reported_and_counts_in_no_group() {
    let dbs = Dbs::load(&root()).unwrap();
    let (name, mut fight) = fights().remove(0);
    // A monster a later patch adds: the sim has no data for it, whatever sub-step is under way.
    fight.snapshot.monsters[0].id = "FUTURE_MONSTER".to_string();
    fight.act = 2;
    let replayed = replay::replay_fights(&[(name.clone(), fight)], &dbs);
    assert!(replayed.reports.is_empty());
    let [not_built] = replayed.not_built.as_slice() else {
        panic!("one fight, one entry: {:?}", replayed.not_built);
    };
    assert!(not_built.reason.contains("FUTURE_MONSTER"), "{not_built:?}");
    let group = Group {
        character: "IRONCLAD".to_string(),
        act: 2,
    };
    assert_eq!(not_built.group, group);
    let totals = replay::group_totals(&replayed);
    assert_eq!(
        totals[&group],
        GroupTotals {
            fights: 1,
            built: 0,
            planned: 0,
            agreed: 0
        }
    );
    let asserted = replay::asserted_groups(&root()).unwrap();
    let text = replay::render_report(&replayed, &asserted);
    assert!(text.contains("Not built"), "{text}");
    assert!(text.contains(&name), "{text}");
    assert!(text.contains("IRONCLAD act 2"), "{text}");
}

#[test]
fn a_logged_orb_star_or_pet_diverges_while_the_sim_models_none() {
    let dbs = Dbs::load(&root()).unwrap();
    for (key, value) in [
        ("orbs", serde_json::json!([])),
        ("orb_slots", 3.into()),
        ("stars", 0.into()),
        ("pets", serde_json::json!([])),
    ] {
        let (name, mut fight) = fights().remove(0);
        fight.steps[0].state["player"][key] = value;
        let report = replay::replay_fight(&name, &fight, &dbs).unwrap();
        let d = report.divergence.expect("the resource must be reported");
        assert_eq!(d.state, 0, "{key}");
        assert!(
            d.diffs
                .iter()
                .any(|l| l.starts_with(&format!("player.{key}: the sim models no"))),
            "{key}: {:?}",
            d.diffs
        );
    }
}

#[test]
fn every_fixture_was_recorded_after_the_action_queue_was_idle() {
    for (name, fight) in fights() {
        for (k, step) in fight.steps.iter().enumerate() {
            assert_eq!(
                step.state["actions_running"],
                serde_json::Value::Bool(false),
                "{name}: state {k} was logged while the game's actions were still running"
            );
        }
    }
}

#[test]
fn a_fixture_of_the_old_schema_is_refused() {
    let (name, _) = fights().into_iter().next().expect("a fixture");
    let path = root().join("tests/fixtures/v0.111.1/fights").join(&name);
    let mut raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    raw["schema"] = 1.into();
    let dir = std::env::temp_dir().join("sts2-sim-old-schema");
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join(&name);
    std::fs::write(&old, raw.to_string()).unwrap();
    let err = replay::load(&old).unwrap_err();
    assert!(err.to_string().contains("schema 1"), "{err}");
}

/// The first fixture rewritten by `edit` into a temp file, and what `replay::load` made of it.
fn load_edited(
    tag: &str,
    edit: impl FnOnce(&mut serde_json::Value),
) -> Result<Fight, replay::ReplayError> {
    let (name, _) = fights().into_iter().next().expect("a fixture");
    let path = root().join("tests/fixtures/v0.111.1/fights").join(&name);
    let mut raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    edit(&mut raw);
    let dir = std::env::temp_dir().join(format!("sts2-sim-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(&name);
    std::fs::write(&file, raw.to_string()).unwrap();
    replay::load(&file)
}

#[test]
fn a_schema_2_fixture_is_act_1() {
    // The 4.5c exporter let only Act 1 through, so a schema 2 file has no `act` and means Act 1.
    for (name, fight) in fights() {
        assert_eq!(fight.schema, 2, "{name}");
        assert_eq!(fight.act, 1, "{name}");
        assert_eq!(fight.group().act, 1, "{name}");
    }
}

#[test]
fn a_schema_3_fixture_names_its_act_and_one_without_it_is_refused() {
    let act2 = load_edited("act2", |raw| {
        raw["schema"] = 3.into();
        raw["act"] = 2.into();
    })
    .unwrap();
    let group = act2.group();
    assert_eq!((group.character.as_str(), group.act), ("IRONCLAD", 2));
    for (tag, act) in [("noact", None), ("act0", Some(0))] {
        let err = load_edited(tag, |raw| {
            raw["schema"] = 3.into();
            if let Some(a) = act {
                raw["act"] = a.into();
            }
        })
        .unwrap_err();
        assert!(err.to_string().contains("act"), "{err}");
    }
}

#[test]
fn a_doctored_logged_hp_is_caught_at_that_step() {
    let dbs = Dbs::load(&root()).unwrap();
    let (name, mut fight) = fights()
        .into_iter()
        .find(|(name, fight)| {
            replay::replay_fight(name, fight, &dbs)
                .unwrap()
                .divergence
                .is_none_or(|d| d.state > 3)
        })
        .expect("a fight that agrees through its fourth state");
    let hp = fight.steps[3].state["player"]["hp"].as_u64().unwrap();
    fight.steps[3].state["player"]["hp"] = (hp + 1).into();
    let report = replay::replay_fight(&name, &fight, &dbs).unwrap();
    let d = report.divergence.expect("the doctored state must diverge");
    assert_eq!(d.state, 3, "{name}");
    assert!(
        d.diffs.iter().any(|l| l.starts_with("player.hp")),
        "{:?}",
        d.diffs
    );
}

#[test]
fn a_mid_fight_spawn_maps_to_its_combat_id() {
    let dbs = Dbs::load(&root()).unwrap();
    // A fight where more enemies are logged over time than the snapshot started with: a summon.
    let found = fights().into_iter().find(|(_, fight)| {
        let start = fight.snapshot.monsters.len();
        fight.steps.iter().any(|s| {
            s.state["battle"]["enemies"]
                .as_array()
                .is_some_and(|e| e.len() > start)
        })
    });
    let Some((name, fight)) = found else {
        panic!("no recorded fight has a summon: record one (Gremlin Merc, Living Fog, Fogmog)");
    };
    let report = replay::replay_fight(&name, &fight, &dbs).unwrap();
    let logged_ids: std::collections::BTreeSet<u32> = fight
        .steps
        .iter()
        .flat_map(|s| {
            s.state["battle"]["enemies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| e["combat_id"].as_u64().map(|id| id as u32))
        })
        .collect();
    // The replay learned every logged id it reached; with no divergence it reached all of them.
    let learned: std::collections::BTreeSet<u32> = report.slot_keys.iter().copied().collect();
    if report.divergence.is_none() {
        assert_eq!(learned, logged_ids, "{name}");
    } else {
        assert!(learned.is_subset(&logged_ids), "{name}");
    }
}

#[test]
fn the_report_is_the_same_on_every_run() {
    let dbs = Dbs::load(&root()).unwrap();
    let asserted = replay::asserted_groups(&root()).unwrap();
    let first = replay::render_report(&replay_all(&dbs), &asserted);
    let second = replay::render_report(&replay_all(&dbs), &asserted);
    assert_eq!(first, second);
}

#[test]
fn an_ignored_card_select_click_is_not_replayed() {
    // Both fights drink a Skill or Power Potion whose first `select_card` the game ignored
    // (`changed: false`, the same three cards on screen); the agent clicked again.
    let dbs = Dbs::load(&root()).unwrap();
    for needle in ["f6-BYGONE_EFFIGY_ELITE", "f32-VANTOM_BOSS"] {
        let (name, fight) = fights()
            .into_iter()
            .find(|(name, _)| name.contains(needle))
            .expect("the fixture is recorded");
        let stuck = fight
            .steps
            .iter()
            .position(|s| !s.changed && s.action["action"] == "select_card")
            .expect("the fight holds an ignored click");
        let report = replay::replay_fight(&name, &fight, &dbs).unwrap();
        assert!(
            report
                .divergence
                .as_ref()
                .is_none_or(|d| d.state > stuck + 1),
            "{name}: {:?}",
            report.divergence
        );
    }
}
