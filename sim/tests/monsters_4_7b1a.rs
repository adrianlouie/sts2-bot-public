//! Behaviour tests of step 4.7b1a: the Hive monsters with plain mechanics (Bowlbug Egg, Nectar and
//! Silk, Spiny Toad, Chomper, Exoskeleton, Hunter Killer, Louse Progenitor, Myte, The Obscura and
//! Parafright) and the powers they bring (Hard To Kill, Tender, Curl Up). Expected numbers are
//! worked out by hand from the decompiled monster and power classes named in each test, never read
//! back from the sim.

mod common;

use common::monster_rig::*;
use sts2_sim::combat::{Combat, MonsterSpawn};
use sts2_sim::pile::PileKind;

const DAZED: &str = "DAZED";

/// How much HP the player loses over one enemy turn.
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
fn bowlbug_egg_bites_and_blocks_every_turn() {
    // `BowlbugEgg.BiteMove`: `BiteDamage` (7, 8 from A9), then `GainBlock(ProtectBlock)` (7, 8 from
    // A9), every turn. HP 21 to 22, 23 to 24 from A8. Its `AfterAddedToRoom` only picks a skin.
    for (ascension, hp, bite) in [(0, 21..=22, 7), (8, 23..=24, 7), (9, 23..=24, 8)] {
        let mut c = lone_at("BOWLBUG_EGG", ascension);
        assert!(hp.contains(&c.enemies()[0].max_hp));
        assert_eq!(c.next_move(0), Some("BITE_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), bite);
        assert_eq!(
            c.enemies()[0].block,
            bite,
            "the block lasts until its next turn"
        );
        assert_eq!(hp_lost_in_a_turn(&mut c), bite);
    }
}

#[test]
fn bowlbug_nectar_buffs_on_its_second_turn_only() {
    // `BowlbugNectar`: THRASH_MOVE (3), BUFF_MOVE (`BuffStrengthGain` Strength, 15, 16 from A9),
    // then THRASH2_MOVE (3) forever. HP 35 to 38, 36 to 39 from A8.
    for (ascension, buff) in [(0, 15), (8, 15), (9, 16)] {
        let mut c = lone_at("BOWLBUG_NECTAR", ascension);
        assert_eq!(c.next_move(0), Some("THRASH_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 3);
        assert_eq!(c.next_move(0), Some("BUFF_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(c.enemies()[0].power(STRENGTH), buff);
        assert_eq!(c.next_move(0), Some("THRASH2_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 3 + buff as u32);
        assert_eq!(c.next_move(0), Some("THRASH2_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 3 + buff as u32);
    }
    let hp = lone_at("BOWLBUG_NECTAR", 0).enemies()[0].max_hp;
    assert!((35..=38).contains(&hp), "{hp}");
}

#[test]
fn bowlbug_silk_spits_weak_then_thrashes_twice_in_turn() {
    // `BowlbugSilk`: TOXIC_SPIT_MOVE (1 Weak, `Apply<WeakPower>(.., 1m, ..)`), then THRASH_MOVE
    // (`ThrashDamage` x `_thrashRepeat` 2: 4, 5 from A9), back and forth. HP 40 to 43, 41 to 44 from A8.
    for (ascension, thrash) in [(0, 4), (8, 4), (9, 5)] {
        let mut c = lone_at("BOWLBUG_SILK", ascension);
        assert_eq!(c.next_move(0), Some("TOXIC_SPIT_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(c.player().power(WEAK), 1);
        assert_eq!(c.next_move(0), Some("THRASH_MOVE"));
        // Weak on the player cuts the player's own damage, not the monster's.
        assert_eq!(hp_lost_in_a_turn(&mut c), 2 * thrash);
        assert_eq!(c.next_move(0), Some("TOXIC_SPIT_MOVE"));
    }
}

#[test]
fn spiny_toad_gains_thorns_explodes_and_loses_them_after_the_explosion() {
    // `SpinyToad`: PROTRUDING_SPIKES_MOVE (Thorns +5), SPIKE_EXPLOSION_MOVE (`ExplosionDamage` 23,
    // 25 from A9, then Thorns -5), TONGUE_LASH_MOVE (`LashDamage` 17, 19 from A9), in a ring.
    // HP 116 to 119, 121 to 124 from A8.
    for (ascension, explosion, lash) in [(0, 23, 17), (8, 23, 17), (9, 25, 19)] {
        let mut c = lone_at("SPINY_TOAD", ascension);
        assert_eq!(c.next_move(0), Some("PROTRUDING_SPIKES_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(c.enemies()[0].power(THORNS), 5);
        assert_eq!(c.next_move(0), Some("SPIKE_EXPLOSION_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), explosion);
        assert_eq!(c.enemies()[0].power(THORNS), 0);
        assert_eq!(c.next_move(0), Some("TONGUE_LASH_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), lash);
        assert_eq!(c.next_move(0), Some("PROTRUDING_SPIKES_MOVE"));
    }
}

#[test]
fn chomper_has_two_artifact_clamps_twice_and_screeches_three_dazed() {
    // `Chomper`: Artifact 2 from `AfterAddedToRoom`; CLAMP_MOVE (`ClampDamage` 8, 9 from A9, x
    // `_clampRepeat` 2), SCREECH_MOVE (`AddToCombatAndPreview<Dazed>(.., Discard, 3)`), in turn.
    // HP 60 to 64, 63 to 67 from A8.
    for (ascension, clamp) in [(0, 8), (8, 8), (9, 9)] {
        let mut c = lone_at("CHOMPER", ascension);
        assert_eq!(c.enemies()[0].power(ARTIFACT), 2);
        assert_eq!(c.next_move(0), Some("CLAMP_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 2 * clamp);
        assert_eq!(c.next_move(0), Some("SCREECH_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(count_card(&c, DAZED), 3);
        assert_eq!(c.next_move(0), Some("CLAMP_MOVE"));
    }
}

#[test]
fn chomper_that_screams_first_opens_with_screech() {
    // `Chomper.GenerateMoveStateMachine`: the initial state is SCREECH_MOVE when `_screamFirst`
    // (`ChompersNormal` sets it on the second Chomper, `TunnelerNormal` on its Chomper).
    let mut spawn = MonsterSpawn::new("CHOMPER");
    spawn.flags.insert("ScreamFirst".to_string(), 1);
    let c = fight(&[spawn], 0);
    assert_eq!(c.next_move(0), Some("SCREECH_MOVE"));
    let plain = fight(&[MonsterSpawn::new("CHOMPER")], 0);
    assert_eq!(plain.next_move(0), Some("CLAMP_MOVE"));
}

const MINION: &str = "MINION_POWER";
const ILLUSION: &str = "ILLUSION_POWER";
const MYTE_SLOTS: [&str; 2] = ["first", "second"];
const OBSCURA_SLOTS: [&str; 2] = ["illusion", "obscura"];
const STRIKES: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];

fn mytes(ascension: u8) -> Combat {
    let spawns: Vec<MonsterSpawn> = MYTE_SLOTS
        .iter()
        .map(|slot| MonsterSpawn::new("MYTE").in_slot(slot))
        .collect();
    let mut c = build_fight(&spawns, &MYTE_SLOTS, ascension, &STRIKES, &[], false);
    c.player_mut().hp = 10_000;
    c
}

#[test]
fn mytes_open_by_slot_and_toxic_goes_to_the_hand() {
    // `Myte`: INIT_MOVE by slot (first Toxic, second Suck), then Toxic -> Bite -> Suck -> Toxic.
    // Toxic is `AddToCombatAndPreview<Toxic>(.., PileType.Hand, 2)`; Suck is 4 (6 from A9) and
    // then `SuckStrength` Strength (2, 3 from A9); Bite is 13 (15 from A9).
    for (ascension, bite, suck, strength) in [(0, 13, 4, 2), (9, 15, 6, 3)] {
        let mut c = mytes(ascension);
        assert_eq!(c.next_move(0), Some("TOXIC_MOVE"));
        assert_eq!(c.next_move(1), Some("SUCK_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), suck);
        let toxic = c
            .pile_ids(PileKind::Hand)
            .iter()
            .filter(|id| **id == "TOXIC")
            .count();
        assert_eq!(
            toxic, 2,
            "added to the hand, which is empty after the discard"
        );
        assert_eq!(c.enemies()[1].power(STRENGTH), strength);
        assert_eq!(c.next_move(0), Some("BITE_MOVE"));
        assert_eq!(c.next_move(1), Some("TOXIC_MOVE"));
        // The two Toxic in the hand each cost 5 at the turn's end (`Toxic.OnTurnEndInHand`).
        assert_eq!(hp_lost_in_a_turn(&mut c), bite + 2 * 5);
        assert_eq!(c.next_move(0), Some("SUCK_MOVE"));
        assert_eq!(c.next_move(1), Some("BITE_MOVE"));
        assert_eq!(
            hp_lost_in_a_turn(&mut c),
            suck + bite + strength as u32 + 2 * 5
        );
    }
    let hp = mytes(0).enemies()[0].max_hp;
    assert!((61..=67).contains(&hp), "{hp}");
}

fn obscura_alone(seed: u64, ascension: u8) -> Combat {
    let mut c = build_seeded(
        &[MonsterSpawn::new("THE_OBSCURA").in_slot("obscura")],
        &OBSCURA_SLOTS,
        ascension,
        seed,
    );
    c.player_mut().hp = 10_000;
    c
}

/// The index of the monster with this id.
fn index_of(c: &Combat, id: &str) -> usize {
    (0..c.enemies().len())
        .find(|i| c.monster_id(*i) == Some(id))
        .unwrap()
}

#[test]
fn obscura_summons_a_parafright_into_the_illusion_slot() {
    // `TheObscura.IllusionMove`: `CreatureCmd.Add<Parafright>(state, "illusion")`. The Parafright
    // has 21 HP, Illusion 1 and (through it) Minion, and does not act in the turn it joins.
    // `SortEnemiesBySlotName`: the "illusion" slot comes before "obscura". HP is 123, 129 from A8.
    for (ascension, hp) in [(0, 123), (8, 129)] {
        let mut c = obscura_alone(SEED, ascension);
        assert_eq!(c.enemies()[0].max_hp, hp);
        assert_eq!(c.next_move(0), Some("ILLUSION_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(c.enemies().len(), 2);
        let p = index_of(&c, "PARAFRIGHT");
        assert_eq!(c.enemy_order(), [p, 0]);
        assert_eq!(c.enemies()[p].max_hp, 21);
        assert_eq!(c.enemies()[p].power(ILLUSION), 1);
        assert_eq!(c.enemies()[p].power(MINION), 1);
    }
}

#[test]
fn obscura_never_repeats_a_move_and_wail_buffs_every_teammate() {
    // `TheObscura`: after the Illusion a random pick of Piercing Gaze (10, 11 from A9), Wail (3
    // Strength to `GetTeammatesOf(Creature)`: itself and the Parafright) and Hardening Strike
    // (6, 7 from A9, and as much block), none repeating. Over many seeds each shows up, and
    // whenever a Wail happens both have gained 3 Strength.
    let mut wails = 0;
    for seed in 0..12 {
        let mut c = obscura_alone(seed, 0);
        c.end_turn().unwrap();
        let p = index_of(&c, "PARAFRIGHT");
        let mut previous = String::new();
        for _ in 0..6 {
            let next = c.next_move(0).unwrap().to_string();
            assert_ne!(next, previous, "seed {seed}");
            let (own, minion) = (
                c.enemies()[0].power(STRENGTH),
                c.enemies()[p].power(STRENGTH),
            );
            c.end_turn().unwrap();
            if next == "SAIL_MOVE" {
                wails += 1;
                assert_eq!(c.enemies()[0].power(STRENGTH), own + 3);
                assert_eq!(c.enemies()[p].power(STRENGTH), minion + 3);
            }
            previous = next;
        }
    }
    assert!(wails > 6, "Wail came up {wails} times");
}

#[test]
fn obscura_attacks_hit_for_their_numbers() {
    // `PiercingGazeDamage` 10 (11 from A9); `HardeningStrikeDamage` and `HardeningStrikeBlock` 6
    // (7 from A9). Read off the first of each over a few seeds. The Parafright acts from the second
    // turn on, and its Slam (`SlamDamage` 16, 17 from A9) comes with it.
    for (ascension, gaze, strike_damage, block, slam) in [(0, 10, 6, 6, 16), (9, 11, 7, 7, 17)] {
        let (mut seen_gaze, mut seen_strike) = (false, false);
        for seed in 0..16 {
            let mut c = obscura_alone(seed, ascension);
            c.end_turn().unwrap();
            let next = c.next_move(0).unwrap().to_string();
            let lost = hp_lost_in_a_turn(&mut c) - slam;
            match next.as_str() {
                "PIERCING_GAZE_MOVE" if !seen_gaze => {
                    seen_gaze = true;
                    assert_eq!(lost, gaze);
                }
                "HARDENING_STRIKE_MOVE" if !seen_strike => {
                    seen_strike = true;
                    assert_eq!(lost, strike_damage);
                    assert_eq!(c.enemies()[0].block, block);
                }
                _ => {}
            }
        }
        assert!(seen_gaze && seen_strike);
    }
}

#[test]
fn parafright_under_illusion_stays_and_acts_when_killed() {
    // `Parafright.AfterAddedToRoom`: Illusion 1, so a kill leaves it in the room, reviving to full
    // HP on its next turn (`IllusionPower`, the same as an Eye With Teeth) and slamming again after.
    // `SlamDamage` is 16 (17 from A9) and its HP a fixed 21. A Bowlbug Nectar keeps the fight
    // going: it thrashes for 3 on the first turn and buffs on the second.
    for (ascension, slam) in [(0, 16), (9, 17)] {
        let mut c = build_fight(
            &[
                MonsterSpawn::new("PARAFRIGHT").in_slot("illusion"),
                MonsterSpawn::new("BOWLBUG_NECTAR").in_slot("obscura"),
            ],
            &OBSCURA_SLOTS,
            ascension,
            &STRIKES,
            &[],
            false,
        );
        c.player_mut().hp = 10_000;
        c.apply_player_power(STRENGTH, 15);
        assert_eq!(strike(&mut c, 0), 21);
        assert!(c.enemies()[0].is_dead());
        assert!(
            c.enemy_order().contains(&0),
            "an Illusion stays in the room"
        );
        assert_eq!(c.next_move(0), Some("REVIVE_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 3, "only the Nectar's Thrash");
        assert_eq!(c.enemies()[0].hp, 21);
        assert_eq!(c.next_move(0), Some("SLAM_MOVE"));
        assert_eq!(
            hp_lost_in_a_turn(&mut c),
            slam,
            "the Nectar buffs this turn"
        );
    }
}

const HARD_TO_KILL: &str = "HARD_TO_KILL_POWER";
const EXO_SLOTS: [&str; 4] = ["first", "second", "third", "fourth"];

fn exoskeletons(ascension: u8, seed: u64) -> Combat {
    let spawns: Vec<MonsterSpawn> = EXO_SLOTS
        .iter()
        .map(|slot| MonsterSpawn::new("EXOSKELETON").in_slot(slot))
        .collect();
    let toml = std::fs::read_to_string(root().join("effects/monsters.toml")).unwrap();
    let mut c = build_toml_seeded(&toml, &spawns, &EXO_SLOTS, ascension, seed);
    c.player_mut().hp = 10_000;
    c
}

#[test]
fn hard_to_kill_caps_each_hit_at_its_amount() {
    // `HardToKillPower.ModifyDamageCap`: what its owner takes from one hit is at most `Amount`
    // (9 on an Exoskeleton), after Strength and Vulnerable, and a smaller hit is left alone. A Strike is
    // 6; with 10 Strength it would be 16.
    let mut c = lone("EXOSKELETON", SEED);
    assert_eq!(c.enemies()[0].power(HARD_TO_KILL), 9);
    c.enemies_mut()[0].max_hp = 1_000;
    c.enemies_mut()[0].hp = 1_000;
    assert_eq!(strike(&mut c, 0), 6, "below the cap");
    c.apply_player_power(STRENGTH, 10);
    assert_eq!(strike(&mut c, 0), 9);
    assert_eq!(strike(&mut c, 0), 9, "each hit is capped on its own");
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert_eq!(
        strike(&mut c, 0),
        9,
        "Vulnerable's 1.5 comes before the cap"
    );
}

#[test]
fn exoskeletons_open_by_slot_then_never_repeat() {
    // `Exoskeleton`: INIT_MOVE by slot (first Skitter, second Mandibles, third Enrage, fourth the
    // random pick), Skitter -> RAND, Mandibles -> Enrage -> RAND, and RAND (Skitter or Mandibles)
    // cannot repeat the last move. Skitter is 1 x 3 (x 4 from A9), Mandibles 8 (9 from A9), Enrage
    // gives 2 Strength (`_buffAmount`). HP 24 to 28, 26 to 30 from A8.
    for (ascension, skitter, mandibles) in [(0, 3, 8), (9, 4, 9)] {
        let mut c = exoskeletons(ascension, SEED);
        assert!((24..=30).contains(&c.enemies()[0].max_hp));
        assert_eq!(c.enemies()[0].power(HARD_TO_KILL), 9);
        assert_eq!(c.next_move(0), Some("SKITTER_MOVE"));
        assert_eq!(c.next_move(1), Some("MANDIBLES_MOVE"));
        assert_eq!(c.next_move(2), Some("ENRAGE_MOVE"));
        assert!(["SKITTER_MOVE", "MANDIBLES_MOVE"].contains(&c.next_move(3).unwrap()));
        let fourth_first = c.next_move(3).unwrap().to_string();
        let fourth_damage = if fourth_first == "SKITTER_MOVE" {
            skitter
        } else {
            mandibles
        };
        assert_eq!(
            hp_lost_in_a_turn(&mut c),
            skitter + mandibles + fourth_damage,
            "Skitter + Mandibles + the fourth's pick; the third enrages"
        );
        assert_eq!(c.enemies()[2].power(STRENGTH), 2);
        assert_eq!(
            c.next_move(0),
            Some("MANDIBLES_MOVE"),
            "Skitter cannot repeat"
        );
        assert_eq!(c.next_move(1), Some("ENRAGE_MOVE"));
        assert_ne!(c.next_move(3), Some(fourth_first.as_str()), "no repeat");
    }
}

const TENDER: &str = "TENDER_POWER";
const DEXTERITY: &str = "DEXTERITY_POWER";

/// A Hunter Killer-free fight where the player holds Tender, so only the power is seen: a Bowlbug
/// Nectar on 1 000 HP, which never blocks, is the opponent.
fn tender_fight() -> Combat {
    let mut c = lone("BOWLBUG_NECTAR", SEED);
    c.enemies_mut()[0].max_hp = 1_000;
    c.enemies_mut()[0].hp = 1_000;
    c.apply_player_power(TENDER, 1);
    c
}

#[test]
fn tender_drains_strength_and_dexterity_per_card_and_restores_at_turn_end() {
    // `TenderPower`: each card its owner plays counts in `_cardsPlayedThisTurn`, applying -1
    // Strength and -1 Dexterity (silent) after the card; `AfterSideTurnEnd` of the owner's side
    // gives that many of each back. Three Strikes do 6, 5 and 4 damage.
    let mut c = tender_fight();
    let dealt: Vec<u32> = (0..3).map(|_| strike(&mut c, 0)).collect();
    assert_eq!(dealt, [6, 5, 4]);
    assert_eq!(c.player().power(STRENGTH), -3);
    assert_eq!(c.player().power(DEXTERITY), -3);
    c.end_turn().unwrap();
    assert_eq!(
        c.player().power(STRENGTH),
        0,
        "given back at the turn's end"
    );
    assert_eq!(c.player().power(DEXTERITY), 0);
    assert_eq!(strike(&mut c, 0), 6, "the count started again from 0");
    assert_eq!(c.player().power(TENDER), 1, "Tender itself stays");
}

#[test]
fn tender_with_no_card_played_gives_back_nothing() {
    let mut c = tender_fight();
    c.end_turn().unwrap();
    assert_eq!(c.player().power(STRENGTH), 0);
    assert_eq!(c.player().power(DEXTERITY), 0);
}

#[test]
fn artifact_blocks_tenders_drain_but_not_its_restore() {
    // `PowerCmd.Apply` of -1 Strength or Dexterity is a debuff, which Artifact cancels (one stack
    // each); `AfterSideTurnEnd` still adds `_cardsPlayedThisTurn`. With 2 Artifact, the first card's
    // two drains are cancelled and the second card's apply: -1 each, then +2 each at the end.
    let mut c = tender_fight();
    c.apply_player_power(ARTIFACT, 2);
    strike(&mut c, 0);
    assert_eq!(c.player().power(STRENGTH), 0);
    assert_eq!(c.player().power(ARTIFACT), 0);
    strike(&mut c, 0);
    assert_eq!(c.player().power(STRENGTH), -1);
    assert_eq!(c.player().power(DEXTERITY), -1);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(STRENGTH), 1);
    assert_eq!(c.player().power(DEXTERITY), 1);
}

#[test]
fn hunter_killer_goops_first_then_bites_and_punctures_without_repeating_too_much() {
    // `HunterKiller`: TENDERIZING_GOOP_MOVE (1 Tender) first, then RAND: Bite (cannot repeat) or
    // Puncture (`CanRepeatXTimes(2)`), `BiteDamage` 17 (19 from A9) and `PunctureDamage` 7 (8 from
    // A9) x `_punctureRepeat` 3. HP 121, 126 from A8; the Tender drains the player each card.
    for (ascension, bite, puncture, hp) in [(0, 17, 7, 121), (8, 17, 7, 126), (9, 19, 8, 126)] {
        for seed in 0..6 {
            let mut c =
                fight_seeded(&[MonsterSpawn::new("HUNTER_KILLER")], ascension, seed).unwrap();
            c.player_mut().hp = 10_000;
            assert_eq!(c.enemies()[0].max_hp, hp);
            assert_eq!(c.next_move(0), Some("TENDERIZING_GOOP_MOVE"));
            assert_eq!(hp_lost_in_a_turn(&mut c), 0);
            assert_eq!(c.player().power(TENDER), 1);
            let mut run = 0;
            let mut last = String::new();
            for _ in 0..12 {
                let next = c.next_move(0).unwrap().to_string();
                let lost = hp_lost_in_a_turn(&mut c);
                match next.as_str() {
                    "BITE_MOVE" => {
                        assert_ne!(last, next, "Bite cannot repeat");
                        assert_eq!(lost, bite);
                    }
                    "PUNCTURE_MOVE" => assert_eq!(lost, 3 * puncture),
                    other => panic!("{other}"),
                }
                run = if next == last { run + 1 } else { 1 };
                assert!(run <= 2, "Puncture repeats at most twice in a row");
                last = next;
            }
        }
    }
}

const CURL_UP: &str = "CURL_UP_POWER";

fn louse_at(ascension: u8, deck: &[(&str, u8)]) -> Combat {
    let mut c = build_fight(
        &[MonsterSpawn::new("LOUSE_PROGENITOR")],
        &["first"],
        ascension,
        deck,
        &[],
        false,
    );
    c.player_mut().hp = 10_000;
    c
}

#[test]
fn louse_progenitor_webs_curls_and_pounces_in_a_ring() {
    // `LouseProgenitor`: Curl Up `CurlBlock` (14, 18 from A8) from `AfterAddedToRoom`; WEB_CANNON_MOVE
    // (`WebDamage` 9, 10 from A9, then 2 Frail), CURL_AND_GROW_MOVE (block `CurlBlock`, then
    // `GrowStrength` Strength: 5, 7 from A9) and POUNCE_MOVE (`PounceDamage` 14, 16 from A9), in
    // turn. HP 134 to 136, 138 to 141 from A8.
    for (ascension, curl, web, grow, pounce) in
        [(0, 14, 9, 5, 14), (8, 18, 9, 5, 14), (9, 18, 10, 7, 16)]
    {
        let mut c = louse_at(ascension, &STRIKES);
        assert_eq!(c.enemies()[0].power(CURL_UP), curl);
        assert_eq!(c.next_move(0), Some("WEB_CANNON_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), web as u32);
        assert_eq!(c.player().power(FRAIL), 2);
        assert_eq!(c.next_move(0), Some("CURL_AND_GROW_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(c.enemies()[0].block, curl as u32);
        assert_eq!(c.enemies()[0].power(STRENGTH), grow);
        assert_eq!(c.next_move(0), Some("POUNCE_MOVE"));
        assert_eq!(hp_lost_in_a_turn(&mut c), (pounce + grow) as u32);
        assert_eq!(c.next_move(0), Some("WEB_CANNON_MOVE"));
    }
    let hp = louse_at(0, &STRIKES).enemies()[0].max_hp;
    assert!((134..=136).contains(&hp), "{hp}");
}

#[test]
fn curl_up_blocks_once_after_the_card_that_hit_finishes() {
    // `CurlUpPower`: `AfterDamageReceived` remembers the first card whose powered attack hit its
    // owner; `AfterCardPlayed` of that card gives `Amount` Unpowered block and removes the power.
    // A Twin Strike's two hits (5 each) both land before the block comes.
    let twin = [("TWIN_STRIKE", 0); 10];
    let mut c = louse_at(0, &twin);
    let before = c.enemies()[0].hp;
    c.set_energy(10);
    c.play(0, Some(0)).unwrap();
    assert_eq!(before - c.enemies()[0].hp, 10, "both hits did damage");
    assert_eq!(c.enemies()[0].block, 14);
    assert_eq!(c.enemies()[0].power(CURL_UP), 0, "the power is gone");
    let after_first = c.enemies()[0].hp;
    c.play(0, Some(0)).unwrap();
    assert_eq!(
        c.enemies()[0].hp,
        after_first,
        "the 14 block takes the second card's 10"
    );
    assert_eq!(c.enemies()[0].block, 4);
}

#[test]
fn curl_up_ignores_damage_with_no_card_or_no_power() {
    // `CurlUpPower.AfterDamageReceived` needs a powered attack with a card source. Flame Barrier's
    // return damage is Unpowered and has none, so it neither remembers a card nor curls.
    let mut c = louse_at(0, &STRIKES);
    c.apply_player_power("FLAME_BARRIER_POWER", 5);
    let before = c.enemies()[0].hp;
    c.end_turn().unwrap();
    assert_eq!(before - c.enemies()[0].hp, 5, "Flame Barrier hit it");
    assert_eq!(c.enemies()[0].power(CURL_UP), 14);
    assert_eq!(c.enemies()[0].block, 0);
}
