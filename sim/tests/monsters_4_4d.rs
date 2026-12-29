//! Behaviour tests of step 4.4d: the Act 1 elites (Bygone Effigy, Byrdonis, Phantasmal Gardener,
//! Phrog Parasite, Skulking Colony, Terror Eel and Wriggler) and the powers they bring (Slow,
//! Territorial, Skittish, Hardened Shell, Shriek, Infested). Expected numbers are worked out by
//! hand from the decompiled monster and power classes named in each test, never read back from
//! the sim.
//!
//! The power tests run on a Mawler, whose first move (Claw) touches none of those powers, so a
//! power is applied to it directly and the test sees only that power.

mod common;

use common::monster_rig::*;
use sts2_sim::combat::{Combat, FightState, MonsterSpawn};
use sts2_sim::rng::Rng;

const SKITTISH: &str = "SKITTISH_POWER";
const VIGOR: &str = "VIGOR_POWER";
const SLOW: &str = "SLOW_POWER";
const TERRITORIAL: &str = "TERRITORIAL_POWER";
const HARDENED_SHELL: &str = "HARDENED_SHELL_POWER";

/// A Mawler alone in the room holding `power` and a player with 4 Strength, so a Strike does 10.
fn mawler_with(power: &str, amount: i32) -> Combat {
    let mut c = lone("MAWLER", SEED);
    c.apply_enemy_power(0, power, amount);
    c.apply_player_power(STRENGTH, 4);
    c
}

#[test]
fn slow_adds_ten_percent_per_card_played_and_resets_on_the_enemy_turn() {
    // `SlowPower`: `AfterCardPlayed` adds 1 to `SlowAmount`, a powered attack on its owner is
    // multiplied by `1 + 0.1 * SlowAmount`, and `AfterSideTurnStart` of its owner's side resets it.
    // The card being played has not been counted yet, so the first Strike does 10, then 11, 12, 13.
    let mut c = mawler_with(SLOW, 1);
    let dealt: Vec<u32> = (0..4).map(|_| strike(&mut c, 0)).collect();
    assert_eq!(dealt, [10, 11, 12, 13]);
    c.end_turn().unwrap();
    assert_eq!(strike(&mut c, 0), 10, "the count went back to 0");
}

#[test]
fn territorial_gives_its_owner_strength_at_the_end_of_each_enemy_turn() {
    // `TerritorialPower.AfterSideTurnEnd`: `Amount` Strength to its owner when its side's turn ends.
    let mut c = mawler_with(TERRITORIAL, 2);
    assert_eq!(c.enemies()[0].power(STRENGTH), 0);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(STRENGTH), 4);
}

#[test]
fn hardened_shell_caps_hp_loss_per_turn_and_resets_at_each_side_start() {
    // `HardenedShellPower`: `ModifyHpLostBeforeOstyLate` lets through `min(loss, 20 - lost this
    // turn)` and `BeforeSideTurnStart` resets the count at the start of either side. Three Strikes
    // of 10 on the player's turn: 10, 10, then 0. The cap applies to damage with no dealer too.
    let mut c = mawler_with(HARDENED_SHELL, 20);
    let dealt: Vec<u32> = (0..3).map(|_| strike(&mut c, 0)).collect();
    assert_eq!(dealt, [10, 10, 0]);
    // The player's side starts again: a fresh cap.
    c.end_turn().unwrap();
    assert_eq!(strike(&mut c, 0), 10);
}

#[test]
fn hardened_shell_resets_when_the_enemy_side_starts_too() {
    // Thorns hits back during the enemy side, after `BeforeSideTurnStart` reset the count the
    // player's Strikes ran up: Claw hits twice, Thorns 10 each time, so 20 gets through. Without the
    // reset only the 2 left of the cap would.
    let mut c = mawler_with(HARDENED_SHELL, 20);
    c.apply_player_power(THORNS, 10);
    for _ in 0..2 {
        strike(&mut c, 0);
    }
    assert_eq!(c.enemies()[0].power(HARDENED_SHELL), 20);
    let before = c.enemies()[0].hp;
    c.end_turn().unwrap();
    assert_eq!(before - c.enemies()[0].hp, 20);
}

/// A Mawler holding Skittish 6 against a hand of Twin Strikes (two hits of 5).
fn skittish_mawler() -> Combat {
    let deck = [("TWIN_STRIKE", 0); 10];
    let mut c = build_fight(&[MonsterSpawn::new("MAWLER")], &[], 0, &deck, &[], false);
    c.apply_enemy_power(0, SKITTISH, 6);
    c.set_energy(10);
    c
}

#[test]
fn skittish_blocks_once_per_turn_after_the_first_unblocked_card_hit() {
    // `SkittishPower.AfterAttack`: the card's first result for its owner took HP, so the owner gains
    // `Amount` block, once until the player's turn ends (`AfterSideTurnEnd`).
    let mut c = skittish_mawler();
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 72 - 10);
    assert_eq!(c.enemies()[0].block, 6);
    // The second Twin Strike meets the block: 6 of its 10 are absorbed, and no second block comes.
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 72 - 10 - 4);
    assert_eq!(c.enemies()[0].block, 0);
    c.end_turn().unwrap();
    c.set_energy(10);
    c.play(0, Some(0)).unwrap();
    assert_eq!(
        c.enemies()[0].block,
        6,
        "ready again on the next player turn"
    );
}

#[test]
fn skittish_reads_the_first_hit_of_a_multi_hit_card_and_gives_no_block_when_it_was_blocked() {
    // The class takes the first `DamageResult` of the attack for its owner: with 5 block the first
    // hit of 5 is fully absorbed (no HP lost), so the second hit, which does take HP, is ignored.
    let mut c = skittish_mawler();
    c.enemies_mut()[0].block = 5;
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 72 - 5);
    assert_eq!(c.enemies()[0].block, 0, "no Skittish block");
    // It did not spend the turn's one block: the next card's first hit takes HP and pays.
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].block, 6);
}

#[test]
fn skittish_does_not_trigger_on_damage_that_is_not_a_cards_attack() {
    // Thorns is `Unpowered` damage with no card source: no block.
    let mut c = skittish_mawler();
    c.apply_player_power(THORNS, 5);
    let before = c.enemies()[0].hp;
    c.end_turn().unwrap();
    assert!(c.enemies()[0].hp < before, "Thorns hit the Mawler");
    assert_eq!(c.enemies()[0].block, 0);
}

#[test]
fn a_monsters_vigor_adds_to_every_hit_of_its_attack_and_is_then_spent() {
    // `VigorPower`: `BeforeAttack` locks on, `ModifyDamageAdditive` adds `Amount` to each hit, and
    // `AfterAttack` takes the stacks back. Claw is 2 hits of 4 at A0: (4 + 6) x 2.
    let mut c = mawler_with(VIGOR, 6);
    let before = c.player().hp;
    c.end_turn().unwrap();
    assert_eq!(before - c.player().hp, 20);
    assert_eq!(c.enemies()[0].power(VIGOR), 0);
}

/// The HP the player lost in one `end_turn`.
fn hp_lost_in_a_turn(c: &mut Combat) -> u32 {
    let before = c.player().hp;
    c.end_turn().unwrap();
    before - c.player().hp
}

/// A lone monster at an Ascension, the player unable to die in a test.
fn lone_at(id: &str, ascension: u8) -> Combat {
    let mut c = fight_seeded(&[MonsterSpawn::new(id)], ascension, SEED).unwrap();
    c.player_mut().hp = 10_000;
    c
}

#[test]
fn bygone_effigy_sleeps_wakes_with_ten_strength_then_slashes() {
    // `BygoneEffigy`: Slow 1 from `AfterAddedToRoom`; SLEEP_MOVE, WAKE_MOVE (10 Strength), then
    // SLASHES_MOVE for `SlashDamage` (13, 15 from A9) every turn. HP 127, 132 from A8.
    for (ascension, hp, slash) in [(0, 127, 13), (8, 132, 13), (9, 132, 15)] {
        let mut c = lone_at("BYGONE_EFFIGY", ascension);
        assert_eq!(c.enemies()[0].max_hp, hp);
        assert_eq!(c.enemies()[0].power(SLOW), 1);
        assert_eq!(c.next_move(0), Some("SLEEP_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(c.next_move(0), Some("WAKE_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(c.enemies()[0].power(STRENGTH), 10);
        assert_eq!(c.next_move(0), Some("SLASHES_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), slash + 10);
        assert_eq!(hp_lost_in_a_turn(&mut c), slash + 10);
    }
}

#[test]
fn byrdonis_swoops_then_pecks_and_gains_strength_each_enemy_turn_end() {
    // `Byrdonis`: Territorial 1; Swoop (17, 19 from A9), Peck (3 x 3, 4 from A9), alternating.
    // Strength comes at each enemy turn end, so it counts from the second attack on.
    for (ascension, swoop, peck) in [(0, 17, 3), (9, 19, 4)] {
        let mut c = lone_at("BYRDONIS", ascension);
        assert_eq!(c.enemies()[0].power("TERRITORIAL_POWER"), 1);
        assert_eq!(c.next_move(0), Some("SWOOP_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), swoop);
        assert_eq!(c.next_move(0), Some("PECK_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 3 * (peck + 1));
        assert_eq!(hp_lost_in_a_turn(&mut c), swoop + 2);
        assert_eq!(hp_lost_in_a_turn(&mut c), 3 * (peck + 3));
    }
    let hp = lone_at("BYRDONIS", 0).enemies()[0].max_hp;
    assert!((81..=84).contains(&hp), "{hp}");
    assert_eq!(lone_at("BYRDONIS", 8).enemies()[0].max_hp, 90);
}

const GARDENER_SLOTS: [&str; 4] = ["first", "second", "third", "fourth"];

fn gardeners(ascension: u8) -> Combat {
    let spawns: Vec<MonsterSpawn> = GARDENER_SLOTS
        .iter()
        .map(|slot| MonsterSpawn::new("PHANTASMAL_GARDENER").in_slot(slot))
        .collect();
    build_fight(&spawns, &GARDENER_SLOTS, ascension, &STRIKES, &[], false)
}

const STRIKES: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];

#[test]
fn phantasmal_gardeners_open_by_slot_then_cycle() {
    // `PhantasmalGardener`: INIT_MOVE by slot (first Flail, second Bite, third Lash, fourth
    // Enlarge), then Bite -> Lash -> Flail -> Enlarge -> Bite. Flail is 1 x 3, Bite 5, Lash 7,
    // Enlarge gives 2 Strength (3 from A9) to the one that casts it.
    let mut c = gardeners(0);
    let moves = |c: &Combat| -> Vec<String> {
        (0..4)
            .map(|i| c.next_move(i).unwrap().to_string())
            .collect()
    };
    assert_eq!(
        moves(&c),
        ["FLAIL_MOVE", "BITE_MOVE", "LASH_MOVE", "ENLARGE_MOVE"]
    );
    for i in 0..4 {
        assert_eq!(c.enemies()[i].power("SKITTISH_POWER"), 6);
        assert!((26..=31).contains(&c.enemies()[i].max_hp));
    }
    assert_eq!(hp_lost_in_a_turn(&mut c), 3 + 5 + 7);
    assert_eq!(
        moves(&c),
        ["ENLARGE_MOVE", "LASH_MOVE", "FLAIL_MOVE", "BITE_MOVE"]
    );
    assert_eq!(c.enemies()[3].power(STRENGTH), 2);
    // Second turn: the Gardener that bit now lashes (7), the one that lashed flails (3 x 1), the
    // one that flailed enlarges, and the one that enlarged bites (5 + 2 Strength).
    assert_eq!(hp_lost_in_a_turn(&mut c), 7 + 3 + (5 + 2));
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
    assert_eq!(
        moves(&c),
        ["BITE_MOVE", "FLAIL_MOVE", "ENLARGE_MOVE", "LASH_MOVE"]
    );
}

#[test]
fn phantasmal_gardeners_skittish_and_enlarge_follow_the_ascension() {
    let c = gardeners(8);
    assert_eq!(c.enemies()[0].power("SKITTISH_POWER"), 7);
    let mut c = gardeners(9);
    assert_eq!(c.enemies()[0].power("SKITTISH_POWER"), 7);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[3].power(STRENGTH), 3);
}

#[test]
fn skulking_colony_cycles_zoom_zoom_inertia_stabs() {
    // `SkulkingColony`: Hardened Shell 20; ZOOM, ZOOM_2 (14, 16 from A9), INERTIA (9, 11, then 2
    // Strength, 4 from A9), PIERCING_STABS (7 x 2, 8 from A9). HP 75, 80 from A8.
    let mut c = lone_at("SKULKING_COLONY", 0);
    assert_eq!(c.enemies()[0].max_hp, 75);
    assert_eq!(c.enemies()[0].power(HARDENED_SHELL), 20);
    let mut seen = Vec::new();
    let mut lost = Vec::new();
    for _ in 0..5 {
        lost.push(hp_lost_in_a_turn(&mut c));
        seen.push(c.next_move(0).unwrap().to_string());
    }
    assert_eq!(lost, [14, 14, 9, 2 * (7 + 2), 14 + 2]);
    assert_eq!(
        seen,
        [
            "ZOOM_MOVE_2",
            "INERTIA_MOVE",
            "PIERCING_STABS_MOVE",
            "ZOOM_MOVE",
            "ZOOM_MOVE_2"
        ]
    );
    let mut c = lone_at("SKULKING_COLONY", 9);
    assert_eq!(c.enemies()[0].max_hp, 80);
    hp_lost_in_a_turn(&mut c);
    hp_lost_in_a_turn(&mut c);
    assert_eq!(hp_lost_in_a_turn(&mut c), 11);
    assert_eq!(c.enemies()[0].power(STRENGTH), 4);
}

#[test]
fn terror_eel_thrash_gives_vigor_spent_by_the_next_crash() {
    // `TerrorEel`: Crash (16, 18 from A9), Thrash (3 x 3, 4 from A9, then 6 Vigor on itself), and
    // round again. The Vigor Thrash gives is spent by the next Crash and not by the Thrash.
    let mut c = lone_at("TERROR_EEL", 0);
    assert_eq!(c.enemies()[0].max_hp, 140);
    assert_eq!(c.enemies()[0].power("SHRIEK_POWER"), 70);
    assert_eq!(hp_lost_in_a_turn(&mut c), 16);
    assert_eq!(c.next_move(0), Some("THRASH_MOVE"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 9);
    assert_eq!(c.enemies()[0].power(VIGOR), 6);
    assert_eq!(hp_lost_in_a_turn(&mut c), 16 + 6);
    assert_eq!(c.enemies()[0].power(VIGOR), 0);
    assert_eq!(hp_lost_in_a_turn(&mut c), 9);
    let mut c = lone_at("TERROR_EEL", 9);
    assert_eq!(c.enemies()[0].max_hp, 150);
    assert_eq!(c.enemies()[0].power("SHRIEK_POWER"), 75);
    assert_eq!(hp_lost_in_a_turn(&mut c), 18);
    assert_eq!(hp_lost_in_a_turn(&mut c), 12);
}

#[test]
fn shriek_stuns_into_terror_once_hp_falls_to_its_amount_then_is_gone() {
    // `ShriekPower.AfterDamageReceived`: a hit that leaves the Eel at 70 HP or less stuns it into
    // TERROR_MOVE (the announced Crash is skipped) and removes the power. The stunned turn does
    // nothing, Terror gives the player 99 Vulnerable, and Crash follows.
    let mut c = lone_at("TERROR_EEL", 0);
    c.apply_player_power(STRENGTH, 4);
    assert_eq!(strike(&mut c, 0), 10);
    assert_eq!(
        c.enemies()[0].power("SHRIEK_POWER"),
        70,
        "130 HP is above it"
    );
    assert_eq!(c.next_move(0), Some("CRASH_MOVE"));
    c.enemies_mut()[0].hp = 75;
    assert_eq!(strike(&mut c, 0), 10);
    assert_eq!(c.enemies()[0].hp, 65);
    assert_eq!(c.enemies()[0].power("SHRIEK_POWER"), 0, "gone");
    assert_eq!(c.next_move(0), Some("STUNNED"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(c.next_move(0), Some("TERROR_MOVE"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(c.player().power(VULNERABLE), 99);
    assert_eq!(c.next_move(0), Some("CRASH_MOVE"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 24, "16 x 1.5 for Vulnerable");
}

#[test]
fn shriek_does_not_fire_for_a_hit_that_took_no_hp() {
    // `result.UnblockedDamage > 0`: a fully blocked hit leaves the Eel and its Shriek alone even
    // when its HP is already under the amount.
    let mut c = lone_at("TERROR_EEL", 0);
    c.enemies_mut()[0].hp = 60;
    c.enemies_mut()[0].block = 50;
    strike(&mut c, 0);
    assert_eq!(c.enemies()[0].power("SHRIEK_POWER"), 70);
    assert_eq!(c.next_move(0), Some("CRASH_MOVE"));
}

const PHROG_SLOTS: [&str; 5] = ["phrog", "wriggler1", "wriggler2", "wriggler3", "wriggler4"];

fn phrog(ascension: u8) -> Combat {
    build_fight(
        &[MonsterSpawn::new("PHROG_PARASITE").in_slot("phrog")],
        &PHROG_SLOTS,
        ascension,
        &STRIKES,
        &[],
        false,
    )
}

#[test]
fn phrog_parasite_infects_then_lashes() {
    // `PhrogParasite`: Infested 4; INFECT_MOVE (3 Infections to the discard pile), LASH_MOVE
    // (4 x 4, 5 from A9), alternating. HP 61 to 64, 66 to 68 from A8.
    let mut c = phrog(0);
    assert_eq!(c.enemies()[0].power("INFESTED_POWER"), 4);
    assert!((61..=64).contains(&c.enemies()[0].max_hp));
    assert_eq!(c.next_move(0), Some("INFECT_MOVE"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(count_card(&c, "INFECTION"), 3);
    assert_eq!(c.next_move(0), Some("LASH_MOVE"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 16);
    assert_eq!(c.next_move(0), Some("INFECT_MOVE"));
    let mut c = phrog(9);
    assert!((66..=68).contains(&c.enemies()[0].max_hp));
    hp_lost_in_a_turn(&mut c);
    assert_eq!(hp_lost_in_a_turn(&mut c), 20);
}

/// The Phrog with 1 HP left, killed by a Strike on the player's turn.
fn phrog_just_killed() -> Combat {
    let mut c = phrog(0);
    c.enemies_mut()[0].hp = 1;
    strike(&mut c, 0);
    c
}

#[test]
fn killing_the_phrog_spawns_four_stunned_wrigglers_in_order_and_the_fight_goes_on() {
    // `InfestedPower.AfterDeath`: four Wrigglers in slots wriggler1..4, each added whole before the
    // next is created, so their HP rolls on `niche` follow in order against the room. The Phrog is
    // gone from the room by then. `ShouldStopCombatFromEnding` keeps the fight from ending with
    // the Phrog's death.
    let c = phrog_just_killed();
    assert_eq!(c.state(), FightState::Ongoing);
    assert_eq!(c.enemy_order(), &[1, 2, 3, 4]);
    let mut mirror = Rng::new(SEED, "niche");
    // The Phrog's own roll comes first on the stream. It is still in the room when its Wrigglers
    // roll (`CreatureCmd.Kill` removes it after `AfterDeath`), but its HP is nowhere near theirs, so
    // only the earlier Wrigglers are ever taken.
    mirror.next_unique_in_range(61, 64, &[]);
    let mut taken = vec![];
    for i in 1..=4 {
        let hp = mirror.next_unique_in_range(17, 21, &taken);
        taken.push(hp);
        assert_eq!(c.enemies()[i].max_hp, hp as u32, "wriggler {i}");
        assert_eq!(c.next_move(i), Some("SPAWNED_MOVE"));
        assert_eq!(c.monster_id(i), Some("WRIGGLER"));
    }
}

#[test]
fn wrigglers_open_by_slot_after_their_stunned_turn() {
    // `Wriggler`: SPAWNED_MOVE does nothing, then INIT_MOVE by slot: wriggler1 and 3 bite (6, 7
    // from A9), wriggler2 and 4 wriggle (an Infection and 2 Strength). Bite and Wriggle alternate.
    let mut c = phrog_just_killed();
    assert_eq!(hp_lost_in_a_turn(&mut c), 0, "SPAWNED_MOVE");
    let moves: Vec<&str> = (1..=4).map(|i| c.next_move(i).unwrap()).collect();
    assert_eq!(
        moves,
        [
            "NASTY_BITE_MOVE",
            "WRIGGLE_MOVE",
            "NASTY_BITE_MOVE",
            "WRIGGLE_MOVE"
        ]
    );
    assert_eq!(hp_lost_in_a_turn(&mut c), 6 + 6);
    assert_eq!(c.enemies()[2].power(STRENGTH), 2);
    assert_eq!(c.enemies()[4].power(STRENGTH), 2);
    assert_eq!(count_card(&c, "INFECTION"), 2);
    let moves: Vec<&str> = (1..=4).map(|i| c.next_move(i).unwrap()).collect();
    assert_eq!(
        moves,
        [
            "WRIGGLE_MOVE",
            "NASTY_BITE_MOVE",
            "WRIGGLE_MOVE",
            "NASTY_BITE_MOVE"
        ]
    );
    assert_eq!(hp_lost_in_a_turn(&mut c), 8 + 8);
}

#[test]
fn wrigglers_spawned_on_the_enemy_turn_wait_a_turn() {
    // The Phrog dies to Thorns on the enemy side, in its Lash turn (Infect does not attack): the
    // Wrigglers are `SpawnedThisTurn`, do not act in that turn, and their first move is the
    // announced SPAWNED_MOVE.
    let mut c = phrog(0);
    c.end_turn().unwrap();
    assert_eq!(c.next_move(0), Some("LASH_MOVE"));
    c.apply_player_power(THORNS, 100);
    c.enemies_mut()[0].hp = 1;
    c.end_turn().unwrap();
    assert!(c.enemies()[0].is_dead());
    assert_eq!(c.enemy_order(), &[1, 2, 3, 4]);
    assert_eq!(c.next_move(1), Some("SPAWNED_MOVE"));
    assert_eq!(c.state(), FightState::Ongoing);
}

#[test]
fn the_fight_is_won_once_every_wriggler_dies() {
    let mut c = phrog_just_killed();
    for i in 1..=4 {
        assert_eq!(c.state(), FightState::Ongoing);
        c.enemies_mut()[i].hp = 1;
        c.set_energy(10);
        let at = c
            .pile_ids(sts2_sim::pile::PileKind::Hand)
            .iter()
            .position(|id| *id == "STRIKE_IRONCLAD")
            .expect("a Strike is in the hand");
        c.play(at, Some(i)).unwrap();
    }
    assert_eq!(c.state(), FightState::Won);
}
