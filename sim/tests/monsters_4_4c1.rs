//! Behaviour tests of step 4.4c1: monsters that join the fight mid-way (Fogmog's Eye With Teeth,
//! Living Fog's Gas Bombs), leave it when they die, and the minions and Illusion that go with
//! them. Expected numbers are worked out by hand from the decompiled monster and power classes
//! named in each test, never read back from the sim.

mod common;

use common::monster_rig::*;
use sts2_sim::combat::{Combat, FightState, MonsterSpawn, PlayError};
use sts2_sim::monster::IntentKind;
use sts2_sim::pile::PileKind::Hand;

const ILLUSION: &str = "ILLUSION_POWER";
const MINION: &str = "MINION_POWER";
const SMOGGY: &str = "SMOGGY_POWER";
const STRIKES: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];
const FOG_SLOTS: [&str; 6] = ["bomb1", "bomb2", "bomb3", "bomb4", "bomb5", "livingFog"];
const FOGMOG_SLOTS: [&str; 2] = ["illusion", "fogmog"];

fn fogmog_alone() -> Combat {
    build_fight(
        &[MonsterSpawn::new("FOGMOG").in_slot("fogmog")],
        &FOGMOG_SLOTS,
        0,
        &STRIKES,
        &[],
        false,
    )
}

/// Fogmog and its Eye already in the room (the Eye in the front slot), so a test can reach the
/// Eye without waiting for Fogmog's summon.
fn fogmog_and_eye(relics: &[&str], marked: bool) -> Combat {
    build_fight(
        &[
            MonsterSpawn::new("FOGMOG").in_slot("fogmog"),
            MonsterSpawn::new("EYE_WITH_TEETH").in_slot("illusion"),
        ],
        &FOGMOG_SLOTS,
        0,
        &STRIKES,
        relics,
        marked,
    )
}

fn living_fog(
    spawns: &[MonsterSpawn],
    ascension: u8,
    deck: &[(&str, u8)],
    relics: &[&str],
) -> Combat {
    build_fight(spawns, &FOG_SLOTS, ascension, deck, relics, false)
}

fn fog_alone() -> Combat {
    living_fog(
        &[MonsterSpawn::new("LIVING_FOG").in_slot("livingFog")],
        0,
        &STRIKES,
        &[],
    )
}

fn hp_lost(c: &mut Combat) -> u32 {
    let before = c.player().hp;
    c.end_turn().unwrap();
    before - c.player().hp
}

// ---- Fogmog and Eye With Teeth -----------------------------------------------------------------

#[test]
fn fogmog_summons_an_eye_into_the_illusion_slot_that_acts_from_the_next_turn() {
    // `Fogmog.IllusionMove`: `CreatureCmd.Add<EyeWithTeeth>(state, "illusion")`. The Eye joins on
    // the enemy side's turn, so it does not act in it (`Creature.TakeTurn` skips
    // `SpawnedThisTurn`), and its first roll comes at the next player turn. Fogmog's Swipe is 8
    // and an Eye's Distract adds 3 Dazed (`EyeWithTeeth`'s `_distractAmount`).
    let mut c = fogmog_alone();
    assert_eq!(c.next_move(0), Some("ILLUSION_MOVE"));
    assert_eq!(c.intents(0)[0].kind, IntentKind::Summon);
    assert_eq!(hp_lost(&mut c), 0, "a Summon deals no damage");
    assert_eq!(c.enemies().len(), 2);
    // `SortEnemiesBySlotName`: the "illusion" slot comes before "fogmog".
    assert_eq!(c.enemy_order(), [1, 0]);
    assert_eq!(c.enemies()[1].max_hp, 6, "EyeWithTeeth.MinInitialHp");
    assert_eq!(c.enemies()[1].power(ILLUSION), 1);
    assert_eq!(
        c.enemies()[1].power(MINION),
        1,
        "IllusionPower.AfterApplied"
    );
    assert_eq!(
        count_card(&c, "DAZED"),
        0,
        "the Eye did not act on its first turn"
    );
    // Turn 2: Fogmog swipes (8) and gains Strength; the Eye adds 3 Dazed to the discard pile.
    assert_eq!(c.next_move(1), Some("DISTRACT_MOVE"));
    assert_eq!(hp_lost(&mut c), 8);
    assert_eq!(count_card(&c, "DAZED"), 3);
    assert_eq!(c.enemies()[0].power(STRENGTH), 1, "Swipe's Strength");
    assert!(c.unmodelled().is_empty());
}

#[test]
fn an_eye_with_teeth_revives_at_full_hp_on_the_turn_after_it_dies_and_resumes_distract() {
    // `IllusionPower.AfterDeath`: the dead Eye stays in `Enemies`, its move becomes `REVIVE_MOVE`
    // (a Heal intent) and the enemy side performs it, healing to max HP. `ShouldPowerBeRemoved
    // OnDeath` keeps its buffs (Illusion), and `MinionPower` keeps itself.
    let mut c = living_fog(
        &[
            MonsterSpawn::new("LIVING_FOG").in_slot("livingFog"),
            MonsterSpawn::new("EYE_WITH_TEETH"),
        ],
        0,
        &STRIKES,
        &[],
    );
    assert_eq!(strike(&mut c, 1), 6);
    assert!(c.enemies()[1].is_dead());
    assert_eq!(c.state(), FightState::Ongoing, "Living Fog still stands");
    assert!(
        c.enemy_order().contains(&1),
        "an Illusion stays in the room"
    );
    assert_eq!(c.next_move(1), Some("REVIVE_MOVE"));
    assert_eq!(c.intents(1)[0].kind, IntentKind::Heal);
    assert_eq!(c.enemies()[1].power(ILLUSION), 1);
    assert_eq!(c.enemies()[1].power(MINION), 1);
    c.end_turn().unwrap();
    assert_eq!(
        c.enemies()[1].hp,
        6,
        "`ReviveMove` heals `MaxHp - CurrentHp`"
    );
    assert_eq!(c.next_move(1), Some("DISTRACT_MOVE"), "StateLog.Last()");
    assert_eq!(count_card(&c, "DAZED"), 0, "it spent the turn reviving");
    c.end_turn().unwrap();
    assert_eq!(count_card(&c, "DAZED"), 3);
}

#[test]
fn a_dead_eye_is_not_a_target_for_a_card_or_a_debuff_while_it_revives() {
    // `IllusionPower.ShouldAllowHitting` is false while reviving: no single target, no area attack
    // and no power reaches it (`Creature.IsHittable`, `CanReceivePowers`).
    let mut c = build_fight(
        &[
            MonsterSpawn::new("LIVING_FOG").in_slot("livingFog"),
            MonsterSpawn::new("EYE_WITH_TEETH"),
        ],
        &FOG_SLOTS,
        0,
        &[
            ("STRIKE_IRONCLAD", 0),
            ("STRIKE_IRONCLAD", 0),
            ("THUNDERCLAP", 0),
        ],
        &[],
        false,
    );
    c.player_mut().hp = 10_000;
    c.enemies_mut()[1].hp = 1;
    c.set_energy(10);
    let strike_at = c
        .pile_ids(Hand)
        .iter()
        .position(|i| *i == "STRIKE_IRONCLAD")
        .unwrap();
    c.play(strike_at, Some(1)).unwrap();
    assert!(c.enemies()[1].is_dead());
    let strike_at = c
        .pile_ids(Hand)
        .iter()
        .position(|i| *i == "STRIKE_IRONCLAD")
        .unwrap();
    assert_eq!(c.play(strike_at, Some(1)), Err(PlayError::InvalidTarget));
    let clap = c
        .pile_ids(Hand)
        .iter()
        .position(|i| *i == "THUNDERCLAP")
        .unwrap();
    c.play(clap, None).unwrap();
    assert_eq!(
        c.enemies()[1].power("VULNERABLE_POWER"),
        0,
        "Thunderclap skips it"
    );
    assert_eq!(
        c.enemies()[0].power("VULNERABLE_POWER"),
        1,
        "and hits Living Fog"
    );
}

#[test]
fn killing_fogmog_wins_even_with_a_living_eye_and_kills_it() {
    // `CreatureCmd.cs:571-577`: a primary enemy dies with only minions left, so they are killed
    // too, each through the whole death: Gremlin Horn gives its Energy and a card for each of the
    // two deaths (`GremlinHorn.AfterDeath`, never reading `wasRemovalPrevented`).
    let mut c = fogmog_and_eye(&["GREMLIN_HORN"], false);
    c.enemies_mut()[0].hp = 1;
    assert_eq!(c.state(), FightState::Ongoing);
    c.set_energy(10);
    let at = c
        .pile_ids(Hand)
        .iter()
        .position(|i| *i == "STRIKE_IRONCLAD")
        .unwrap();
    c.play(at, Some(0)).unwrap();
    assert_eq!(c.state(), FightState::Won);
    assert!(c.enemies()[1].is_dead(), "the minion was killed");
    assert_eq!(c.energy(), 10 - 1 + 2, "Gremlin Horn heard two deaths");
}

#[test]
fn an_eye_alone_does_not_keep_the_fight_going() {
    // `CombatManager.IsCombatEnding`: only a living primary enemy does (Minion makes the Eye
    // secondary).
    let c = build_fight(
        &[MonsterSpawn::new("EYE_WITH_TEETH")],
        &FOGMOG_SLOTS,
        0,
        &STRIKES,
        &[],
        false,
    );
    assert_eq!(c.state(), FightState::Won);
}

#[test]
fn a_minion_kill_is_not_fatal_for_feed() {
    // `MinionPower.ShouldOwnerDeathTriggerFatal` is false, so Feed's max HP is not gained
    // (`Feed.OnPlay`); a primary enemy's death gives the 3 (`MaxHp` var).
    for (target, expected) in [(1usize, 0u32), (0, 3)] {
        let mut c = fogmog_and_eye(&[], false);
        c.enemies_mut()[target].hp = 1;
        let feed = c.make_card("FEED", 0).unwrap();
        c.add_to_hand(feed);
        let at = c.pile_ids(Hand).iter().position(|i| *i == "FEED").unwrap();
        c.set_energy(10);
        let before = c.player().max_hp;
        c.play(at, Some(target)).unwrap();
        assert_eq!(c.player().max_hp - before, expected, "target {target}");
    }
}

#[test]
fn fogmog_moves_follow_its_graph_for_many_seeds() {
    // `Fogmog.GenerateMoveStateMachine`: Illusion, Swipe, then a random branch of Swipe-then-
    // Headbutt (0.4) or Headbutt (0.6) that cannot repeat, and Headbutt leads back to Swipe.
    fn exp(m: &str) -> Exp {
        match m {
            "ILLUSION_MOVE" => Exp::default(),
            "SWIPE_MOVE" | "SWIPE_RANDOM_MOVE" => Exp {
                hits: vec![8],
                own: Some((STRENGTH, 1)),
                ..Exp::default()
            },
            "HEADBUTT_MOVE" => Exp {
                hits: vec![14],
                ..Exp::default()
            },
            other => panic!("unexpected move {other}"),
        }
    }
    for seed in 1..=8 {
        let moves = run_checked("FOGMOG", seed, 14, exp);
        assert_eq!(&moves[..2], ["ILLUSION_MOVE", "SWIPE_MOVE"]);
        for w in moves[1..].windows(2) {
            match w[0].as_str() {
                "SWIPE_RANDOM_MOVE" => assert_eq!(w[1], "HEADBUTT_MOVE", "seed {seed}"),
                "HEADBUTT_MOVE" => assert_eq!(w[1], "SWIPE_MOVE", "seed {seed}"),
                "SWIPE_MOVE" => assert!(
                    w[1] == "SWIPE_RANDOM_MOVE" || w[1] == "HEADBUTT_MOVE",
                    "seed {seed}"
                ),
                other => panic!("{other}"),
            }
        }
    }
}

// ---- Living Fog and Gas Bomb -------------------------------------------------------------------

#[test]
fn living_fog_bloat_fills_the_first_free_slot_and_skips_when_all_are_taken() {
    // `LivingFog.BloatMove`: `GetNextSlot` once per `BloatAmount` (1), nothing when it is empty.
    // A Haunted Ship stands in "bomb2", so the bomb goes to "bomb1" and sorts before it.
    let ship = MonsterSpawn::new("HAUNTED_SHIP");
    let mut c = living_fog(
        &[
            MonsterSpawn::new("LIVING_FOG").in_slot("livingFog"),
            ship.clone().in_slot("bomb2"),
        ],
        0,
        &STRIKES,
        &[],
    );
    c.end_turn().unwrap(); // Advanced Gas
    assert_eq!(c.next_move(0), Some("BLOAT_MOVE"));
    c.end_turn().unwrap(); // Bloat
    assert_eq!(c.enemies().len(), 3);
    assert_eq!(
        c.enemy_order(),
        [2, 1, 0],
        "bomb1, the ship in bomb2, Living Fog"
    );
    assert_eq!(c.monster_id(2), Some("GAS_BOMB"));

    // All five bomb slots taken: Bloat adds nothing but still attacks (5).
    let ships: Vec<MonsterSpawn> = (1..=5)
        .map(|n| ship.clone().in_slot(&format!("bomb{n}")))
        .collect();
    let mut spawns = vec![MonsterSpawn::new("LIVING_FOG").in_slot("livingFog")];
    spawns.extend(ships);
    let mut c = living_fog(&spawns, 0, &STRIKES, &[]);
    for e in 1..=5 {
        c.enemies_mut()[e].hp = 10_000;
    }
    c.end_turn().unwrap();
    assert_eq!(c.next_move(0), Some("BLOAT_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.enemies().len(), 6, "no free slot, no bomb");
}

#[test]
fn a_gas_bomb_spawned_on_the_enemy_turn_acts_only_on_the_next_one_and_dies_in_it() {
    // `GasBomb.ExplodeMove`: an attack of `ExplodeDamage` (8), then `CreatureCmd.Kill(self)`. Living
    // Fog's turns: Advanced Gas 8, Bloat 5, Super Gas Blast 8, Bloat 5 (`LivingFog` at Ascension 0).
    let mut c = fog_alone();
    assert_eq!(hp_lost(&mut c), 8, "turn 1: Advanced Gas");
    assert_eq!(
        hp_lost(&mut c),
        5,
        "turn 2: Bloat, the bomb does not act yet"
    );
    assert_eq!(c.enemy_order(), [1, 0]);
    assert!(!c.enemies()[1].is_dead());
    assert_eq!(c.enemies()[1].power(MINION), 1, "GasBomb.AfterAddedToRoom");
    assert_eq!(c.enemies()[1].max_hp, 7, "GasBomb.MinInitialHp");
    assert_eq!(c.next_move(1), Some("EXPLODE_MOVE"));
    assert_eq!(c.intents(1)[0].kind, IntentKind::DeathBlow);
    // Turn 3: the bomb (first in the slot order) explodes for 8 and dies, then Super Gas Blast 8.
    assert_eq!(hp_lost(&mut c), 16);
    assert!(c.enemies()[1].is_dead());
    assert_eq!(
        c.enemy_order(),
        [0],
        "the bomb left the room and freed its slot"
    );
    assert!(c.enemies()[1].powers.iter().all(|p| p.id == MINION));
    assert!(c.unmodelled().is_empty());
    // Turn 4: Bloat again puts a new bomb in the freed "bomb1" slot.
    assert_eq!(hp_lost(&mut c), 5);
    assert_eq!(c.enemy_order(), [2, 0]);
}

#[test]
fn a_gas_bombs_death_is_heard_by_gremlin_horn_once() {
    // Kill is the whole death: the bomb's own explosion triggers `GremlinHorn.AfterDeath`, which
    // draws a card in the enemy turn. The hand then holds it when the next turn draws five.
    let mut c = living_fog(
        &[MonsterSpawn::new("LIVING_FOG").in_slot("livingFog")],
        0,
        &[("STRIKE_IRONCLAD", 0); 30],
        &["GREMLIN_HORN"],
    );
    for _ in 0..3 {
        c.end_turn().unwrap();
    }
    assert_eq!(
        c.pile_ids(Hand).len(),
        6,
        "5 drawn for the turn and 1 from the horn"
    );
}

#[test]
fn living_fog_numbers_at_the_deadly_ascension() {
    // `LivingFog`: Advanced Gas, Bloat and Super Gas Blast deal 9, 6 and 9 from DeadlyEnemies (9),
    // and its HP is 82 from ToughEnemies (8).
    let mut c = living_fog(
        &[MonsterSpawn::new("LIVING_FOG").in_slot("livingFog")],
        9,
        &STRIKES,
        &[],
    );
    assert_eq!(c.enemies()[0].max_hp, 82);
    assert_eq!(c.intents(0)[0].damage, Some(9));
    c.end_turn().unwrap();
    assert_eq!(c.intents(0)[0].damage, Some(6));
}

#[test]
fn smoggy_blocks_every_other_skill_after_the_first_this_turn_and_clears_at_turn_end() {
    // `LivingFog.AdvancedGasMove` applies Smoggy to the player. `SmoggyPower.AfterCardPlayed`
    // afflicts every Skill with Smog after a Skill play, `ShouldPlay` refuses them, and
    // `AfterSideTurnEnd` clears them.
    let mut c = living_fog(
        &[MonsterSpawn::new("LIVING_FOG").in_slot("livingFog")],
        0,
        &[("DEFEND_IRONCLAD", 0); 10],
        &[],
    );
    c.end_turn().unwrap();
    assert_eq!(c.player().power(SMOGGY), 1);
    c.set_energy(10);
    c.play(0, None).unwrap();
    assert_eq!(
        c.play(0, None),
        Err(PlayError::BlockedByHook),
        "the next Skill is Smogged"
    );
    // An Attack is not a Skill: playable. A Skill that enters combat now is Smogged too
    // (`SmoggyPower.AfterCardEnteredCombat`).
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(strike);
    let at = c
        .pile_ids(Hand)
        .iter()
        .position(|i| *i == "STRIKE_IRONCLAD")
        .unwrap();
    c.play(at, Some(0)).unwrap();
    let defend = c.make_card("DEFEND_IRONCLAD", 0).unwrap();
    c.add_to_hand(defend);
    let last = c.pile_ids(Hand).len() - 1;
    assert_eq!(c.play(last, None), Err(PlayError::BlockedByHook));
    // The turn ends, the Smog goes: a Skill plays again, then the rest are blocked again.
    c.end_turn().unwrap();
    c.set_energy(10);
    c.play(0, None).unwrap();
    assert_eq!(c.play(0, None), Err(PlayError::BlockedByHook));
}

#[test]
fn a_spawned_monsters_hp_comes_from_the_niche_stream_different_from_its_neighbours() {
    // `CombatState.CreateCreature`: `SetUniqueMonsterHpValue(creaturesOnSide, Rng.Niche)`. The
    // mirror draws the same value from a copy of the stream taken before the summon.
    let toml = r#"verified_against = "v0.111.1"
[monsters.INKLET]
source = "Inklet.GenerateMoveStateMachine"
[monsters.INKLET.moves]
JAB_MOVE = [ { op = "summon", monster = "HAUNTED_SHIP", slot = "x" } ]
WHIRLWIND_MOVE = [ { op = "summon", monster = "HAUNTED_SHIP", slot = "x" } ]
PIERCING_GAZE_MOVE = [ { op = "summon", monster = "HAUNTED_SHIP", slot = "x" } ]
[monsters.HAUNTED_SHIP]
source = "HauntedShip.GenerateMoveStateMachine"
[monsters.HAUNTED_SHIP.moves]
SWIPE_MOVE = [ { op = "attack", damage = "SwipeDamage" } ]
STOMP_MOVE = [ { op = "attack", damage = "StompDamage", hits = "StompRepeat" } ]
HAUNT_MOVE = [ { op = "attack", damage = "SwipeDamage" } ]
"#;
    let mut c = build_with_toml(toml, &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.start_turn();
    let inklet_hp = c.enemies()[0].max_hp as i32;
    let mut mirror = c.niche_rng().clone();
    c.end_turn().unwrap();
    assert_eq!(c.enemies().len(), 2, "the Inklet's move summoned a ship");
    let monsters =
        sts2_sim::monster::MonsterDb::load(&root().join("../data/v0.111.1/monsters.json")).unwrap();
    let v = monsters.get("HAUNTED_SHIP").unwrap().variant(0);
    let expected = mirror.next_unique_in_range(v.hp_min as i32, v.hp_max as i32, &[inklet_hp]);
    assert_eq!(c.enemies()[1].max_hp as i32, expected);
}

#[test]
fn philosophers_stone_and_fur_coat_reach_a_monster_added_mid_fight() {
    // `PhilosophersStone.AfterCreatureAddedToCombat`: Strength for an opposing creature, with no
    // applier. `FurCoat.AfterCreatureAddedToCombat`: an enemy added in a marked room drops to 1 HP.
    let mut c = fogmog_alone_with(&["PHILOSOPHERS_STONE"], false);
    c.end_turn().unwrap();
    assert_eq!(
        c.enemies()[1].power(STRENGTH),
        1,
        "the Stone's `StrengthPower` var"
    );
    let mut c = fogmog_alone_with(&["FUR_COAT"], true);
    assert_eq!(c.enemies()[0].hp, 1, "BeforeCombatStart");
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[1].hp, 1, "AfterCreatureAddedToCombat");
}

fn fogmog_alone_with(relics: &[&str], marked: bool) -> Combat {
    build_fight(
        &[MonsterSpawn::new("FOGMOG").in_slot("fogmog")],
        &FOGMOG_SLOTS,
        0,
        &STRIKES,
        relics,
        marked,
    )
}

#[test]
fn a_removed_enemy_keeps_its_index_and_leaves_the_turn_order() {
    // The enemy list only grows, so an index held by a play or a power never moves; the game's
    // `Enemies` is `enemy_order`, sorted by slot, and a dead monster is not in it.
    let mut c = build_fight(
        &[
            MonsterSpawn::new("HAUNTED_SHIP").in_slot("b"),
            MonsterSpawn::new("HAUNTED_SHIP").in_slot("a"),
        ],
        &["a", "b"],
        0,
        &STRIKES,
        &[],
        false,
    );
    assert_eq!(c.enemy_order(), [1, 0]);
    c.enemies_mut()[1].hp = 1;
    c.apply_enemy_power(1, "VULNERABLE_POWER", 2);
    strike(&mut c, 1);
    assert_eq!(c.enemy_order(), [0]);
    assert_eq!(c.enemies().len(), 2);
    assert!(
        c.enemies()[1].powers.is_empty(),
        "a dead creature's powers go"
    );
    assert_eq!(c.state(), FightState::Ongoing);
}
