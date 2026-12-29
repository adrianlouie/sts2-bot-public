//! Behaviour tests of step 4.4e: the Act 1 bosses (Kin Follower, Kin Priest, Vantom, Soul Fysh,
//! Lagavulin Matriarch in 4.4e1; Ceremonial Beast and Waterfall Giant in 4.4e2) and what they
//! bring (Intangible, Asleep, Plow, Ringing, Steam Eruption). Expected numbers are worked out by
//! hand from the decompiled monster and power classes named in each test, never read back from
//! the sim.

mod common;

use common::monster_rig::*;
use sts2_sim::combat::{Combat, FightState, MonsterSpawn, PlayError};
use sts2_sim::monster::IntentKind;
use sts2_sim::pile::PileKind::{Discard, Hand};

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
fn a_stun_during_a_monsters_own_move_still_costs_it_a_turn() {
    // `MoveState.PerformMove` sets `_performedAtLeastOnce` before the move's effects run, so a
    // stun that lands during the move (Thorns pushing the Eel under its Shriek) puts in a STUNNED
    // move that nothing has performed yet. The roll cannot leave it, the Eel shows STUNNED for the
    // next turn, and only then moves on to TERROR_MOVE.
    let mut c = lone_at("TERROR_EEL", 0);
    c.enemies_mut()[0].hp = 71;
    c.apply_player_power(THORNS, 5);
    assert_eq!(c.next_move(0), Some("CRASH_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 66, "Thorns hit the Crash's attacker");
    assert_eq!(c.enemies()[0].power("SHRIEK_POWER"), 0, "Shriek fired");
    assert_eq!(c.next_move(0), Some("STUNNED"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(c.next_move(0), Some("TERROR_MOVE"));
}

const INTANGIBLE: &str = "INTANGIBLE_POWER";

/// A Mawler (first move Claw, no powers of its own) holding `power`, and a player with 4 Strength
/// so a Strike does 10.
fn mawler_with(power: &str, amount: i32) -> Combat {
    let mut c = lone_at("MAWLER", 0);
    c.apply_enemy_power(0, power, amount);
    c.apply_player_power(STRENGTH, 4);
    c
}

#[test]
fn intangible_caps_each_hit_at_one_before_block_and_shows_in_the_intent() {
    // `IntangiblePower.ModifyDamageCap` returns 1 for its owner, and `Hook.ModifyDamageInternal`
    // applies the cap last (`CreatureCmd.Damage` asks for `ModifyDamageHookType.All`), so the hit
    // is 1 before block: 3 block loses 1, and with no block the owner loses 1 HP.
    let mut c = mawler_with(INTANGIBLE, 2);
    c.enemies_mut()[0].block = 3;
    assert_eq!(strike(&mut c, 0), 0);
    assert_eq!(c.enemies()[0].block, 2, "the Strike did 1, not 10");
    assert_eq!(strike(&mut c, 0), 0);
    assert_eq!(strike(&mut c, 0), 0);
    assert_eq!(c.enemies()[0].block, 0);
    assert_eq!(strike(&mut c, 0), 1, "no block left: 1 HP");
}

#[test]
fn intangible_on_the_player_caps_a_monsters_intent_and_hit() {
    // The cap is read for any target: each hit of a Mawler's Claw shows and does 1.
    let mut c = lone_at("MAWLER", 0);
    c.apply_player_power(INTANGIBLE, 2);
    let intent = c.intents(0);
    assert_eq!(intent[0].damage, Some(1));
    assert_eq!(hp_lost_in_a_turn(&mut c), intent[0].hits);
}

#[test]
fn intangible_ticks_down_at_each_enemy_turn_end() {
    // `IntangiblePower.AfterSideTurnEnd`: when the enemy side ends, any owner loses 1. A 2 applied
    // on the player's turn therefore covers the enemy turn that follows, one more player turn and
    // the next enemy turn is gone.
    let mut c = mawler_with(INTANGIBLE, 2);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(INTANGIBLE), 1);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(INTANGIBLE), 0);
}

const DEXTERITY: &str = "DEXTERITY_POWER";
const MINION: &str = "MINION_POWER";
const PLATING: &str = "PLATING_POWER";
const ASLEEP: &str = "ASLEEP_POWER";
const STRIKES: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];
const KIN_SLOTS: [&str; 3] = ["slot1", "slot2", "leaderSlot"];

/// `TheKinBoss`: two Followers (the one in `slot1` starts with the dance) and the Priest.
fn kin(ascension: u8) -> Combat {
    build_fight(
        &[
            MonsterSpawn::new("KIN_FOLLOWER")
                .in_slot("slot1")
                .with_flag("StartsWithDance", 1),
            MonsterSpawn::new("KIN_FOLLOWER").in_slot("slot2"),
            MonsterSpawn::new("KIN_PRIEST").in_slot("leaderSlot"),
        ],
        &KIN_SLOTS,
        ascension,
        &STRIKES,
        &[],
        false,
    )
}

#[test]
fn kin_followers_are_minions_and_the_slot1_follower_opens_with_a_dance() {
    // `KinFollower.AfterAddedToRoom` applies Minion 1. `StartsWithDance` (`TheKinBoss` sets it on
    // the `slot1` follower) starts the graph on POWER_DANCE_MOVE (`DanceStrength` Strength: 2, 3
    // from A9); the other follower starts on QUICK_SLASH_MOVE (5), then BOOMERANG_MOVE (2 x 2).
    // HP 58 to 59, 62 to 63 from A8. The Priest opens with ORB_OF_FRAILTY_MOVE (8, 9 from A9).
    let mut c = kin(0);
    assert_eq!(c.enemies()[0].power(MINION), 1);
    assert_eq!(c.enemies()[1].power(MINION), 1);
    assert_eq!(c.enemies()[2].power(MINION), 0);
    assert!((58..=59).contains(&c.enemies()[0].max_hp));
    assert_eq!(c.enemies()[2].max_hp, 190);
    assert_eq!(c.next_move(0), Some("POWER_DANCE_MOVE"));
    assert_eq!(c.next_move(1), Some("QUICK_SLASH_MOVE"));
    assert_eq!(c.next_move(2), Some("ORB_OF_FRAILTY_MOVE"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 5 + 8, "slash 5 and the orb 8");
    assert_eq!(c.enemies()[0].power(STRENGTH), 2, "the dance");
    assert_eq!(c.next_move(0), Some("QUICK_SLASH_MOVE"));
    assert_eq!(c.next_move(1), Some("BOOMERANG_MOVE"));
    let c9 = kin(9);
    assert!((62..=63).contains(&c9.enemies()[0].max_hp));
    assert_eq!(c9.enemies()[2].max_hp, 199);
    let mut c9 = c9;
    c9.end_turn().unwrap();
    assert_eq!(c9.enemies()[0].power(STRENGTH), 3);
}

#[test]
fn killing_the_kin_priest_kills_its_followers_and_wins() {
    // The Followers hold Minion, so the Priest is the only primary enemy: its death kills them
    // (`CreatureCmd.cs:571-577`) and the fight is won.
    let mut c = kin(0);
    c.enemies_mut()[2].hp = 1;
    c.apply_player_power(STRENGTH, 4);
    strike(&mut c, 2);
    assert_eq!(c.state(), FightState::Won);
    assert!(c.enemies()[0].is_dead() && c.enemies()[1].is_dead());
}

#[test]
fn kin_priest_cycles_frailty_weakness_beam_ritual() {
    // `KinPriest`: ORB_OF_FRAILTY_MOVE (8 and 1 Frail), ORB_OF_WEAKNESS_MOVE (8 and 1 Weak),
    // BEAM_MOVE (3 x 3), RITUAL_MOVE (2 Strength, 3 from A9), in a ring.
    let mut c = lone_at("KIN_PRIEST", 0);
    assert_eq!(c.enemies()[0].max_hp, 190);
    let lost: Vec<u32> = (0..5).map(|_| hp_lost_in_a_turn(&mut c)).collect();
    assert_eq!(lost, [8, 8, 9, 0, 10], "the fifth turn has the 2 Strength");
    let mut c = lone_at("KIN_PRIEST", 0);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(FRAIL), 1);
    assert_eq!(c.next_move(0), Some("ORB_OF_WEAKNESS_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.player().power(WEAK), 1);
    assert_eq!(c.next_move(0), Some("BEAM_MOVE"));
}

#[test]
fn vantom_is_slippery_and_dismember_adds_three_wounds_to_discard() {
    // `Vantom`: Slippery `SlipperyAmt` (8, 9 from A8) from `AfterAddedToRoom`; INK_BLOT_MOVE (7),
    // INKY_LANCE_MOVE (6 x 2), DISMEMBER_MOVE (26 and 3 Wounds in the discard pile), PREPARE_MOVE
    // (2 Strength), in a ring. HP 173, 183 from A8; damage 8, 7, 30 from A9.
    for (ascension, hp, slippery, blot) in [(0, 173, 8, 7), (8, 183, 9, 7), (9, 183, 9, 8)] {
        let c = lone_at("VANTOM", ascension);
        assert_eq!(c.enemies()[0].max_hp, hp);
        assert_eq!(c.enemies()[0].power(SLIPPERY), slippery);
        assert_eq!(c.intents(0)[0].damage, Some(blot));
    }
    let mut c = lone_at("VANTOM", 0);
    let lost: Vec<u32> = (0..5).map(|_| hp_lost_in_a_turn(&mut c)).collect();
    assert_eq!(lost, [7, 12, 26, 0, 9], "the fifth turn has the 2 Strength");
    assert_eq!(count_card(&c, "WOUND"), 3);
}

#[test]
fn soul_fysh_beckon_puts_one_in_draw_and_one_in_discard() {
    // `SoulFysh.BeckonMove`: one Beckon into the draw pile at a random place (`NextInt(count + 1)`
    // on the `shuffle` stream) and one into the discard pile. The draw pile is full of the turn's
    // leftovers, so the next hand draws five of its six cards.
    let mut c = lone_at("SOUL_FYSH", 0);
    assert_eq!(c.enemies()[0].max_hp, 211);
    assert_eq!(c.next_move(0), Some("BECKON_MOVE"));
    let before = c.shuffle_rng().counter();
    c.end_turn().unwrap();
    assert_eq!(c.shuffle_rng().counter() - before, 1, "one random position");
    assert_eq!(count_card(&c, "BECKON"), 2);
    assert_eq!(
        c.pile_ids(Discard)
            .iter()
            .filter(|x| **x == "BECKON")
            .count(),
        1
    );
}

#[test]
fn soul_fysh_cycles_and_fades_into_two_turns_of_intangible() {
    // `SoulFysh`: BECKON, DE_GAS_MOVE (16), GAZE_MOVE (7 and a Beckon in the discard pile),
    // FADE_MOVE (2 Intangible on itself), SCREAM_MOVE (13 and 3 Vulnerable), in a ring. A9 adds
    // 2 damage to each attack. Fade's 2 loses one at the end of the enemy turn that applies it.
    let mut c = lone_at("SOUL_FYSH", 0);
    c.end_turn().unwrap();
    assert_eq!(c.next_move(0), Some("DE_GAS_MOVE"));
    assert_eq!(c.intents(0)[0].damage, Some(16));
    c.end_turn().unwrap();
    assert_eq!(c.next_move(0), Some("GAZE_MOVE"));
    assert_eq!(c.intents(0)[0].damage, Some(7));
    c.end_turn().unwrap();
    assert_eq!(count_card(&c, "BECKON"), 3);
    assert_eq!(c.next_move(0), Some("FADE_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(INTANGIBLE), 1);
    assert_eq!(c.next_move(0), Some("SCREAM_MOVE"));
    assert_eq!(c.intents(0)[0].damage, Some(13));
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power(INTANGIBLE), 0);
    assert_eq!(c.player().power(VULNERABLE), 3);
    let c9 = lone_at("SOUL_FYSH", 9);
    assert_eq!(c9.enemies()[0].max_hp, 221);
}

#[test]
fn lagavulin_sleeps_three_turns_losing_plating_on_the_third_then_slashes() {
    // `LagavulinMatriarch`: Plating 12 and Asleep 3 from `Sleep`. `AsleepPower` loses a stack at
    // the end of its owner's side, and `BeforeSideTurnEndVeryEarly` removes the Plating on the
    // turn the last stack goes (before `PlatingPower.BeforeSideTurnEndEarly` would give the block).
    // `SLEEP_BRANCH` reads `HasPower<AsleepPower>`, so the roll after that turn is SLASH_MOVE (19,
    // 21 from A9). HP 222, 233 from A8. Then DISEMBOWEL (9 x 2), SLASH2 (12 and 12 block), SOUL_SIPHON.
    let mut c = lone_at("LAGAVULIN_MATRIARCH", 0);
    assert_eq!(c.enemies()[0].max_hp, 222);
    assert_eq!(c.enemies()[0].power(PLATING), 12);
    assert_eq!(c.enemies()[0].power(ASLEEP), 3);
    assert_eq!(c.next_move(0), Some("SLEEP_MOVE"));
    // Plating loses a stack each round, so the block it gives is 12, then 11.
    for (left, block) in [(2, 12), (1, 11)] {
        assert_eq!(hp_lost_in_a_turn(&mut c), 0);
        assert_eq!(c.enemies()[0].power(ASLEEP), left);
        assert_eq!(c.enemies()[0].block, block, "Plating gave its block");
        assert_eq!(c.next_move(0), Some("SLEEP_MOVE"));
    }
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(c.enemies()[0].power(ASLEEP), 0);
    assert_eq!(
        c.enemies()[0].power(PLATING),
        0,
        "removed before it gave block"
    );
    assert_eq!(c.enemies()[0].block, 0);
    assert_eq!(c.next_move(0), Some("SLASH_MOVE"));
    let lost: Vec<u32> = (0..3).map(|_| hp_lost_in_a_turn(&mut c)).collect();
    assert_eq!(lost, [19, 18, 12]);
    assert_eq!(c.enemies()[0].block, 12, "Slash2's block");
    assert_eq!(c.next_move(0), Some("SOUL_SIPHON_MOVE"));
}

#[test]
fn damaging_a_sleeping_lagavulin_strips_plating_and_stuns_into_slash() {
    // `AsleepPower.AfterDamageReceived`: unblocked damage removes the Plating, stuns the owner
    // into SLASH_MOVE and removes Asleep. A hit that block absorbed does nothing.
    let mut c = lone_at("LAGAVULIN_MATRIARCH", 0);
    c.apply_player_power(STRENGTH, 4);
    c.enemies_mut()[0].block = 50;
    strike(&mut c, 0);
    assert_eq!(c.enemies()[0].power(ASLEEP), 3);
    assert_eq!(c.enemies()[0].power(PLATING), 12);
    c.enemies_mut()[0].block = 0;
    assert_eq!(strike(&mut c, 0), 10);
    assert_eq!(c.enemies()[0].power(ASLEEP), 0);
    assert_eq!(c.enemies()[0].power(PLATING), 0);
    assert_eq!(c.next_move(0), Some("STUNNED"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 0, "the stunned turn");
    assert_eq!(c.next_move(0), Some("SLASH_MOVE"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 19);
}

#[test]
fn soul_siphon_takes_two_strength_and_dexterity_and_gives_two_strength() {
    // `LagavulinMatriarch.SoulSiphonMove`: -2 Strength and -2 Dexterity on the player, +2 Strength
    // on itself; the next SLASH_MOVE is 19 + 2.
    let mut c = lone_at("LAGAVULIN_MATRIARCH", 0);
    c.apply_player_power(STRENGTH, 4);
    strike(&mut c, 0);
    while c.next_move(0) != Some("SOUL_SIPHON_MOVE") {
        c.end_turn().unwrap();
    }
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(c.player().power(STRENGTH), 2);
    assert_eq!(c.player().power(DEXTERITY), -2);
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
    assert_eq!(c.next_move(0), Some("SLASH_MOVE"));
    assert_eq!(c.intents(0)[0].damage, Some(21));
}

// ---- Step 4.4e2: Ceremonial Beast and Waterfall Giant -----------------------------------------------

const PLOW: &str = "PLOW_POWER";
const RINGING: &str = "RINGING_POWER";
const TANGLED: &str = "TANGLED_POWER";
const STEAM_ERUPTION: &str = "STEAM_ERUPTION_POWER";

/// Plays the first card of this id in the hand; a Strike hits enemy 0, anything else has no target.
fn play_card(c: &mut Combat, id: &str) -> Result<(), PlayError> {
    c.set_energy(10);
    let at = c
        .pile_ids(Hand)
        .iter()
        .position(|card| *card == id)
        .expect("the card is in the hand");
    let target = (id == "STRIKE_IRONCLAD").then_some(0);
    c.play(at, target).map(|_| ())
}

/// Ends turns until the monster's next move is `move_id`.
fn until_next_move(c: &mut Combat, move_id: &str) {
    while c.next_move(0) != Some(move_id) {
        c.end_turn().unwrap();
    }
}

#[test]
fn ceremonial_beast_stamps_then_plows_gaining_strength() {
    // `CeremonialBeast.StampMove` applies `PlowAmount` (150 at A0) Plow to itself. `PlowMove` hits
    // for `PlowDamage` (18) and then gives `PlowStrength` (2) Strength, so the second Plow shows
    // and does 18 + 2 = 20 and leaves 4 Strength.
    let mut c = lone_at("CEREMONIAL_BEAST", 0);
    assert_eq!(c.next_move(0), Some("STAMP_MOVE"));
    assert_eq!(c.intents(0)[0].kind, IntentKind::Buff);
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(c.enemies()[0].power(PLOW), 150);
    assert_eq!(c.intents(0)[0].damage, Some(18));
    assert_eq!(hp_lost_in_a_turn(&mut c), 18);
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
    assert_eq!(c.intents(0)[0].damage, Some(20));
    assert_eq!(hp_lost_in_a_turn(&mut c), 20);
    assert_eq!(c.enemies()[0].power(STRENGTH), 4);
}

#[test]
fn crossing_plow_strips_strength_and_stuns_into_beast_cry() {
    // `PlowPower.AfterDamageReceived`: unblocked damage that leaves the owner at or below the
    // power's amount removes its Strength and the Plow and stuns it into BEAST_CRY_MOVE. A hit that
    // block absorbed does nothing.
    let mut c = lone_at("CEREMONIAL_BEAST", 0);
    c.apply_player_power(STRENGTH, 4);
    c.end_turn().unwrap();
    c.apply_enemy_power(0, STRENGTH, 2);
    c.enemies_mut()[0].hp = 160;
    c.enemies_mut()[0].block = 50;
    assert_eq!(strike(&mut c, 0), 0);
    assert_eq!(c.enemies()[0].power(PLOW), 150, "a blocked hit leaves Plow");
    c.enemies_mut()[0].block = 0;
    assert_eq!(strike(&mut c, 0), 10);
    assert_eq!(c.enemies()[0].hp, 150);
    assert_eq!(c.enemies()[0].power(PLOW), 0);
    assert_eq!(c.enemies()[0].power(STRENGTH), 0);
    assert_eq!(c.next_move(0), Some("STUNNED"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 0, "the stunned turn");
    assert_eq!(c.next_move(0), Some("BEAST_CRY_MOVE"));
}

#[test]
fn thorns_breaking_plow_mid_plow_still_gives_the_plow_strength() {
    // `MoveState.PerformMove` marks the Plow performed first. Thorns on the Plow's hit crosses the
    // threshold: Strength and Plow go and the Beast is stunned, but `PlowMove` goes on and its
    // last line gives the 2 Strength after the strip.
    let mut c = lone_at("CEREMONIAL_BEAST", 0);
    c.apply_player_power(THORNS, 5);
    c.end_turn().unwrap();
    c.enemies_mut()[0].hp = 155;
    assert_eq!(hp_lost_in_a_turn(&mut c), 18);
    assert_eq!(c.enemies()[0].hp, 150);
    assert_eq!(c.enemies()[0].power(PLOW), 0);
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
    assert_eq!(c.next_move(0), Some("STUNNED"));
}

#[test]
fn ringing_lets_only_the_first_card_of_the_turn_be_played_then_clears() {
    // `RingingPower`: `AfterApplied` and `AfterCardEnteredCombat` afflict every card in
    // `PlayerCombatState.AllCards` (hand, draw, discard, exhaust, play) that has none, `ShouldPlay`
    // refuses an afflicted card once a play started this turn, and the end of its owner's turn
    // removes the power and the afflictions.
    let mut c = lone_at("MAWLER", 0);
    c.apply_player_power(RINGING, 1);
    play_card(&mut c, "STRIKE_IRONCLAD").unwrap();
    assert!(matches!(
        play_card(&mut c, "STRIKE_IRONCLAD"),
        Err(PlayError::BlockedByHook)
    ));
    let defend = c.make_card("DEFEND_IRONCLAD", 0).unwrap();
    c.add_to_hand(defend);
    assert!(matches!(
        play_card(&mut c, "DEFEND_IRONCLAD"),
        Err(PlayError::BlockedByHook)
    ));
    c.end_turn().unwrap();
    assert_eq!(c.player().power(RINGING), 0);
    play_card(&mut c, "STRIKE_IRONCLAD").unwrap();
    play_card(&mut c, "STRIKE_IRONCLAD").unwrap();
}

#[test]
fn ringing_leaves_an_entangled_card_alone() {
    // `RingingPower.AfterApplied` only afflicts a card with no affliction: an Entangled Strike
    // keeps it, is not a Ringing card, and so plays after the turn's first card.
    let mut c = lone_at("MAWLER", 0);
    let defend = c.make_card("DEFEND_IRONCLAD", 0).unwrap();
    c.add_to_hand(defend);
    c.apply_player_power(TANGLED, 1);
    c.apply_player_power(RINGING, 1);
    play_card(&mut c, "DEFEND_IRONCLAD").unwrap();
    play_card(&mut c, "STRIKE_IRONCLAD").unwrap();
}

#[test]
fn waterfall_giant_cycle_builds_steam_eruption_and_pressure_gun_grows_by_five() {
    // `WaterfallGiant` at A0: Pressurize gives 15 Steam Eruption, every later move 3. The cycle is
    // Stomp 15 (+ Weak), Ram 10, Siphon, Pressure Gun 20, Pressure Up 13, then Stomp again. Each
    // Pressure Gun adds `PressureGunIncrease` (5) to `CurrentPressureGunDamage`, which the intent
    // shows (`intent_damage`, the data holds 0).
    let mut c = lone_at("WATERFALL_GIANT", 0);
    let expected = [
        ("PRESSURIZE_MOVE", 0, 15),
        ("STOMP_MOVE", 15, 18),
        ("RAM_MOVE", 10, 21),
        ("SIPHON_MOVE", 0, 24),
        ("PRESSURE_GUN_MOVE", 20, 27),
        ("PRESSURE_UP_MOVE", 13, 30),
        ("STOMP_MOVE", 15, 33),
        ("RAM_MOVE", 10, 36),
        ("SIPHON_MOVE", 0, 39),
        ("PRESSURE_GUN_MOVE", 25, 42),
    ];
    for (move_id, damage, steam) in expected {
        assert_eq!(c.next_move(0), Some(move_id));
        if move_id == "PRESSURE_GUN_MOVE" {
            assert_eq!(c.intents(0)[0].damage, Some(damage));
        }
        assert_eq!(hp_lost_in_a_turn(&mut c), damage, "{move_id}");
        assert_eq!(c.enemies()[0].power(STEAM_ERUPTION), steam, "{move_id}");
        if move_id == "STOMP_MOVE" {
            assert_eq!(c.player().power(WEAK), 1, "Stomp weakens the player");
        }
    }
}

#[test]
fn siphon_heals_up_to_max_hp() {
    // `CreatureCmd.Heal` gives `SiphonHeal` (10 at A0 for one player) but never past max HP.
    let mut c = lone_at("WATERFALL_GIANT", 0);
    until_next_move(&mut c, "SIPHON_MOVE");
    c.enemies_mut()[0].hp = 235;
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 240);
}

#[test]
fn killing_the_giant_revives_it_about_to_blow_then_it_explodes_for_its_steam_and_dies() {
    // `SteamEruptionPower.AfterDeath` calls `TriggerAboutToBlowState`: HP and max HP become
    // 999999999 and the move is forced to ABOUT_TO_BLOW_MOVE. `ShouldCreatureBeRemovedFromCombat
    // AfterDeath` is false, `ShouldPowerBeRemovedAfterOwnerDeath` is false (the other powers go)
    // and `ShouldStopCombatFromEnding` is true. ABOUT_TO_BLOW stores the stacks and removes the
    // power; EXPLODE_MOVE is a DeathBlow for them and then kills the Giant.
    let mut c = lone_at("WATERFALL_GIANT", 0);
    c.apply_player_power(STRENGTH, 4);
    c.end_turn().unwrap();
    c.apply_enemy_power(0, WEAK, 1);
    c.enemies_mut()[0].hp = 5;
    play_card(&mut c, "STRIKE_IRONCLAD").unwrap();
    assert_eq!(c.state(), FightState::Ongoing);
    assert!(c.in_room(0));
    assert_eq!(c.enemies()[0].hp, 999_999_999);
    assert_eq!(c.enemies()[0].max_hp, 999_999_999);
    assert_eq!(c.enemies()[0].power(STEAM_ERUPTION), 15);
    assert_eq!(c.enemies()[0].power(WEAK), 0, "only Steam Eruption stays");
    assert_eq!(c.next_move(0), Some("ABOUT_TO_BLOW_MOVE"));
    assert_eq!(c.intents(0)[0].kind, IntentKind::Stun);
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(c.enemies()[0].power(STEAM_ERUPTION), 0);
    assert_eq!(c.next_move(0), Some("EXPLODE_MOVE"));
    assert_eq!(c.intents(0)[0].kind, IntentKind::DeathBlow);
    assert_eq!(c.intents(0)[0].damage, Some(15));
    c.apply_player_power(VULNERABLE, 3);
    assert_eq!(
        c.intents(0)[0].damage,
        Some(22),
        "a DeathBlow is powered like an attack"
    );
    assert_eq!(hp_lost_in_a_turn(&mut c), 22);
    assert_eq!(c.state(), FightState::Won);
}

#[test]
fn a_giant_killed_on_its_own_turn_still_waits_a_turn_before_exploding() {
    // Thorns kills the Giant during Ram. The forced ABOUT_TO_BLOW is unperformed, so the next roll
    // cannot leave it; Ram's own Steam Eruption (+3) lands after the revive and is stored.
    let mut c = lone_at("WATERFALL_GIANT", 0);
    c.apply_player_power(THORNS, 5);
    until_next_move(&mut c, "RAM_MOVE");
    c.enemies_mut()[0].hp = 3;
    assert_eq!(hp_lost_in_a_turn(&mut c), 10);
    assert_eq!(c.state(), FightState::Ongoing);
    assert_eq!(c.next_move(0), Some("ABOUT_TO_BLOW_MOVE"));
    assert_eq!(hp_lost_in_a_turn(&mut c), 0);
    assert_eq!(c.next_move(0), Some("EXPLODE_MOVE"));
    assert_eq!(c.intents(0)[0].damage, Some(21));
    assert_eq!(hp_lost_in_a_turn(&mut c), 21);
    assert_eq!(c.state(), FightState::Won);
}
