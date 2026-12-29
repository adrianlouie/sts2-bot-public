//! Behaviour tests of step 4.4c2: the Two-Tailed Rat's lambda weights and counters, the Gremlin
//! Merc's Surprise, Thievery and Heist, the Fat Gremlin's escape and the Sneaky Gremlin. Expected
//! numbers are worked out by hand from the decompiled monster and power classes named in each
//! test, never read back from the sim.

mod common;

use common::monster_rig::*;
use sts2_sim::combat::{Combat, FightState, MonsterSpawn, PlayError};
use sts2_sim::monster::IntentKind;
use sts2_sim::rng::Rng;

const RAT: &str = "TWO_TAILED_RAT";
const CALL: &str = "CALL_FOR_BACKUP_MOVE";
const STRIKES: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];
const RAT_SLOTS: [&str; 5] = ["first", "second", "third", "fourth", "fifth"];

const SURPRISE: &str = "SURPRISE_POWER";
const THIEVERY: &str = "THIEVERY_POWER";
const HEIST: &str = "HEIST_POWER";

/// A Gremlin Merc alone in the room, the player holding `gold`.
fn merc_with_gold(gold: u32) -> Combat {
    build_seeded(&[MonsterSpawn::new("GREMLIN_MERC")], &[], 0, SEED).with_gold(gold)
}

/// A Fat Gremlin holding Strength (a power it should lose) beside a Sneaky Gremlin.
fn fat_and_sneaky() -> Combat {
    let mut c = build_seeded(
        &[
            MonsterSpawn::new("FAT_GREMLIN"),
            MonsterSpawn::new("SNEAKY_GREMLIN"),
        ],
        &[],
        0,
        SEED,
    );
    c.apply_enemy_power(0, STRENGTH, 2);
    c
}

/// One rat in the third slot with no turns left before it may summon, on a seed.
fn rat_ready_to_summon(seed: u64) -> Combat {
    build_seeded(
        &[MonsterSpawn::new(RAT)
            .in_slot("third")
            .with_flag("TurnsUntilSummonable", 0)],
        &RAT_SLOTS,
        0,
        seed,
    )
}

/// `RandomBranchState.GetNextState` over the weights, on the `monster_ai` stream of `seed`:
/// `NextFloat(sum)`, then each weight taken off until it reaches 0.
fn pick(seed: u64, weights: &[f32]) -> usize {
    let sum = weights.iter().map(|w| f64::from(*w)).sum::<f64>() as f32;
    let mut num = Rng::new(seed, "monster_ai").next_float_max(sum);
    for (i, w) in weights.iter().enumerate() {
        num -= w;
        if num <= 0.0 {
            return i;
        }
    }
    panic!("no branch picked");
}

const RAT_MOVES: [&str; 4] = [
    "SCRATCH_MOVE",
    "DISEASE_BITE_MOVE",
    "SCREECH_MOVE",
    "CALL_FOR_BACKUP_MOVE",
];

#[test]
fn a_one_twelfth_weight_in_the_toml_is_the_games_float() {
    // `TwoTailedRat.GenerateMoveStateMachine`: `1f / 12f`.
    assert_eq!(0.083_333_336_f64 as f32, 1.0_f32 / 12.0);
}

#[test]
fn rat_weights_switch_on_can_summon_and_match_a_mirrored_roll() {
    // `CanSummon` false (TurnsUntilSummonable 2): 1, 1, 1 and 0 for Call For Backup. True: 1/12 each
    // and 0.75. The first roll is `NextFloat(sum)` on `monster_ai` with an empty log.
    let mut called = 0;
    for seed in 0..60 {
        let waiting = build_seeded(
            &[MonsterSpawn::new(RAT).in_slot("third")],
            &RAT_SLOTS,
            0,
            seed,
        );
        let want = RAT_MOVES[pick(seed, &[1.0, 1.0, 1.0, 0.0])];
        assert_eq!(
            waiting.next_move(0),
            Some(want),
            "seed {seed}, cannot summon"
        );
        assert_ne!(waiting.next_move(0), Some("CALL_FOR_BACKUP_MOVE"));

        let ready = rat_ready_to_summon(seed);
        let w = 1.0_f32 / 12.0;
        let want = RAT_MOVES[pick(seed, &[w, w, w, 0.75])];
        assert_eq!(ready.next_move(0), Some(want), "seed {seed}, can summon");
        called += usize::from(want == "CALL_FOR_BACKUP_MOVE");
    }
    assert!(
        called > 20,
        "0.75 of 1.0 should win most rolls, got {called}"
    );
}

#[test]
fn call_for_backup_fills_the_last_free_slot_and_sets_every_rats_count_to_max_plus_one() {
    // `CallForBackup`: `Slots.LastOrDefault(free)`, so with only "third" taken the new rat takes
    // "fifth", behind it, not "first" in front. Then every rat's count is `max(count + 1)`.
    let seed = (0..200)
        .find(|&s| rat_ready_to_summon(s).next_move(0) == Some("CALL_FOR_BACKUP_MOVE"))
        .expect("some seed rolls the call");
    let mut c = rat_ready_to_summon(seed);
    let hp = c.player().hp;
    c.end_turn().unwrap();
    assert_eq!(
        c.player().hp,
        hp,
        "the call does no damage, and the new rat does not act yet"
    );
    assert_eq!(
        c.enemy_order(),
        &[0, 1],
        "the new rat stands behind the first"
    );
    assert_eq!(c.monster_id(1), Some(RAT));
    assert_eq!(c.monster_flag(0, "CallForBackupCount"), Some(1));
    assert_eq!(c.monster_flag(1, "CallForBackupCount"), Some(1));
    // A rat the call summoned starts on RAND with two turns to wait (`StarterMoveIndex` -1).
    assert_eq!(c.monster_flag(1, "StarterMoveIndex"), Some(-1));
    assert_eq!(c.monster_flag(1, "TurnsUntilSummonable"), Some(2));
    assert!(c.unmodelled().is_empty(), "{:?}", c.unmodelled());
}

#[test]
fn the_fat_gremlin_flees_on_its_second_turn_without_dying() {
    // `FatGremlin`: SPAWNED_MOVE (a stun that does nothing), then FLEE_MOVE, which calls
    // `CreatureCmd.Escape`: powers gone with no hook, out of `Enemies`, into `EscapedCreatures`.
    let mut c = fat_and_sneaky();
    assert_eq!(c.next_move(0), Some("SPAWNED_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.next_move(0), Some("FLEE_MOVE"));
    assert!(c.escaped().is_empty() && c.in_room(0));
    let hp = c.enemies()[0].hp;
    c.end_turn().unwrap();
    assert_eq!(c.escaped(), &[0]);
    assert_eq!(c.enemy_order(), &[1]);
    assert!(!c.in_room(0));
    assert_eq!(c.enemies()[0].hp, hp, "it left alive");
    assert!(c.enemies()[0].powers.is_empty(), "its powers went silently");
    assert_eq!(
        c.state(),
        FightState::Ongoing,
        "the Sneaky Gremlin is still there"
    );
    assert!(c.unmodelled().is_empty(), "{:?}", c.unmodelled());
}

#[test]
fn an_escaped_monster_shows_no_move_or_intent() {
    let mut c = fat_and_sneaky();
    c.end_turn().unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.next_move(0), None);
    assert!(c.intents(0).is_empty());
    assert_eq!(c.next_move(1), Some("TACKLE_MOVE"));
}

#[test]
fn an_escaped_gremlin_is_not_a_target_for_a_card() {
    // The bot may hold the index it had before the creature left: `enemies` never shrinks, so the
    // play is refused by the room, not by a death.
    let mut c = fat_and_sneaky();
    c.end_turn().unwrap();
    c.end_turn().unwrap();
    c.set_energy(10);
    let at = c
        .pile_ids(sts2_sim::pile::PileKind::Hand)
        .iter()
        .position(|id| *id == "STRIKE_IRONCLAD")
        .expect("a Strike is in the hand");
    assert_eq!(c.play(at, Some(0)), Err(PlayError::InvalidTarget));
    assert!(strike(&mut c, 1) > 0, "the other gremlin is still hit");
}

#[test]
fn the_fight_is_won_when_the_last_primary_enemy_escapes() {
    // `CombatManager.IsCombatEnding`: no living primary enemy is left in `Enemies`.
    let mut c = build_seeded(&[MonsterSpawn::new("FAT_GREMLIN")], &[], 0, SEED);
    c.end_turn().unwrap();
    assert_eq!(c.state(), FightState::Ongoing);
    c.end_turn().unwrap();
    assert_eq!(c.state(), FightState::Won);
    assert_eq!(c.escaped(), &[0]);
}

#[test]
fn the_merc_steals_up_to_twenty_gold_after_each_attack_and_never_below_zero() {
    // `GremlinMerc` A0: Gimme 7 x2, Double Smash 6 x2 and Weak 2, Hehe 8 and Strength 2, then Gimme
    // again at 7 + 2 = 9 x2. `ThieveryPower.Steal` after each attack: `min(20, gold)`.
    let mut c = merc_with_gold(25);
    assert_eq!(c.enemies()[0].power(THIEVERY), 20);
    let mut hp = c.player().hp;
    c.end_turn().unwrap();
    assert_eq!(hp - c.player().hp, 14);
    assert_eq!((c.gold(), c.gold_stolen()), (5, 20));
    assert_eq!(c.enemies()[0].power_instance(THIEVERY).unwrap().counter, 20);
    hp = c.player().hp;
    c.end_turn().unwrap();
    assert_eq!(hp - c.player().hp, 12);
    assert_eq!(
        (c.gold(), c.gold_stolen()),
        (0, 25),
        "only 5 were left to take"
    );
    assert_eq!(c.player().power(WEAK), 2, "the Weak comes after the steal");
    hp = c.player().hp;
    c.end_turn().unwrap();
    assert_eq!(hp - c.player().hp, 8);
    assert_eq!(
        (c.gold(), c.gold_stolen()),
        (0, 25),
        "no gold, nothing to steal"
    );
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
    hp = c.player().hp;
    c.end_turn().unwrap();
    assert_eq!(hp - c.player().hp, 18);
    assert_eq!(c.enemies()[0].power_instance(THIEVERY).unwrap().counter, 25);
    assert!(c.unmodelled().is_empty(), "{:?}", c.unmodelled());
}

#[test]
fn a_merc_steals_nothing_from_a_player_with_no_gold() {
    let mut c = merc_with_gold(0);
    c.end_turn().unwrap();
    assert_eq!((c.gold(), c.gold_stolen()), (0, 0));
    assert_eq!(c.enemies()[0].power_instance(THIEVERY).unwrap().counter, 0);
}

#[test]
fn killing_a_gremlin_holding_heist_returns_the_gold_and_escaping_does_not() {
    // `HeistPower.BeforeDeath`: the stolen gold comes back as an extra reward when its owner is
    // killed. `CreatureCmd.Escape` runs no death hook, so a Fat Gremlin that flees keeps it.
    let mut killed = fat_and_sneaky();
    killed.apply_enemy_power(0, HEIST, 12);
    while !killed.enemies()[0].is_dead() {
        strike(&mut killed, 0);
    }
    assert_eq!(killed.gold_returned(), 12);
    assert_eq!(
        killed.gold(),
        0,
        "the reward is paid after the fight, not into the gold"
    );

    let mut fled = fat_and_sneaky();
    fled.apply_enemy_power(0, HEIST, 12);
    fled.end_turn().unwrap();
    fled.end_turn().unwrap();
    assert_eq!(fled.escaped(), &[0]);
    assert_eq!(fled.gold_returned(), 0);
}

#[test]
fn killing_the_merc_spawns_sneaky_then_fat_and_the_fight_goes_on() {
    // `SurprisePower.AfterDeath`: Heist on the Fat Gremlin for the gold stolen, then
    // `Add<SneakyGremlin>("sneaky")`, then `Add(fat)`; the Merc's own powers go after that.
    let mut c = merc_with_gold(25);
    c.end_turn().unwrap();
    assert_eq!(c.gold(), 5, "Gimme stole 20");
    c.enemies_mut()[0].hp = 1;
    strike(&mut c, 0);
    assert!(c.enemies()[0].is_dead());
    assert_eq!(
        c.enemy_order(),
        &[1, 2],
        "the Merc left, Sneaky stands before Fat"
    );
    assert_eq!(c.monster_id(1), Some("SNEAKY_GREMLIN"));
    assert_eq!(c.monster_id(2), Some("FAT_GREMLIN"));
    assert_eq!(c.enemies()[2].power(HEIST), 20);
    assert_eq!(c.enemies()[1].power(HEIST), 0);
    assert_eq!(c.enemies()[0].power(SURPRISE), 0);
    assert_eq!(c.state(), FightState::Ongoing);
    // Killed on the player's side, so both are rolled at once: SPAWNED_MOVE first.
    assert_eq!(c.next_move(1), Some("SPAWNED_MOVE"));
    assert_eq!(c.next_move(2), Some("SPAWNED_MOVE"));
    assert!(c.unmodelled().is_empty(), "{:?}", c.unmodelled());
}

#[test]
fn no_heist_when_nothing_was_stolen() {
    // `PowerCmd.Apply` returns on an amount of 0.
    let mut c = merc_with_gold(0);
    c.enemies_mut()[0].hp = 1;
    strike(&mut c, 0);
    assert_eq!(c.enemy_order(), &[1, 2]);
    assert_eq!(c.enemies()[2].power(HEIST), 0);
}

#[test]
fn spawned_gremlin_hp_rolls_fat_before_sneaky_on_niche() {
    // `CreateCreature(fat)` rolls first, then `Add<Sneaky>` rolls, both unique against the room,
    // which holds only the Merc: the Fat Gremlin is not in `Enemies` yet.
    let mut c = merc_with_gold(0);
    let mut mirror = Rng::new(SEED, "niche");
    let merc = mirror.next_unique_in_range(47, 49, &[]);
    let fat = mirror.next_unique_in_range(13, 17, &[merc]) as u32;
    let sneaky = mirror.next_unique_in_range(10, 14, &[merc]) as u32;
    c.enemies_mut()[0].hp = 1;
    strike(&mut c, 0);
    assert_eq!(c.enemies()[2].max_hp, fat);
    assert_eq!(c.enemies()[1].max_hp, sneaky);
}

#[test]
fn gremlins_spawned_on_the_enemy_turn_wait_a_turn() {
    // The Merc dies on the enemy side (Thorns on the player would do it); `SpawnedThisTurn` keeps
    // the newcomers from acting, and they are not rolled until the next player turn.
    let mut c = merc_with_gold(0);
    c.enemies_mut()[0].hp = 1;
    c.apply_player_power(THORNS, 3);
    let hp = c.player().hp;
    c.end_turn().unwrap();
    assert!(
        c.enemies()[0].is_dead(),
        "Gimme's first hit kills the Merc through Thorns"
    );
    assert_eq!(c.enemy_order(), &[1, 2]);
    assert_eq!(
        hp - c.player().hp,
        7,
        "one hit landed, nothing from the newcomers"
    );
    assert_eq!(
        c.next_move(1),
        Some("SPAWNED_MOVE"),
        "announced, not yet performed"
    );
    // The next enemy turn performs SPAWNED_MOVE, and the roll after it moves on.
    c.end_turn().unwrap();
    assert_eq!(c.next_move(1), Some("TACKLE_MOVE"));
    assert_eq!(c.next_move(2), Some("FLEE_MOVE"));
}

#[test]
fn a_lone_minion_holding_surprise_keeps_the_fight_going() {
    // `Hook.ShouldStopCombatFromEnding`: Eye With Teeth is a minion, so alone it would end the
    // fight; with Surprise on it the combat is not ending.
    let mut c = build_fight(
        &[MonsterSpawn::new("EYE_WITH_TEETH").in_slot("illusion")],
        &["illusion", "fogmog"],
        0,
        &[("STRIKE_IRONCLAD", 0); 10],
        &[],
        false,
    );
    assert_eq!(c.state(), FightState::Won, "a lone minion is no enemy");
    c.apply_enemy_power(0, SURPRISE, 1);
    assert_eq!(c.state(), FightState::Ongoing);
}

/// Three rats in the third to fifth slots, as `TwoTailedRatsNormal.GenerateMonsters` fields them,
/// with the starter moves in rotation from `first`.
fn three_rats(first: i32, ascension: u8) -> Combat {
    let rat = |slot: &str, offset: i32| {
        MonsterSpawn::new(RAT)
            .in_slot(slot)
            .with_flag("StarterMoveIndex", (first + offset) % 3)
    };
    build_seeded(
        &[rat("third", 0), rat("fourth", 1), rat("fifth", 2)],
        &RAT_SLOTS,
        ascension,
        SEED,
    )
}

fn attack_shown(c: &Combat, enemy: usize) -> Vec<(Option<u32>, u32)> {
    c.intents(enemy)
        .iter()
        .filter(|i| i.kind == IntentKind::Attack)
        .map(|i| (i.damage, i.hits))
        .collect()
}

#[test]
fn a_rat_opens_with_its_starter_move_and_a_summoned_rat_starts_on_rand() {
    // `TwoTailedRat.GenerateMoveStateMachine`: `StarterMoveIndex % 3` picks Scratch, Disease Bite
    // or Screech as the first state; -1 (a rat `CallForBackup` adds) starts on RAND.
    let c = three_rats(0, 0);
    assert_eq!(c.next_move(0), Some("SCRATCH_MOVE"));
    assert_eq!(c.next_move(1), Some("DISEASE_BITE_MOVE"));
    assert_eq!(c.next_move(2), Some("SCREECH_MOVE"));
    assert_eq!(attack_shown(&c, 0), [(Some(8), 1)]);
    assert_eq!(attack_shown(&c, 1), [(Some(6), 1)]);
    assert!(c.intents(2).iter().any(|i| i.kind == IntentKind::Debuff));
    let rotated = three_rats(2, 0);
    assert_eq!(rotated.next_move(0), Some("SCREECH_MOVE"));
    assert_eq!(rotated.next_move(1), Some("SCRATCH_MOVE"));
    // The summoned rat's start is pinned in the call test: `StarterMoveIndex` -1, two turns to wait.
}

#[test]
fn rat_damage_rises_at_ascension_nine() {
    // `ScratchDamage` 8 to 9 and `DiseaseBiteDamage` 6 to 7 at `DeadlyEnemies`; HP is 18 to 22 from
    // `ToughEnemies` (8).
    let c = three_rats(0, 9);
    assert_eq!(attack_shown(&c, 0), [(Some(9), 1)]);
    assert_eq!(attack_shown(&c, 1), [(Some(7), 1)]);
    let tough = three_rats(0, 8);
    assert_eq!(attack_shown(&tough, 0), [(Some(8), 1)]);
    assert!(
        tough
            .enemies()
            .iter()
            .all(|e| (18..=22).contains(&e.max_hp))
    );
}

#[test]
fn a_rat_cannot_call_for_backup_until_two_other_moves_took_turns_off() {
    // `TurnsUntilSummonable` starts at 2 and Scratch, Bite and Screech each take one off; Call For
    // Backup is possible only at 0.
    let mut third_calls = 0;
    for seed in 0..60 {
        let mut c = build_seeded(
            &[MonsterSpawn::new(RAT)
                .in_slot("third")
                .with_flag("StarterMoveIndex", 0)],
            &RAT_SLOTS,
            0,
            seed,
        );
        assert_eq!(c.monster_flag(0, "TurnsUntilSummonable"), Some(2));
        c.end_turn().unwrap();
        assert_eq!(c.monster_flag(0, "TurnsUntilSummonable"), Some(1));
        assert_ne!(
            c.next_move(0),
            Some(CALL),
            "seed {seed}: one turn still to wait"
        );
        c.end_turn().unwrap();
        assert_eq!(c.monster_flag(0, "TurnsUntilSummonable"), Some(0));
        third_calls += usize::from(c.next_move(0) == Some(CALL));
    }
    assert!(third_calls > 0, "at 0 the call is the likeliest roll");
}

#[test]
fn a_rat_does_not_call_for_backup_while_another_rat_announces_it() {
    // `CanSummon` reads each other rat's `NextMove`; the rolls go in slot order, so the first rat
    // to announce the call stops the next one.
    let (mut first_only, mut second_only) = (0, 0);
    for seed in 0..80 {
        let ready = |slot: &str| {
            MonsterSpawn::new(RAT)
                .in_slot(slot)
                .with_flag("TurnsUntilSummonable", 0)
        };
        let c = build_seeded(&[ready("third"), ready("fourth")], &RAT_SLOTS, 0, seed);
        let (a, b) = (c.next_move(0) == Some(CALL), c.next_move(1) == Some(CALL));
        assert!(!(a && b), "seed {seed}: both rats announce the call");
        first_only += usize::from(a);
        second_only += usize::from(b);
    }
    assert!(first_only > 0 && second_only > 0, "each can be the caller");
}

#[test]
fn rats_stop_calling_for_backup_after_three_calls_or_when_no_slot_is_free() {
    // `_callForBackupLimit` is 3 (two calls so far still allow one more), and `GetNextSlot` must
    // find a free slot.
    let ready = |calls: i32| {
        MonsterSpawn::new(RAT)
            .in_slot("third")
            .with_flag("TurnsUntilSummonable", 0)
            .with_flag("CallForBackupCount", calls)
    };
    let mut two_calls_allowed = 0;
    for seed in 0..60 {
        let spent = build_seeded(&[ready(3)], &RAT_SLOTS, 0, seed);
        assert_ne!(
            spent.next_move(0),
            Some(CALL),
            "seed {seed}: three calls made"
        );
        let full = build_seeded(&[ready(0)], &["third"], 0, seed);
        assert_ne!(full.next_move(0), Some(CALL), "seed {seed}: no free slot");
        let two = build_seeded(&[ready(2)], &RAT_SLOTS, 0, seed);
        two_calls_allowed += usize::from(two.next_move(0) == Some(CALL));
    }
    assert!(two_calls_allowed > 0);
}

fn merc_exp(m: &str) -> Exp {
    // `GremlinMerc` at Ascension 0.
    match m {
        "GIMME_MOVE" => Exp {
            hits: vec![7, 7],
            ..Default::default()
        },
        "DOUBLE_SMASH_MOVE" => Exp {
            hits: vec![6, 6],
            player: Some((WEAK, 2)),
            ..Default::default()
        },
        "HEHE_MOVE" => Exp {
            hits: vec![8],
            own: Some((STRENGTH, 2)),
            ..Default::default()
        },
        other => panic!("unexpected move {other}"),
    }
}

#[test]
fn gremlin_merc_cycles_gimme_double_smash_hehe() {
    let moves = run_checked("GREMLIN_MERC", SEED, 6, merc_exp);
    assert_eq!(
        moves,
        [
            "GIMME_MOVE",
            "DOUBLE_SMASH_MOVE",
            "HEHE_MOVE",
            "GIMME_MOVE",
            "DOUBLE_SMASH_MOVE",
            "HEHE_MOVE"
        ]
    );
}

#[test]
fn gremlin_merc_damage_rises_at_ascension_eight() {
    // The Merc scales at `ToughEnemies` (8), not `DeadlyEnemies`: Gimme 8, Double Smash 7, Hehe 9,
    // and 51 to 53 HP.
    let mut c = build_seeded(&[MonsterSpawn::new("GREMLIN_MERC")], &[], 8, SEED);
    assert!((51..=53).contains(&c.enemies()[0].max_hp));
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(attack_shown(&c, 0));
        c.end_turn().unwrap();
    }
    assert_eq!(seen[0], [(Some(8), 2)]);
    assert_eq!(seen[1], [(Some(7), 2)]);
    assert_eq!(seen[2], [(Some(9), 1)]);
}

#[test]
fn a_sneaky_gremlin_wakes_up_then_tackles_every_turn() {
    fn exp(m: &str) -> Exp {
        match m {
            "SPAWNED_MOVE" => Exp::default(),
            "TACKLE_MOVE" => Exp {
                hits: vec![9],
                ..Default::default()
            },
            other => panic!("unexpected move {other}"),
        }
    }
    let moves = run_checked("SNEAKY_GREMLIN", SEED, 4, exp);
    assert_eq!(
        moves,
        ["SPAWNED_MOVE", "TACKLE_MOVE", "TACKLE_MOVE", "TACKLE_MOVE"]
    );
    // `TackleDamage` is 10 from `DeadlyEnemies` (9).
    let mut nine = build_seeded(&[MonsterSpawn::new("SNEAKY_GREMLIN")], &[], 9, SEED);
    nine.end_turn().unwrap();
    assert_eq!(attack_shown(&nine, 0), [(Some(10), 1)]);
}

#[test]
fn gremlin_horn_hears_a_kill_but_not_an_escape() {
    // `GremlinHorn.AfterDeath` rewards a death; `CreatureCmd.Escape` runs no death hook.
    let spawns = [
        MonsterSpawn::new("FAT_GREMLIN"),
        MonsterSpawn::new("SNEAKY_GREMLIN"),
    ];
    let mut plain = build_fight(&spawns, &[], 0, &STRIKES, &[], false);
    let mut horned = build_fight(&spawns, &[], 0, &STRIKES, &["GREMLIN_HORN"], false);
    for c in [&mut plain, &mut horned] {
        c.enemies_mut()[0].hp = 1;
        strike(c, 0);
    }
    assert_eq!(
        horned.energy(),
        plain.energy() + 1,
        "the kill pays one energy"
    );

    let mut plain = build_fight(&spawns, &[], 0, &STRIKES, &[], false);
    let mut horned = build_fight(&spawns, &[], 0, &STRIKES, &["GREMLIN_HORN"], false);
    for c in [&mut plain, &mut horned] {
        c.end_turn().unwrap();
        c.end_turn().unwrap();
        assert_eq!(c.escaped(), &[0]);
    }
    assert_eq!(horned.energy(), plain.energy(), "the escape pays nothing");
}
