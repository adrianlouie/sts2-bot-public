//! Behaviour tests of step 4.4a: monsters in a fight. Expected numbers are worked out by hand from
//! the decompiled monster classes named in each test (`MegaCrit.Sts2.Core.Models.Monsters`), never
//! read back from the sim.

mod common;

use common::monster_rig::*;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, FightState, MonsterSpawn};
use sts2_sim::monster::IntentKind;
use sts2_sim::pile::PileKind::{Discard, Exhaust, Hand};
use sts2_sim::rng::{CombatRngs, Rng};

fn nibbits() -> Vec<MonsterSpawn> {
    vec![
        MonsterSpawn::new("NIBBIT").in_front(),
        MonsterSpawn::new("NIBBIT"),
    ]
}

/// Ends the player's turn and returns the next move of enemy 0.
fn next_after_turn(c: &mut Combat) -> String {
    c.end_turn().unwrap();
    c.next_move(0).unwrap().to_string()
}

#[test]
fn a_front_nibbit_opens_with_slice_and_a_back_one_with_hiss() {
    // `Nibbit.GenerateMoveStateMachine`: `INIT_MOVE` sends the back Nibbit to Hiss and the front one
    // to Slice; `NibbitsNormal` marks the "front" slot.
    let c = fight(&nibbits(), 0);
    assert_eq!(c.next_move(0), Some("SLICE_MOVE"));
    assert_eq!(c.next_move(1), Some("HISS_MOVE"));
    assert_eq!(c.monster_id(0), Some("NIBBIT"));
}

#[test]
fn a_nibbit_fielded_alone_opens_with_butt() {
    // `NibbitsWeak` sets `IsAlone`, and the graph is then built with one branch, the Butt.
    let c = fight(&[MonsterSpawn::new("NIBBIT").alone()], 0);
    assert_eq!(c.next_move(0), Some("BUTT_MOVE"));
}

#[test]
fn nibbit_moves_follow_their_ring_butt_slice_hiss() {
    let mut c = fight(&nibbits(), 0);
    let moves: Vec<String> = (0..4).map(|_| next_after_turn(&mut c)).collect();
    assert_eq!(moves, ["HISS_MOVE", "BUTT_MOVE", "SLICE_MOVE", "HISS_MOVE"]);
    let mut alone = fight(&[MonsterSpawn::new("NIBBIT").alone()], 0);
    let moves: Vec<String> = (0..3).map(|_| next_after_turn(&mut alone)).collect();
    assert_eq!(moves, ["SLICE_MOVE", "HISS_MOVE", "BUTT_MOVE"]);
}

#[test]
fn a_nibbits_slice_hits_for_6_and_blocks_5_then_hiss_gives_2_strength_then_butt_hits_for_14() {
    // Ascension 0: `SliceDamage` 6, `SliceBlock` 5, `HissStrengthGain` 2, `ButtDamage` 12. The
    // Slice's block is cleared when the enemy side starts, so it is gone by the Hiss.
    let mut c = fight(&[MonsterSpawn::new("NIBBIT").in_front()], 0);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 80 - 6, "Slice");
    assert_eq!(
        c.enemies()[0].block,
        5,
        "the Slice's block stays until its next turn"
    );
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 74, "Hiss does no damage");
    assert_eq!(
        c.enemies()[0].block,
        0,
        "block is cleared at the start of the enemy side"
    );
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 74 - (12 + 2), "Butt with 2 Strength");
}

#[test]
fn the_player_dying_stops_the_rest_of_the_move() {
    // `SliceMove` attacks and then gains block; a dead player ends the fight before the block.
    let mut c = fight(&[MonsterSpawn::new("NIBBIT").in_front()], 0);
    c.player_mut().hp = 1;
    c.end_turn().unwrap();
    assert_eq!(c.state(), FightState::Lost);
    assert_eq!(c.enemies()[0].block, 0);
}

#[test]
fn a_decided_fight_ends_the_enemy_turn_without_the_next_round() {
    // Thorns 100 kills the lone Nibbit as it hits (`ExecuteEnemyTurn` returns when the combat is no
    // longer in progress, so `EndEnemyTurn` and the next turn never run).
    let mut c = fight(&[MonsterSpawn::new("NIBBIT").alone()], 0);
    c.apply_player_power(THORNS, 100);
    c.end_turn().unwrap();
    assert_eq!(c.state(), FightState::Won);
    assert_eq!((c.round(), c.turn()), (1, 1));
}

#[test]
fn a_dead_monster_does_not_act() {
    let mut c = fight(&nibbits(), 0);
    c.enemies_mut()[0].hp = 0;
    c.end_turn().unwrap();
    assert_eq!(
        c.player().hp,
        80,
        "the dead front Nibbit's Slice did not happen"
    );
    assert_eq!(c.enemies()[1].power(STRENGTH), 2, "the back Nibbit hissed");
}

#[test]
fn each_living_monster_performs_its_move_once_on_the_enemy_side() {
    let mut c = fight(&nibbits(), 0);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 74, "the front Nibbit's Slice");
    assert_eq!(c.enemies()[0].block, 5);
    assert_eq!(c.enemies()[1].power(STRENGTH), 2, "the back Nibbit's Hiss");
}

#[test]
fn hp_is_drawn_from_the_ascension_range_and_unique_per_side_on_niche() {
    // `Creature.SetUniqueMonsterHpValue`: one `niche` draw per monster, skipping the HP of the ones
    // before it. Nibbit is 42-46 at Ascension 0, so five of them cover the range exactly.
    let five: Vec<MonsterSpawn> = (0..5).map(|_| MonsterSpawn::new("NIBBIT")).collect();
    let c = fight(&five, 0);
    let mut hps: Vec<u32> = c.enemies().iter().map(|e| e.max_hp).collect();
    let mut mirror = Rng::new(SEED, "niche");
    let first = mirror.next_unique_in_range(42, 46, &[]) as u32;
    assert_eq!(hps[0], first, "the first draw is unrestricted");
    hps.sort();
    assert_eq!(hps, [42, 43, 44, 45, 46]);
    assert_eq!(c.niche_rng().counter(), 5, "exactly one draw per monster");
}

#[test]
fn a_sixth_monster_of_the_same_range_repeats_an_hp_as_the_game_does() {
    let six: Vec<MonsterSpawn> = (0..6).map(|_| MonsterSpawn::new("NIBBIT")).collect();
    let c = fight(&six, 0);
    assert!(c.enemies().iter().all(|e| (42..=46).contains(&e.max_hp)));
    assert_eq!(c.niche_rng().counter(), 6);
}

#[test]
fn ascension_8_gives_tough_hp_and_block_and_9_deadly_damage() {
    // `GetValueIfAscension(ToughEnemies, ..)` is Ascension 8 (HP 44-48, Slice block 6) and
    // `DeadlyEnemies` is 9 (Slice damage 7).
    let front = [MonsterSpawn::new("NIBBIT").in_front()];
    let a7 = fight(&front, 7);
    assert!((42..=46).contains(&a7.enemies()[0].max_hp));
    let mut a8 = fight(&front, 8);
    assert!((44..=48).contains(&a8.enemies()[0].max_hp));
    a8.end_turn().unwrap();
    assert_eq!(a8.player().hp, 80 - 6);
    assert_eq!(a8.enemies()[0].block, 6);
    let mut a9 = fight(&front, 9);
    a9.end_turn().unwrap();
    assert_eq!(a9.player().hp, 80 - 7);
}

#[test]
fn intent_damage_shows_strength_weak_and_vulnerable() {
    // `AttackIntent.GetSingleDamage`: the Butt's 12, plus 3 Strength, then x1.5 Vulnerable on the
    // player and x0.75 Weak on the monster: 15 x 1.5 x 0.75 = 16.875, shown as 16.
    let mut c = fight(&[MonsterSpawn::new("NIBBIT").alone()], 0);
    let shown = |c: &Combat| {
        let intents = c.intents(0);
        assert_eq!(intents.len(), 1);
        assert_eq!(intents[0].kind, IntentKind::Attack);
        (intents[0].damage, intents[0].hits)
    };
    assert_eq!(shown(&c), (Some(12), 1));
    c.apply_enemy_power(0, STRENGTH, 3);
    assert_eq!(shown(&c), (Some(15), 1));
    c.apply_player_power(VULNERABLE, 1);
    assert_eq!(shown(&c), (Some(22), 1));
    c.apply_enemy_power(0, WEAK, 1);
    assert_eq!(shown(&c), (Some(16), 1));
}

#[test]
fn a_non_attack_intent_has_no_damage() {
    let c = fight(&nibbits(), 0);
    let hiss = c.intents(1);
    assert_eq!(hiss.len(), 1);
    assert_eq!(
        (hiss[0].kind, hiss[0].damage, hiss[0].hits),
        (IntentKind::Buff, None, 0)
    );
    let slice = c.intents(0);
    assert_eq!(slice.len(), 2, "Slice shows an attack and a defend");
    assert_eq!(slice[1].kind, IntentKind::Defend);
}

#[test]
fn a_monster_without_a_program_is_refused_naming_it() {
    // The Forgotten is an Act 2 or 3 monster (4.7), so `monsters.toml` has no entry for it
    // until then; move this to another unmodelled monster if that ever changes.
    let err = try_fight(&[MonsterSpawn::new("THE_FORGOTTEN")], 0)
        .err()
        .unwrap();
    assert!(err.to_string().contains("THE_FORGOTTEN"), "{err}");
    let err = try_fight(&[MonsterSpawn::new("NOT_A_MONSTER")], 0)
        .err()
        .unwrap();
    assert!(err.to_string().contains("NOT_A_MONSTER"), "{err}");
}

#[test]
fn a_fight_of_dummies_has_no_monsters_and_no_intents() {
    let dir = root().join("../data/v0.111.1");
    let cards = CardDb::load(&dir.join("cards.json")).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let c = Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(&deck),
        CombatRngs::from_run_seed(SEED),
    )
    .unwrap();
    assert_eq!(c.next_move(0), None);
    assert!(c.intents(0).is_empty());
    assert_eq!(c.monster_id(0), None);
}

// ---- Helpers for the monsters below -------------------------------------------------------------

// ---- The Ruby Raiders ---------------------------------------------------------------------------

#[test]
fn an_assassin_raider_kills_shot_for_10_every_turn() {
    // `AssassinRubyRaider`: 18-23 HP, `KillshotDamage` 10, one move that follows itself.
    let mut c = fight(&[MonsterSpawn::new("ASSASSIN_RUBY_RAIDER")], 0);
    assert!((18..=23).contains(&c.enemies()[0].max_hp));
    let (hps, moves) = turns(&mut c, 3);
    assert_eq!(hps, [70, 60, 50]);
    assert_eq!(moves, ["KILLSHOT_MOVE"; 3]);
}

#[test]
fn an_axe_raider_swings_twice_then_swings_big() {
    // `AxeRubyRaider`: Swing 1 and 2 are 5 damage and 5 block, Big Swing 12 damage; a ring. The
    // block is cleared at the start of each enemy side, so Big Swing leaves none.
    let mut c = fight(&[MonsterSpawn::new("AXE_RUBY_RAIDER")], 0);
    let mut seen = Vec::new();
    for _ in 0..3 {
        c.end_turn().unwrap();
        seen.push((
            c.player().hp,
            c.enemies()[0].block,
            c.next_move(0).unwrap().to_string(),
        ));
    }
    assert_eq!(
        seen,
        [
            (75, 5, "SWING_2".to_string()),
            (70, 5, "BIG_SWING".to_string()),
            (58, 0, "SWING_1".to_string()),
        ]
    );
}

#[test]
fn a_brute_raider_beats_then_roars_three_strength_then_beats_harder() {
    // `BruteRubyRaider`: Beat 7, Roar (3 Strength), Beat with that Strength: 10.
    let mut c = fight(&[MonsterSpawn::new("BRUTE_RUBY_RAIDER")], 0);
    let (hps, moves) = turns(&mut c, 3);
    assert_eq!(hps, [73, 73, 63]);
    assert_eq!(moves, ["ROAR_MOVE", "BEAT_MOVE", "ROAR_MOVE"]);
    assert_eq!(c.enemies()[0].power(STRENGTH), 3);
}

#[test]
fn a_crossbow_raider_reloads_for_3_block_then_fires_for_14() {
    // `CrossbowRubyRaider` starts on `RELOAD_MOVE` (`GenerateMoveStateMachine` passes it as the
    // initial state), then Fire (14), then Reload...
    let mut c = fight(&[MonsterSpawn::new("CROSSBOW_RUBY_RAIDER")], 0);
    assert_eq!(c.next_move(0), Some("RELOAD_MOVE"));
    c.end_turn().unwrap();
    assert_eq!((c.player().hp, c.enemies()[0].block), (80, 3));
    c.end_turn().unwrap();
    assert_eq!((c.player().hp, c.enemies()[0].block), (66, 0));
    assert_eq!(c.next_move(0), Some("RELOAD_MOVE"));
}

#[test]
fn a_tracker_raider_puts_2_frail_on_the_player_then_hounds_for_8_hits_of_1() {
    // `TrackerRubyRaider`: Track (2 Frail), then Hounds forever: `HoundsDamage` 1 x `HoundsRepeat` 8.
    let mut c = fight(&[MonsterSpawn::new("TRACKER_RUBY_RAIDER")], 0);
    c.end_turn().unwrap();
    assert_eq!((c.player().hp, c.player().power(FRAIL)), (80, 2));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 72);
    assert_eq!(
        c.player().power(FRAIL),
        1,
        "the first tick was skipped, then one stack a turn"
    );
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 64);
}

#[test]
fn frail_from_a_monster_takes_a_quarter_off_the_players_block() {
    // `FrailPower.ModifyBlockMultiplicative`: 0.75 for a powered card's block; Defend's 5 is 3.
    let mut c = fight(&[MonsterSpawn::new("TRACKER_RUBY_RAIDER")], 0);
    c.end_turn().unwrap();
    c.set_energy(10);
    let card = c.make_card("DEFEND_IRONCLAD", 0).unwrap();
    c.add_to_hand(card);
    let at = c.pile_ids(Hand).len() - 1;
    c.play(at, None).unwrap();
    assert_eq!(c.player().block, 3);
}

// ---- The slimes -----------------------------------------------------------------------------------

#[test]
fn a_leaf_slime_m_spits_two_slimed_then_clumps_for_8() {
    // `LeafSlimeM`: Sticky Shot (2 Slimed to the discard pile) first, then Clump Shot 8, in turn.
    let mut c = fight(&[MonsterSpawn::new("LEAF_SLIME_M")], 0);
    assert!((32..=35).contains(&c.enemies()[0].max_hp));
    assert_eq!(c.next_move(0), Some("STICKY_SHOT"));
    c.end_turn().unwrap();
    assert_eq!((c.player().hp, count_card(&c, "SLIMED")), (80, 2));
    assert_eq!(c.next_move(0), Some("CLUMP_SHOT"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 72);
}

#[test]
fn a_twig_slime_s_tackles_for_4_forever() {
    // `TwigSlimeS`: 7-11 HP, `TackleDamage` 4.
    let mut c = fight(&[MonsterSpawn::new("TWIG_SLIME_S")], 0);
    assert!((7..=11).contains(&c.enemies()[0].max_hp));
    assert_eq!(turns(&mut c, 3).0, [76, 72, 68]);
}

#[test]
fn a_leaf_slime_s_picks_tackle_or_goop_on_monster_ai_and_never_repeats() {
    // `LeafSlimeS`: a random node of two `CannotRepeat` branches of weight 1, so the opening move is
    // `NextFloat(2)`: at most 1 is Tackle (3 damage), otherwise Goop (1 Slimed).
    fn exp(m: &str) -> Exp {
        match m {
            "TACKLE_MOVE" => Exp {
                hits: vec![3],
                ..Exp::default()
            },
            "GOOP_MOVE" => Exp {
                cards: Some(("SLIMED", 1)),
                ..Exp::default()
            },
            other => panic!("unexpected {other}"),
        }
    }
    let (mut tackle, mut goop) = (false, false);
    for seed in 0..12 {
        let c = lone("LEAF_SLIME_S", seed);
        let first = if Rng::new(seed, "monster_ai").next_float_max(2.0) <= 1.0 {
            "TACKLE_MOVE"
        } else {
            "GOOP_MOVE"
        };
        assert_eq!(c.next_move(0), Some(first), "seed {seed}");
        let moves = run_checked("LEAF_SLIME_S", seed, 10, exp);
        assert!(no_repeat(&moves), "seed {seed}: {moves:?}");
        tackle |= moves.iter().any(|m| m == "TACKLE_MOVE");
        goop |= moves.iter().any(|m| m == "GOOP_MOVE");
    }
    assert!(tackle && goop);
}

#[test]
fn a_twig_slime_m_opens_with_sticky_shot_then_pounces_at_most_twice_in_a_row() {
    // `TwigSlimeM`: Sticky Shot (1 Slimed), then a random node: Pokey Pounce (11) may repeat once,
    // Sticky Shot never twice.
    fn exp(m: &str) -> Exp {
        match m {
            "POKEY_POUNCE_MOVE" => Exp {
                hits: vec![11],
                ..Exp::default()
            },
            "STICKY_SHOT_MOVE" => Exp {
                cards: Some(("SLIMED", 1)),
                ..Exp::default()
            },
            other => panic!("unexpected {other}"),
        }
    }
    let mut longest = 0;
    for seed in 0..12 {
        let moves = run_checked("TWIG_SLIME_M", seed, 14, exp);
        assert_eq!(moves[0], "STICKY_SHOT_MOVE");
        let mut streak = 0;
        for w in moves.windows(2) {
            assert!(
                !(w[0] == "STICKY_SHOT_MOVE" && w[1] == "STICKY_SHOT_MOVE"),
                "{moves:?}"
            );
        }
        for m in &moves {
            streak = if m == "POKEY_POUNCE_MOVE" {
                streak + 1
            } else {
                0
            };
            longest = longest.max(streak);
        }
    }
    assert_eq!(longest, 2);
}

// ---- Other Overgrowth monsters ----------------------------------------------------------------------

#[test]
fn a_mawler_claws_twice_first_then_roars_at_most_once_and_never_repeats_an_attack() {
    // `Mawler`: 72 HP, Claw 2 x 4 first; then Rip and Tear (14) and Claw never twice in a row, Roar
    // (3 Vulnerable) once. Vulnerable raises the attacks that follow by half.
    fn exp(m: &str) -> Exp {
        match m {
            "CLAW_MOVE" => Exp {
                hits: vec![4, 4],
                ..Exp::default()
            },
            "RIP_AND_TEAR_MOVE" => Exp {
                hits: vec![14],
                ..Exp::default()
            },
            "ROAR_MOVE" => Exp {
                player: Some((VULNERABLE, 3)),
                ..Exp::default()
            },
            other => panic!("unexpected {other}"),
        }
    }
    assert_eq!(lone("MAWLER", 1).enemies()[0].max_hp, 72);
    let mut roared = false;
    for seed in 0..12 {
        let moves = run_checked("MAWLER", seed, 14, exp);
        assert_eq!(moves[0], "CLAW_MOVE");
        assert!(no_repeat(&moves), "seed {seed}: {moves:?}");
        let roars = moves.iter().filter(|m| *m == "ROAR_MOVE").count();
        assert!(roars <= 1, "seed {seed}: {moves:?}");
        roared |= roars == 1;
    }
    assert!(roared, "Roar is reachable");
}

#[test]
fn a_flyconid_never_opens_with_vulnerable_spores_and_keeps_its_cooldowns_unless_all_are_out() {
    // `Flyconid`: the opening node has Frail Spores (cooldown 2) and Smash; later, Vulnerable Spores
    // (cooldown 3), Frail Spores (cooldown 2) and Smash, none twice in a row. A cooldown of `c`
    // keeps a move out of the next `c` rolls after it.
    fn exp(m: &str) -> Exp {
        match m {
            "VULNERABLE_SPORES_MOVE" => Exp {
                player: Some((VULNERABLE, 2)),
                ..Exp::default()
            },
            "FRAIL_SPORES_MOVE" => Exp {
                hits: vec![8],
                player: Some((FRAIL, 2)),
                ..Exp::default()
            },
            "SMASH_MOVE" => Exp {
                hits: vec![11],
                ..Exp::default()
            },
            other => panic!("unexpected {other}"),
        }
    }
    // The weights of the random node, worked out from the rules (`RandomBranchState.GetStateWeight`):
    // a move is out while it is among the last `cooldown` moves, and none repeats. When all three
    // are out the draw is `NextFloat(0)` = 0 and the *first* branch is taken, so Vulnerable Spores
    // can follow a Smash that follows a Frail Spores that follows it (the game does the same).
    fn allowed(history: &[String]) -> (Vec<&'static str>, bool) {
        let recent = |n: usize, m: &str| history.iter().rev().take(n).any(|h| h == m);
        let mut out = Vec::new();
        if !recent(3, "VULNERABLE_SPORES_MOVE") {
            out.push("VULNERABLE_SPORES_MOVE");
        }
        if !recent(2, "FRAIL_SPORES_MOVE") {
            out.push("FRAIL_SPORES_MOVE");
        }
        if !recent(1, "SMASH_MOVE") {
            out.push("SMASH_MOVE");
        }
        let all_out = out.is_empty();
        if all_out {
            out.push("VULNERABLE_SPORES_MOVE");
        }
        (out, all_out)
    }
    let (mut vulnerable_seen, mut all_out_seen) = (false, false);
    for seed in 0..24 {
        let moves = run_checked("FLYCONID", seed, 16, exp);
        // The opening node: Frail Spores (nothing logged yet) or Smash, never Vulnerable Spores.
        assert!(
            ["FRAIL_SPORES_MOVE", "SMASH_MOVE"].contains(&moves[0].as_str()),
            "seed {seed}: {moves:?}"
        );
        for j in 1..moves.len() {
            let (ok, all_out) = allowed(&moves[..j]);
            assert!(
                ok.contains(&moves[j].as_str()),
                "seed {seed} move {j}: {moves:?}"
            );
            vulnerable_seen |= moves[j] == "VULNERABLE_SPORES_MOVE";
            all_out_seen |= all_out;
        }
    }
    assert!(vulnerable_seen);
    assert!(all_out_seen, "some seed reaches the all-weights-zero case");
}

#[test]
fn a_fuzzy_wurm_crawler_goops_inhales_seven_strength_and_goops_harder() {
    // `FuzzyWurmCrawler`: First Acid Goop 4, Inhale (7 Strength), Acid Goop (4 + 7 = 11), First
    // Acid Goop (11)...
    let mut c = fight(&[MonsterSpawn::new("FUZZY_WURM_CRAWLER")], 0);
    let (hps, moves) = turns(&mut c, 4);
    assert_eq!(hps, [76, 76, 65, 54]);
    assert_eq!(moves, ["INHALE", "ACID_GOOP", "FIRST_ACID_GOOP", "INHALE"]);
    assert_eq!(c.enemies()[0].power(STRENGTH), 7);
}

#[test]
fn a_shrinker_beetle_shrinks_the_player_until_it_dies() {
    // `ShrinkerBeetle`: Shrink (-1: the player deals 30% less, with no end), then Chomp 7 and Stomp
    // 13 in turn. A Strike's 6 is 4.2, which is 4. `ShrinkPower.AfterDeath` removes it with its
    // applier, so killing the beetle gives the damage back.
    let mut c = fight(
        &[
            MonsterSpawn::new("SHRINKER_BEETLE"),
            MonsterSpawn::new("MAWLER"),
        ],
        0,
    );
    assert_eq!(strike(&mut c, 1), 6, "before Shrink a Strike does 6");
    c.end_turn().unwrap();
    assert_eq!(c.player().power(SHRINK), -1);
    assert_eq!(strike(&mut c, 1), 4, "Shrink: 6 x 0.7");
    c.enemies_mut()[0].hp = 1;
    strike(&mut c, 0);
    assert!(c.enemies()[0].is_dead());
    assert_eq!(c.player().power(SHRINK), 0, "the beetle died");
    assert_eq!(strike(&mut c, 1), 6);
}

#[test]
fn shrink_from_a_beetle_does_not_tick_away_and_stacks_when_applied_again() {
    // A negative Shrink is "infinite" (`ShrinkPower.IsInfinite`): no tick. A second application adds
    // to the instance (`PowerCmd.FindExistingInstanceForStacking`), so two beetles make -2.
    let mut c = fight(
        &[
            MonsterSpawn::new("SHRINKER_BEETLE"),
            MonsterSpawn::new("SHRINKER_BEETLE"),
        ],
        0,
    );
    c.end_turn().unwrap();
    assert_eq!(c.player().power(SHRINK), -2);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(SHRINK), -2, "no tick");
}

// ---- Underdocks ---------------------------------------------------------------------------------------

#[test]
fn a_haunted_ship_haunts_with_weak_and_five_dazed_then_swipes_and_stomps() {
    // `HauntedShip`: Haunt (3 Weak and `HauntDazed` 5 Dazed to the discard pile), Swipe 13, Stomp
    // 4 x 3, Swipe...
    let mut c = fight(&[MonsterSpawn::new("HAUNTED_SHIP")], 0);
    c.end_turn().unwrap();
    assert_eq!((c.player().hp, c.player().power(WEAK)), (80, 3));
    assert_eq!(count_card(&c, "DAZED"), 5);
    let (hps, moves) = turns(&mut c, 3);
    assert_eq!(hps, [67, 55, 42]);
    assert_eq!(moves, ["STOMP_MOVE", "SWIPE_MOVE", "STOMP_MOVE"]);
}

#[test]
fn a_sludge_spinner_opens_with_oil_spray_and_never_repeats_a_move() {
    // `SludgeSpinner`: Oil Spray 8 and 1 Weak first, then a random node over Oil Spray, Slam (11)
    // and Rage (6 damage and 3 Strength), none twice in a row.
    fn exp(m: &str) -> Exp {
        match m {
            "OIL_SPRAY_MOVE" => Exp {
                hits: vec![8],
                player: Some((WEAK, 1)),
                ..Exp::default()
            },
            "SLAM_MOVE" => Exp {
                hits: vec![11],
                ..Exp::default()
            },
            "RAGE_MOVE" => Exp {
                hits: vec![6],
                own: Some((STRENGTH, 3)),
                ..Exp::default()
            },
            other => panic!("unexpected {other}"),
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..12 {
        let moves = run_checked("SLUDGE_SPINNER", seed, 14, exp);
        assert_eq!(moves[0], "OIL_SPRAY_MOVE");
        assert!(no_repeat(&moves), "seed {seed}: {moves:?}");
        seen.extend(moves);
    }
    assert_eq!(seen.len(), 3);
}

#[test]
fn a_calcified_cultist_chants_two_ritual_then_dark_strikes_with_growing_strength() {
    // `CalcifiedCultist`: Incantation (Ritual 2), then Dark Strike 9 forever. Ritual gives Strength at
    // the end of the cultist's own turn, but not on the turn it was applied
    // (`RitualPower.WasJustAppliedByEnemy`): turn 2 hits for 9, turn 3 for 9 + 2.
    let mut c = fight(&[MonsterSpawn::new("CALCIFIED_CULTIST")], 0);
    c.end_turn().unwrap();
    assert_eq!((c.player().hp, c.enemies()[0].power(RITUAL)), (80, 2));
    assert_eq!(c.enemies()[0].power(STRENGTH), 0);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 71);
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 60);
}

#[test]
fn a_damp_cultist_chants_five_ritual_and_strikes_for_1_growing_by_5() {
    // `DampCultist`: `IncantationAmount` 5, `DarkStrikeDamage` 1.
    let mut c = fight(&[MonsterSpawn::new("DAMP_CULTIST")], 0);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(RITUAL), 5);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 79);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 79 - 6);
}

#[test]
fn a_front_toadpole_spikens_then_spits_then_whirls_and_a_back_one_whirls_first() {
    // `Toadpole`: Spiken (+2 Thorns), Spike Spit (-2 Thorns, then 3 hits of 3), Whirl 7; the front
    // one starts with Spiken, the other with Whirl (`ToadpolesWeak` marks the first `IsFront`).
    let toadpoles = [
        MonsterSpawn::new("TOADPOLE").in_front(),
        MonsterSpawn::new("TOADPOLE"),
    ];
    let mut c = fight(&toadpoles, 0);
    assert_eq!(c.next_move(0), Some("SPIKEN_MOVE"));
    assert_eq!(c.next_move(1), Some("WHIRL_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 80 - 7, "the back Toadpole's Whirl");
    assert_eq!(c.enemies()[0].power("THORNS_POWER"), 2);
    // Thorns hit back an attacker: the Strike costs the player 2 HP.
    let hp = c.player().hp;
    strike(&mut c, 0);
    assert_eq!(c.player().hp, hp - 2);
    c.end_turn().unwrap();
    assert_eq!(
        c.enemies()[0].power("THORNS_POWER"),
        0,
        "Spike Spit took the Thorns back off"
    );
    assert_eq!(c.next_move(0), Some("WHIRL_MOVE"));
}

// ---- Extra turns -----------------------------------------------------------------------------------

#[test]
fn an_extra_turn_keeps_the_monsters_intents_and_skips_their_moves() {
    // `CombatManager.StartTurn` calls `PrepareForNextTurn` only when the turn is not an extra one
    // (`isExtraPlayerTurn`, `:739-745`), and `SwitchFromPlayerToEnemySide` skips the enemy side. Pael's
    // Eye gives the extra turn when nothing was played, once per fight. The Mawler starts on Claw
    // (2 x 4) and its next move is a random roll on `monster_ai`.
    let mut c = fight_holding(&[MonsterSpawn::new("MAWLER")], &["PAELS_EYE"]);
    assert_eq!(c.next_move(0), Some("CLAW_MOVE"));
    assert_eq!(c.monster_ai_rng().counter(), 0);
    c.end_turn().unwrap();
    assert_eq!(
        (c.round(), c.turn()),
        (1, 2),
        "an extra turn keeps the round"
    );
    assert_eq!(c.player().hp, 80, "the enemy side was skipped");
    assert_eq!(c.next_move(0), Some("CLAW_MOVE"), "the intent is kept");
    assert_eq!(c.monster_ai_rng().counter(), 0, "no roll on an extra turn");
    c.end_turn().unwrap();
    assert_eq!((c.round(), c.turn()), (2, 3));
    assert_eq!(c.player().hp, 72, "the Claw hit twice for 4");
    assert_eq!(
        c.monster_ai_rng().counter(),
        1,
        "one roll for the next real turn"
    );
}

// ---- Bronze Scales --------------------------------------------------------------------------------------

#[test]
fn bronze_scales_hurts_an_attacker_three_times_for_each_hit_it_lands() {
    // `BronzeScales.AfterRoomEntered`: 3 Thorns on its owner. `ThornsPower.BeforeDamageReceived`
    // answers every powered hit, so the Mawler's Claw (2 hits) costs it 2 x 3 HP: 72 to 66.
    let mut c = fight_holding(&[MonsterSpawn::new("MAWLER")], &["BRONZE_SCALES"]);
    assert_eq!(c.player().power("THORNS_POWER"), 3);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 80 - 8);
    assert_eq!(c.enemies()[0].hp, 72 - 6);
}

// ---- Thrash and the card source ---------------------------------------------------------------------------

#[test]
fn thrash_counts_strike_dummy_for_the_strike_it_exhausts() {
    // `Thrash.OnPlay` passes the exhausted card as the `cardSource` of `Hook.ModifyDamage`, so Strike
    // Dummy's +3 counts for an exhausted Strike: Thrash grows by 6 + 3, from 4 to 13 a hit. The first
    // play is 2 x 4 (the growth comes after the hits), the second 2 x 13.
    let mut c = fight_holding(&[MonsterSpawn::new("MAWLER")], &["STRIKE_DUMMY"]);
    let thrash = c.make_card("THRASH", 0).unwrap();
    let strike_card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.replace_pile(Hand, vec![thrash, strike_card]);
    c.set_energy(10);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 72 - 8, "the first play");
    assert_eq!(c.pile_ids(Exhaust), ["STRIKE_IRONCLAD"]);
    let played = c.pile(Discard).cards()[0];
    c.replace_pile(Hand, vec![played]);
    c.set_energy(10);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 72 - 8 - 26, "4 + 6 + 3 a hit");
}
