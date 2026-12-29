//! The sim's RNG, hashing and shuffles against vectors produced by the game's own code.
//!
//! The vectors come from `tools/RngVectors` run on the frozen v0.111.1 game, committed as
//! `tests/fixtures/v0.111.1/rng_vectors.json`. If a game patch changes the RNG, regenerate them and
//! these tests show what moved.

use serde_json::Value;
use sts2_sim::rng::{
    CombatRngs, Rng, RngError, SerializedRng, deterministic_hash, dotnet_sort_by, snake_case,
};

fn vectors() -> Value {
    let text = include_str!("fixtures/v0.111.1/rng_vectors.json");
    serde_json::from_str(text).expect("rng_vectors.json is valid JSON")
}

fn u64_of(v: &Value) -> u64 {
    v.as_str()
        .expect("u64 stored as string")
        .parse()
        .expect("u64")
}

#[test]
fn vectors_are_from_the_game_version_the_data_is() {
    assert_eq!(vectors()["game_version"], "v0.111.1");
}

#[test]
fn string_hash_matches_the_game_including_unicode_and_long_input() {
    for h in vectors()["hashes"].as_array().unwrap() {
        let input = match h["input"].as_str() {
            Some(s) => s.to_string(),
            None => "x".repeat(h["length"].as_u64().unwrap() as usize),
        };
        assert_eq!(
            deterministic_hash(&input),
            u64_of(&h["hash"]),
            "hash of {input:.20?}"
        );
    }
}

#[test]
fn snake_case_matches_the_game_for_every_run_stream_name() {
    for s in vectors()["snake_case"].as_array().unwrap() {
        assert_eq!(
            snake_case(s["input"].as_str().unwrap()),
            s["output"].as_str().unwrap()
        );
    }
}

#[test]
fn stream_values_match_the_game() {
    for stream in vectors()["streams"].as_array().unwrap() {
        let seed = u64_of(&stream["seed"]);
        let name = stream["name"].as_str().unwrap();
        for case in stream["next_int"].as_array().unwrap() {
            let max = case["max"].as_i64().unwrap() as i32;
            let mut rng = Rng::new(seed, name);
            for (i, want) in case["values"].as_array().unwrap().iter().enumerate() {
                assert_eq!(
                    i64::from(rng.next_int(max)),
                    want.as_i64().unwrap(),
                    "seed {seed} {name} next_int({max}) #{i}"
                );
            }
        }
        let mut ranged = Rng::new(seed, name);
        for (i, want) in stream["next_int_range_minus5_50"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(
                i64::from(ranged.next_int_range(-5, 50)),
                want.as_i64().unwrap(),
                "seed {seed} {name} next_int_range #{i}"
            );
        }
        let mut floats = Rng::new(seed, name);
        for (i, want) in stream["next_float_bits"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(
                floats.next_float().to_bits(),
                want.as_i64().unwrap() as i32 as u32,
                "seed {seed} {name} next_float #{i}"
            );
        }
        let mut bools = Rng::new(seed, name);
        for (i, want) in stream["next_bool"].as_array().unwrap().iter().enumerate() {
            assert_eq!(
                bools.next_bool(),
                want.as_bool().unwrap(),
                "seed {seed} {name} next_bool #{i}"
            );
        }
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

fn items(v: &Value) -> Vec<(String, i64)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["Id"].as_str().unwrap().to_string(),
                m["Upgrade"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn unstable_shuffle_matches_the_game() {
    for case in vectors()["shuffles"].as_array().unwrap() {
        let mut list = strings(&case["unstable_input"]);
        Rng::new(u64_of(&case["seed"]), case["name"].as_str().unwrap()).unstable_shuffle(&mut list);
        assert_eq!(list, strings(&case["unstable_output"]));
    }
}

#[test]
fn stable_shuffle_matches_the_game_and_ignores_the_starting_order() {
    for case in vectors()["shuffles"].as_array().unwrap() {
        let seed = u64_of(&case["seed"]);
        let name = case["name"].as_str().unwrap();
        let mut list = items(&case["stable_input"]);
        Rng::new(seed, name).stable_shuffle(&mut list);
        assert_eq!(list, items(&case["stable_output"]));

        let mut reversed = items(&case["stable_input"]);
        reversed.reverse();
        Rng::new(seed, name).stable_shuffle(&mut reversed);
        assert_eq!(reversed, list);
    }
}

type Tied = (String, i64, i64);

/// The vectors' tied piles as `(id, upgrade, tag)`: the order ignores the tag, so it shows where
/// the game's sort leaves equal copies.
fn tied_cases() -> Vec<(Value, Vec<Tied>)> {
    let cases = vectors()["tied_shuffles"].as_array().unwrap().clone();
    assert!(cases.len() >= 10, "the vectors hold tied piles");
    cases
        .into_iter()
        .map(|case| {
            let input = case["input"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    (
                        m["Id"].as_str().unwrap().to_string(),
                        m["Upgrade"].as_i64().unwrap(),
                        m["Tag"].as_i64().unwrap(),
                    )
                })
                .collect();
            (case, input)
        })
        .collect()
}

fn tags(items: &[Tied]) -> Vec<i64> {
    items.iter().map(|m| m.2).collect()
}

fn by_id_then_upgrade(a: &Tied, b: &Tied) -> std::cmp::Ordering {
    (a.0.as_str(), a.1).cmp(&(b.0.as_str(), b.1))
}

#[test]
fn dotnet_sort_leaves_tied_items_where_the_games_list_sort_does() {
    let mut sizes = Vec::new();
    for (case, mut list) in tied_cases() {
        sizes.push(list.len());
        dotnet_sort_by(&mut list, by_id_then_upgrade);
        let want: Vec<i64> = case["sorted_tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_i64().unwrap())
            .collect();
        assert_eq!(tags(&list), want, "sorting {} items", sizes.last().unwrap());
    }
    // The 16 and 17 boundary (insertion sort against introsort) is covered.
    assert!(sizes.contains(&16) && sizes.contains(&17) && sizes.contains(&60));
}

#[test]
fn stable_shuffle_keeps_the_games_order_of_tied_items() {
    for (case, mut list) in tied_cases() {
        let seed = u64_of(&case["seed"]);
        Rng::new(seed, case["name"].as_str().unwrap())
            .stable_shuffle_by(&mut list, by_id_then_upgrade);
        let want: Vec<i64> = case["shuffled_tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_i64().unwrap())
            .collect();
        assert_eq!(tags(&list), want, "shuffling {} items", list.len());
    }
}

#[test]
fn next_float_matches_the_game_for_combat_potion_generation() {
    // The stream potion generation draws its rarity roll from: the vectors must include it, or the
    // float test above would pass without ever touching it.
    let streams = vectors()["streams"].as_array().unwrap().clone();
    assert!(
        streams
            .iter()
            .any(|s| s["name"] == "combat_potion_generation" && s["next_float_bits"].is_array())
    );
}

#[test]
fn next_float_max_matches_the_game_on_the_monster_ai_stream() {
    // `RandomBranchState.GetNextState` draws `NextFloat(sum of weights)` on `monster_ai`, so the
    // stream must be among the vectors and every max, including ones that are not a power of two,
    // must agree bit for bit.
    let vectors = vectors();
    let streams = vectors["streams"].as_array().unwrap();
    assert!(streams.iter().any(|s| s["name"] == "monster_ai"));
    for stream in streams {
        let seed = u64_of(&stream["seed"]);
        let name = stream["name"].as_str().unwrap();
        for case in stream["next_float_max"].as_array().unwrap() {
            let max = f32::from_bits(case["max_bits"].as_i64().unwrap() as i32 as u32);
            let mut rng = Rng::new(seed, name);
            for (i, want) in case["values"].as_array().unwrap().iter().enumerate() {
                assert_eq!(
                    rng.next_float_max(max).to_bits(),
                    want.as_i64().unwrap() as i32 as u32,
                    "seed {seed} {name} next_float_max({max}) #{i}"
                );
            }
            assert_eq!(rng.counter(), 20, "each draw counts once");
        }
    }
}

#[test]
fn unique_monster_hp_matches_the_game_for_every_taken_set() {
    // `Creature.SetUniqueMonsterHpValue`: the .NET `HashSet<int>` enumerates a range minus
    // removals in ascending order, and `NextItem` indexes that order.
    let vectors = vectors();
    let cases = vectors["unique_hp"].as_array().unwrap();
    assert!(cases.len() >= 10, "the vectors cover several taken sets");
    for case in cases {
        let seed = u64_of(&case["seed"]);
        let name = case["name"].as_str().unwrap();
        let (min, max) = (
            case["min"].as_i64().unwrap() as i32,
            case["max"].as_i64().unwrap() as i32,
        );
        let others: Vec<i32> = case["others"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap() as i32)
            .collect();
        let mut rng = Rng::new(seed, name);
        for (i, want) in case["picks"].as_array().unwrap().iter().enumerate() {
            assert_eq!(
                i64::from(rng.next_unique_in_range(min, max, &others)),
                want.as_i64().unwrap(),
                "seed {seed} {name} {min}..={max} without {others:?} #{i}"
            );
        }
    }
}

fn serialized_of(case: &Value) -> SerializedRng {
    SerializedRng {
        counter: case["counter"].as_i64().unwrap() as i32,
        state: std::array::from_fn(|i| case["state"][i].as_str().unwrap().to_string()),
    }
}

#[test]
fn a_stream_loaded_from_the_games_serialized_state_continues_like_the_game() {
    for case in vectors()["serialized"].as_array().unwrap() {
        let mut loaded = serialized_of(case).to_rng().unwrap();
        let drawn: Vec<i64> = (0..10).map(|_| loaded.next_int(100) as i64).collect();
        let expected: Vec<i64> = case["next_int_100"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        assert_eq!(drawn, expected, "{} seed {}", case["name"], case["seed"]);
        assert_eq!(
            loaded.counter() as i64,
            case["counter_after"].as_i64().unwrap()
        );
    }
}

#[test]
fn the_sims_own_stream_reaches_the_state_the_game_serialized() {
    // The same draws on a fresh stream give the same words and counter, so the sim's counter rules
    // (every Next* call adds one) are the game's.
    for case in vectors()["serialized"].as_array().unwrap() {
        let mut own = Rng::new(u64_of(&case["seed"]), case["name"].as_str().unwrap());
        for _ in 0..case["ints"].as_u64().unwrap() {
            own.next_int(100);
        }
        for _ in 0..case["bools"].as_u64().unwrap() {
            own.next_bool();
        }
        for _ in 0..case["doubles"].as_u64().unwrap() {
            own.next_double();
        }
        assert_eq!(
            own,
            serialized_of(case).to_rng().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn combat_streams_from_a_snapshot_name_what_is_missing_or_malformed() {
    let mut rngs = std::collections::BTreeMap::new();
    assert_eq!(
        CombatRngs::from_game(&rngs).unwrap_err(),
        RngError::MissingStream("shuffle".to_string())
    );
    let bad = SerializedRng {
        counter: 0,
        state: ["1".into(), "2".into(), "3".into(), "-4".into()],
    };
    assert_eq!(
        bad.to_rng().unwrap_err(),
        RngError::BadState("-4".to_string())
    );
    rngs.insert("shuffle".to_string(), bad);
    assert!(CombatRngs::from_game(&rngs).is_err());
}
