//! Behaviour tests of step 4.4b: start-of-fight setup, encounter flags and the monsters that need
//! them. Expected numbers are worked out by hand from the decompiled monster and power classes
//! named in each test, never read back from the sim.

mod common;

use common::monster_rig::*;
use sts2_sim::card::Cost;
use sts2_sim::combat::{Combat, FightState, MonsterSetupError, MonsterSpawn};
use sts2_sim::monster::IntentKind;
use sts2_sim::pile::PileKind::Hand;

const STRENGTH: &str = "STRENGTH_POWER";
const PLATING: &str = "PLATING_POWER";
const CONSTRICT: &str = "CONSTRICT_POWER";
const TANGLED: &str = "TANGLED_POWER";
const RAVENOUS: &str = "RAVENOUS_POWER";
const FREE_ATTACK: &str = "FREE_ATTACK_POWER";

// ---- The setup and flag machinery, on a synthetic entry ---------------------------------------

/// An Inklet entry whose setup, flags and start rows the tests choose, so the wiring is checked
/// without depending on which real monsters `monsters.toml` models yet.
fn inklet_toml(extra: &str) -> String {
    format!(
        r#"verified_against = "v0.111.1"
[monsters.INKLET]
source = "Inklet.GenerateMoveStateMachine"
{extra}
[monsters.INKLET.moves]
JAB_MOVE = [ {{ op = "attack", damage = "JabDamage" }} ]
WHIRLWIND_MOVE = [ {{ op = "attack", damage = "WhirlwindDamage", hits = 3 }} ]
PIERCING_GAZE_MOVE = [ {{ op = "attack", damage = "PiercingGazeDamage" }} ]
"#
    )
}

#[test]
fn a_monsters_setup_runs_when_the_first_turn_starts_not_before() {
    // `CombatManager.StartCombatInternal` runs each creature's `AfterAddedToRoom` before the first
    // turn (`:586-594`): here 5 block and 2 Strength, as Cubex's block and Artifact come. The
    // block is lost: `IsInProgress` is not set yet, so `GainBlock` returns (`CreatureCmd.cs:670`).
    let toml = inklet_toml(
        r#"setup = [
  { op = "block", amount = 5 },
  { op = "apply_power", power = "STRENGTH_POWER", amount = 2, to = "self" },
]"#,
    );
    let mut c = build_with_toml(&toml, &[MonsterSpawn::new("INKLET")], 0).unwrap();
    assert_eq!(
        (c.enemies()[0].block, c.enemies()[0].power(STRENGTH)),
        (0, 0)
    );
    c.start_turn();
    assert_eq!(
        (c.enemies()[0].block, c.enemies()[0].power(STRENGTH)),
        (0, 2)
    );
}

#[test]
fn a_setup_runs_once_not_at_every_turn_start() {
    let toml = inklet_toml(
        r#"setup = [ { op = "apply_power", power = "STRENGTH_POWER", amount = 2, to = "self" } ]"#,
    );
    let mut c = build_with_toml(&toml, &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.start_turn();
    c.player_mut().hp = 10_000;
    c.end_turn().unwrap();
    c.end_turn().unwrap();
    // Two enemy turns later the stacks are still the setup's 2, so it did not run again.
    assert_eq!(c.enemies()[0].power(STRENGTH), 2);
}

#[test]
fn a_start_flag_picks_the_first_move_and_no_flag_keeps_the_default() {
    // `InkletsNormal` sets `MiddleInklet` on the middle one, which starts on Whirlwind
    // (`Inklet.GenerateMoveStateMachine`); the others start on Jab.
    let toml = inklet_toml(
        r#"flags = ["MiddleInklet"]
start = [ { flag = "MiddleInklet", value = 1, state = "WHIRLWIND_MOVE" } ]"#,
    );
    let spawns = [
        MonsterSpawn::new("INKLET"),
        MonsterSpawn::new("INKLET").with_flag("MiddleInklet", 1),
        MonsterSpawn::new("INKLET"),
    ];
    let c = build_with_toml(&toml, &spawns, 0).unwrap();
    assert_eq!(c.next_move(0), Some("JAB_MOVE"));
    assert_eq!(c.next_move(1), Some("WHIRLWIND_MOVE"));
    assert_eq!(c.next_move(2), Some("JAB_MOVE"));
}

#[test]
fn a_flag_the_monster_does_not_declare_is_refused_naming_it() {
    let toml = inklet_toml("");
    let err = build_with_toml(
        &toml,
        &[MonsterSpawn::new("INKLET").with_flag("MiddleInklet", 1)],
        0,
    )
    .unwrap_err();
    assert!(matches!(err, MonsterSetupError::UnknownFlag { .. }));
    let text = err.to_string();
    assert!(
        text.contains("INKLET") && text.contains("MiddleInklet"),
        "{text}"
    );
}

#[test]
fn lower_hp_takes_hp_off_but_leaves_one_and_the_max() {
    // `PunchConstruct.AfterAddedToRoom`: `SetCurrentHpInternal(Math.Max(1, CurrentHp - reduction))`.
    let toml = inklet_toml(
        r#"flags = ["StartingHpReduction"]
setup = [ { op = "lower_hp", amount = { flag = "StartingHpReduction" } } ]"#,
    );
    let hp_after = |reduction: i32| {
        let mut c = build_with_toml(
            &toml,
            &[MonsterSpawn::new("INKLET").with_flag("StartingHpReduction", reduction)],
            0,
        )
        .unwrap();
        c.start_turn();
        (c.enemies()[0].hp, c.enemies()[0].max_hp)
    };
    let (full, max) = hp_after(0);
    assert_eq!(full, max, "an unset or zero reduction changes nothing");
    assert_eq!(hp_after(6), (max - 6, max));
    assert_eq!(hp_after(500), (1, max));
}

#[test]
fn an_if_ascension_setup_amount_switches_at_ascension_8() {
    // `SewerClam.AfterAddedToRoom`: `GetValueIfAscension(ToughEnemies, 9, 8)`. Shown through a
    // power amount, because a setup's Block is lost (`IsInProgress` is not set yet).
    let toml = inklet_toml(
        r#"setup = [ { op = "apply_power", power = "STRENGTH_POWER", amount = { from_ascension = 8, then = 9, otherwise = 8 }, to = "self" } ]"#,
    );
    for (ascension, amount) in [(0, 8), (7, 8), (8, 9), (10, 9)] {
        let mut c = build_with_toml(&toml, &[MonsterSpawn::new("INKLET")], ascension).unwrap();
        c.start_turn();
        assert_eq!(
            c.enemies()[0].power(STRENGTH),
            amount,
            "Ascension {ascension}"
        );
    }
}

// ---- Artifact and Slippery -----------------------------------------------------------------------

/// A started fight against one Inklet with an empty setup, for tests of a power on its own.
fn inklet_started() -> Combat {
    let mut c = build_with_toml(&inklet_toml(""), &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.start_turn();
    c
}

#[test]
fn artifact_cancels_one_debuff_and_is_spent() {
    // `ArtifactPower.TryModifyPowerAmountReceived` zeroes a debuff for its owner and
    // `AfterModifyingPowerAmountReceived` takes a stack: one Vulnerable is lost, the next lands.
    let mut c = inklet_started();
    c.apply_enemy_power(0, ARTIFACT, 1);
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 0);
    assert_eq!(c.enemies()[0].power(ARTIFACT), 0, "its last stack is gone");
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 2);
}

#[test]
fn artifact_with_two_stacks_cancels_two_debuffs() {
    let mut c = inklet_started();
    c.apply_enemy_power(0, ARTIFACT, 2);
    c.apply_enemy_power(0, WEAK, 1);
    c.apply_enemy_power(0, VULNERABLE, 1);
    assert_eq!(c.enemies()[0].power(WEAK), 0);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 0);
    assert_eq!(c.enemies()[0].power(ARTIFACT), 0);
}

#[test]
fn artifact_cancels_negative_strength_but_not_a_buff() {
    // `PowerModel.GetTypeForAmount`: -2 of a power that allows negatives is a debuff; +3 is a buff.
    let mut c = inklet_started();
    c.apply_enemy_power(0, ARTIFACT, 1);
    c.apply_enemy_power(0, STRENGTH, 3);
    assert_eq!(c.enemies()[0].power(STRENGTH), 3);
    assert_eq!(
        c.enemies()[0].power(ARTIFACT),
        1,
        "a buff does not spend it"
    );
    c.apply_enemy_power(0, STRENGTH, -2);
    assert_eq!(c.enemies()[0].power(STRENGTH), 3, "the loss was cancelled");
    assert_eq!(c.enemies()[0].power(ARTIFACT), 0);
}

#[test]
fn artifact_cancels_a_debuff_that_would_have_stacked_onto_an_existing_one() {
    // `PowerCmd.ModifyAmount` runs the same hooks: the offset becomes 0.
    let mut c = inklet_started();
    c.apply_enemy_power(0, VULNERABLE, 1);
    c.apply_enemy_power(0, ARTIFACT, 1);
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 1);
}

#[test]
fn artifact_on_the_player_cancels_a_debuff_too() {
    let mut c = inklet_started();
    c.apply_player_power(ARTIFACT, 1);
    c.apply_player_power(WEAK, 2);
    assert_eq!(c.player().power(WEAK), 0);
    assert_eq!(c.player().power(ARTIFACT), 0);
}

#[test]
fn a_temporary_strength_loss_is_cancelled_with_its_stat() {
    // `TemporaryStrengthPower` is a debuff when it takes Strength away (Piercing Wail's
    // `PiercingWailPower`): cancelled, it applies 0 Strength and leaves no power behind.
    let mut c = inklet_started();
    c.apply_enemy_power(0, ARTIFACT, 1);
    c.apply_enemy_power(0, "PIERCING_WAIL_POWER", 6);
    assert_eq!(c.enemies()[0].power(STRENGTH), 0);
    assert_eq!(c.enemies()[0].power("PIERCING_WAIL_POWER"), 0);
}

#[test]
fn a_setup_artifact_is_there_before_a_relics_combat_start() {
    // `StartCombatInternal` runs `AfterAddedToRoom` (`:586-588`) before `BeforeCombatStart`
    // (`:594`), so an Artifact from the setup eats Bag of Marbles' Vulnerable; without it the
    // Vulnerable lands.
    let with_artifact = inklet_toml(
        r#"setup = [ { op = "apply_power", power = "ARTIFACT_POWER", amount = 1, to = "self" } ]"#,
    );
    let spawns = [MonsterSpawn::new("INKLET")];
    let mut c = build_holding_with_toml(&with_artifact, &spawns, &["BAG_OF_MARBLES"]);
    c.start_turn();
    assert_eq!(c.enemies()[0].power(VULNERABLE), 0);
    assert_eq!(c.enemies()[0].power(ARTIFACT), 0);
    let mut c = build_holding_with_toml(&inklet_toml(""), &spawns, &["BAG_OF_MARBLES"]);
    c.start_turn();
    assert_eq!(c.enemies()[0].power(VULNERABLE), 1);
}

#[test]
fn slippery_lets_one_hp_through_the_first_unblocked_hit_then_wears_off() {
    // `SlipperyPower.ModifyHpLostAfterOsty` makes a loss of 1 or more exactly 1;
    // `AfterDamageReceived` then takes its stack. A Strike's 6 costs 1 HP, the next one 6.
    let mut c = inklet_started();
    c.apply_enemy_power(0, SLIPPERY, 1);
    assert_eq!(strike(&mut c, 0), 1);
    assert_eq!(c.enemies()[0].power(SLIPPERY), 0);
    assert_eq!(strike(&mut c, 0), 6);
}

#[test]
fn slippery_with_two_stacks_covers_two_hits() {
    let mut c = inklet_started();
    c.apply_enemy_power(0, SLIPPERY, 2);
    assert_eq!(strike(&mut c, 0), 1);
    assert_eq!(strike(&mut c, 0), 1);
    assert_eq!(c.enemies()[0].power(SLIPPERY), 0);
}

#[test]
fn a_fully_blocked_hit_does_not_spend_slippery() {
    // 10 block soaks the Strike: no HP is lost, so `UnblockedDamage >= 1` is false.
    let mut c = inklet_started();
    c.apply_enemy_power(0, SLIPPERY, 1);
    c.enemies_mut()[0].block = 10;
    assert_eq!(strike(&mut c, 0), 0);
    assert_eq!(c.enemies()[0].power(SLIPPERY), 1);
}

#[test]
fn slippery_caps_what_gets_past_block_not_the_hit() {
    // A 6-damage Strike into 4 block leaves 2 unblocked: Slippery makes it 1.
    let mut c = inklet_started();
    c.apply_enemy_power(0, SLIPPERY, 1);
    c.enemies_mut()[0].block = 4;
    assert_eq!(strike(&mut c, 0), 1);
}

// ---- An enemy's Plating --------------------------------------------------------------------------

/// A synthetic Inklet that starts with 8 Plating, like `SewerClam.AfterAddedToRoom` at Ascension 0.
fn plated_toml() -> String {
    inklet_toml(
        r#"setup = [ { op = "apply_power", power = "PLATING_POWER", amount = 8, to = "self" } ]"#,
    )
}

#[test]
fn enemy_plating_blocks_on_turn_1_then_at_each_enemy_turn_end_losing_a_stack_from_round_2() {
    // `PlatingPower` on an enemy: `BeforeSideTurnStart` gives its stacks as block while the round
    // is 1 or less; `AfterSideTurnStart` of the enemy side takes `Decrement` (1) unless the round
    // is 1; `BeforeSideTurnEndEarly` gives the stacks as block. Enemy block is cleared at the
    // start of the enemy side, so what the player faces is the block of the last enemy turn end.
    let mut c = build_with_toml(&plated_toml(), &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.player_mut().hp = 10_000;
    c.start_turn();
    let state =
        |c: &sts2_sim::combat::Combat| (c.enemies()[0].block, c.enemies()[0].power(PLATING));
    assert_eq!(state(&c), (8, 8), "round 1: block from BeforeSideTurnStart");
    c.end_turn().unwrap();
    assert_eq!(state(&c), (8, 8), "round 1's enemy side loses nothing");
    c.end_turn().unwrap();
    assert_eq!(
        state(&c),
        (7, 7),
        "round 2: 8 -> 7 at the side start, then 7 block"
    );
    c.end_turn().unwrap();
    assert_eq!(state(&c), (6, 6));
}

#[test]
fn enemy_plating_block_soaks_the_players_first_turn_attack() {
    // 8 block under a Strike's 6: nothing gets through, so no HP is lost.
    let mut c = build_with_toml(&plated_toml(), &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.start_turn();
    assert_eq!(strike(&mut c, 0), 0);
    assert_eq!(c.enemies()[0].block, 2);
}

#[test]
fn enemy_plating_block_ignores_frail() {
    // `GainBlock(.., ValueProp.Unpowered, ..)`: Frail's 0.75 is a powered-block modifier.
    let mut c = build_with_toml(&plated_toml(), &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.start_turn();
    c.apply_enemy_power(0, "FRAIL_POWER", 3);
    c.player_mut().hp = 10_000;
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].block, 8);
}

#[test]
fn an_extra_turn_in_round_1_gives_enemy_plating_block_again() {
    // `PlatingPower.BeforeSideTurnStart` only asks for the round, so Pael's Eye's extra turn in
    // round 1 adds another 8; the enemy side that follows is round 1's and loses no stack.
    let mut c = build_holding_with_toml(
        &plated_toml(),
        &[MonsterSpawn::new("INKLET")],
        &["PAELS_EYE"],
    );
    c.player_mut().hp = 10_000;
    c.start_turn();
    assert_eq!(c.enemies()[0].block, 8);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].block, 16, "the extra turn started");
    assert_eq!(c.enemies()[0].power(PLATING), 8);
    c.end_turn().unwrap();
    assert_eq!(
        (c.enemies()[0].block, c.enemies()[0].power(PLATING)),
        (8, 8),
        "round 1's enemy side: cleared, no decrement, then +8"
    );
}

#[test]
fn a_dead_enemy_gains_no_plating_block() {
    let mut c = build_with_toml(
        &plated_toml(),
        &[MonsterSpawn::new("INKLET"), MonsterSpawn::new("INKLET")],
        0,
    )
    .unwrap();
    c.start_turn();
    c.enemies_mut()[1].hp = 0;
    c.enemies_mut()[1].block = 0;
    c.player_mut().hp = 10_000;
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[1].block, 0);
}

// ---- Constrict and Tangled -------------------------------------------------------------------------

/// An Inklet whose Jab runs the given ops and whose other two moves do nothing: it opens with the
/// Jab and then alternates a do-nothing move with it, so a power it applies is applied every
/// other enemy turn, starting with the first.
fn jab_toml(jab: &str) -> String {
    format!(
        r#"verified_against = "v0.111.1"
[monsters.INKLET]
source = "Inklet.GenerateMoveStateMachine"
[monsters.INKLET.moves]
JAB_MOVE = {jab}
WHIRLWIND_MOVE = []
PIERCING_GAZE_MOVE = []
"#
    )
}

fn constrictor() -> String {
    jab_toml(r#"[ { op = "apply_power", power = "CONSTRICT_POWER", amount = 3, to = "player" } ]"#)
}

fn tangler() -> String {
    jab_toml(r#"[ { op = "apply_power", power = "TANGLED_POWER", amount = 1, to = "player" } ]"#)
}

/// The turn-2 position of a fight against a Jab that has just landed.
fn after_the_first_jab(toml: &str, spawns: &[MonsterSpawn]) -> Combat {
    let mut c = build_with_toml(toml, spawns, 0).unwrap();
    c.start_turn();
    c.end_turn().unwrap();
    c
}

#[test]
fn constrict_hits_the_player_at_their_turn_end_through_block_and_does_not_decay() {
    // `ConstrictPower.AfterSideTurnEnd`: `Damage(owner, Amount, Unpowered, owner)`: block soaks
    // it, and it never loses a stack on its own.
    let mut c = after_the_first_jab(&constrictor(), &[MonsterSpawn::new("INKLET")]);
    assert_eq!(c.player().power(CONSTRICT), 3);
    assert_eq!(c.player().hp, 80, "the Jab itself deals nothing");
    c.player_mut().block = 2;
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 79, "3 damage into 2 block");
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 76);
    assert_eq!(c.player().power(CONSTRICT), 6, "the Jab came round again");
}

#[test]
fn constrict_ignores_strength_and_vulnerable_on_its_owner() {
    let mut c = after_the_first_jab(&constrictor(), &[MonsterSpawn::new("INKLET")]);
    c.apply_player_power(VULNERABLE, 2);
    c.apply_player_power(STRENGTH, 5);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 77, "Unpowered damage is exactly the stacks");
}

#[test]
fn constrict_goes_when_its_applier_dies_but_not_when_another_monster_does() {
    // `ConstrictPower.AfterDeath`: removed when `creature == Applier`. Enemy 0 acts first, so it
    // is the applier of the one instance both Jabs stack into.
    let two = [MonsterSpawn::new("INKLET"), MonsterSpawn::new("INKLET")];
    let mut c = after_the_first_jab(&constrictor(), &two);
    assert_eq!(c.player().power(CONSTRICT), 6);
    c.enemies_mut()[1].hp = 1;
    strike(&mut c, 1);
    assert_eq!(c.player().power(CONSTRICT), 6, "enemy 1 did not apply it");
    let mut c = after_the_first_jab(&constrictor(), &two);
    c.enemies_mut()[0].hp = 1;
    strike(&mut c, 0);
    assert_eq!(c.player().power(CONSTRICT), 0, "its applier died");
}

#[test]
fn constrict_can_kill_the_player_at_their_turn_end() {
    let mut c = after_the_first_jab(&constrictor(), &[MonsterSpawn::new("INKLET")]);
    c.player_mut().hp = 3;
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 0);
    assert_eq!(c.state(), FightState::Lost);
}

#[test]
fn tangled_makes_every_attack_cost_one_more_while_other_cards_do_not() {
    // `TangledPower.AfterApplied` afflicts every Attack with Entangled, and
    // `TryModifyEnergyCostInCombat` adds the power's stacks to such a card: a Strike costs 2.
    let mut c = after_the_first_jab(&tangler(), &[MonsterSpawn::new("INKLET")]);
    assert_eq!(c.player().power(TANGLED), 1);
    c.set_energy(10);
    let at = c
        .pile_ids(Hand)
        .iter()
        .position(|id| *id == "STRIKE_IRONCLAD")
        .unwrap();
    c.play(at, Some(0)).unwrap();
    assert_eq!(c.energy(), 8, "a Strike in the hand cost 2");
    let defend = c.make_card("DEFEND_IRONCLAD", 0).unwrap();
    c.add_to_hand(defend);
    assert_eq!(c.cost(&defend), Cost::Energy(1), "a Skill is not afflicted");
}

#[test]
fn tangled_afflicts_an_attack_that_enters_the_fight_later() {
    // `TangledPower.AfterCardEnteredCombat`: a new Attack with no affliction is Entangled.
    let mut c = after_the_first_jab(&tangler(), &[MonsterSpawn::new("INKLET")]);
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(strike);
    assert_eq!(c.cost(&strike), Cost::Energy(2));
    let anger = c.make_card("ANGER", 0).unwrap();
    c.add_to_hand(anger);
    assert_eq!(c.cost(&anger), Cost::Energy(1), "a free Attack costs 0 + 1");
}

#[test]
fn an_x_cost_attack_is_not_changed_by_tangled() {
    // `CardEnergyCost.GetWithModifiers` leaves an X card alone, afflicted or not.
    let mut c = after_the_first_jab(&tangler(), &[MonsterSpawn::new("INKLET")]);
    let whirlwind = c.make_card("WHIRLWIND", 0).unwrap();
    c.add_to_hand(whirlwind);
    assert_eq!(c.cost(&whirlwind), Cost::X);
}

#[test]
fn tangled_wears_off_at_the_end_of_the_players_turn_and_clears_entangled() {
    // `TangledPower.AfterSideTurnEnd` removes it on the player's side, `AfterRemoved` clears the
    // cards. The Jab's next turn is a do-nothing move, so it is not applied again.
    let mut c = after_the_first_jab(&tangler(), &[MonsterSpawn::new("INKLET")]);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(TANGLED), 0);
    c.set_energy(1);
    let at = c
        .pile_ids(Hand)
        .iter()
        .position(|id| *id == "STRIKE_IRONCLAD")
        .unwrap();
    c.play(at, Some(0)).unwrap();
    assert_eq!(c.energy(), 0, "a Strike costs 1 again");
}

#[test]
fn free_attack_and_tangled_apply_in_the_order_the_powers_were_applied() {
    // `Hook.ModifyEnergyCostInCombat` hands each listener the cost the previous one left: Free
    // Attack first (0) then Tangled (+1) is 1; Tangled first then Free Attack is 0.
    let mut c = build_with_toml(&jab_toml("[]"), &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.start_turn();
    c.apply_player_power(FREE_ATTACK, 1);
    c.apply_player_power(TANGLED, 1);
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(strike);
    assert_eq!(c.cost(&strike), Cost::Energy(1));
    let mut c = build_with_toml(&jab_toml("[]"), &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.start_turn();
    c.apply_player_power(TANGLED, 1);
    c.apply_player_power(FREE_ATTACK, 1);
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(strike);
    assert_eq!(c.cost(&strike), Cost::Energy(0));
}

#[test]
fn artifact_on_the_player_cancels_tangled_and_afflicts_nothing() {
    // A cancelled debuff runs no `AfterApplied`.
    let mut c = build_with_toml(&jab_toml("[]"), &[MonsterSpawn::new("INKLET")], 0).unwrap();
    c.start_turn();
    c.apply_player_power(ARTIFACT, 1);
    c.apply_player_power(TANGLED, 1);
    assert_eq!(c.player().power(TANGLED), 0);
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(strike);
    assert_eq!(c.cost(&strike), Cost::Energy(1));
}

// ---- Suck and Ravenous ---------------------------------------------------------------------------

/// An Inklet whose three moves all attack, with the given extra keys (setup, flags, start).
fn attacking_toml(extra: &str) -> String {
    format!(
        r#"verified_against = "v0.111.1"
[monsters.INKLET]
source = "Inklet.GenerateMoveStateMachine"
{extra}
[monsters.INKLET.moves]
JAB_MOVE = [ {{ op = "attack", damage = "JabDamage" }} ]
WHIRLWIND_MOVE = [ {{ op = "attack", damage = "WhirlwindDamage", hits = 3 }} ]
PIERCING_GAZE_MOVE = [ {{ op = "attack", damage = "PiercingGazeDamage" }} ]
"#
    )
}

/// A Whirlwind-first Inklet (3 hits of 2) that starts with 3 Suck, like `FossilStalker`.
fn sucker() -> String {
    attacking_toml(
        r#"flags = ["Whirl"]
start = [ { flag = "Whirl", value = 1, state = "WHIRLWIND_MOVE" } ]
setup = [ { op = "apply_power", power = "SUCK_POWER", amount = 3, to = "self" } ]"#,
    )
}

fn whirl() -> MonsterSpawn {
    MonsterSpawn::new("INKLET").with_flag("Whirl", 1)
}

#[test]
fn suck_gives_its_stacks_in_strength_for_each_hit_that_took_hp_after_the_attack() {
    // `SuckPower.AfterAttack`: 3 Suck x 3 hits that each took HP = 9 Strength. The hits themselves
    // are 2 each: the Strength arrives after the attack, not during it.
    let mut c = build_with_toml(&sucker(), &[whirl()], 0).unwrap();
    c.start_turn();
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 74);
    assert_eq!(c.enemies()[0].power(STRENGTH), 9);
}

#[test]
fn suck_counts_only_the_hits_that_got_past_block() {
    // 4 block soaks the first two hits of 2: only the third takes HP, so 3 Strength.
    let mut c = build_with_toml(&sucker(), &[whirl()], 0).unwrap();
    c.start_turn();
    c.player_mut().block = 4;
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 78);
    assert_eq!(c.enemies()[0].power(STRENGTH), 3);
}

#[test]
fn suck_gives_nothing_for_a_fully_blocked_attack() {
    let mut c = build_with_toml(&sucker(), &[whirl()], 0).unwrap();
    c.start_turn();
    c.player_mut().block = 50;
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 80);
    assert_eq!(c.enemies()[0].power(STRENGTH), 0);
}

/// Three attacking Inklets that each start with 4 Ravenous, like `CorpseSlugsNormal`.
fn slugs() -> (String, Vec<MonsterSpawn>) {
    let toml = attacking_toml(
        r#"setup = [ { op = "apply_power", power = "RAVENOUS_POWER", amount = 4, to = "self" } ]"#,
    );
    (toml, vec![MonsterSpawn::new("INKLET"); 3])
}

/// Kills enemy `i` with a Strike.
fn kill(c: &mut Combat, i: usize) {
    c.enemies_mut()[i].hp = 1;
    strike(c, i);
    assert!(c.enemies()[i].is_dead());
}

#[test]
fn when_a_slug_dies_the_others_are_stunned_and_gain_ravenous_strength() {
    // `RavenousPower.AfterDeath`: the owner is stunned and gains `Amount` Strength; the dead one
    // gets nothing.
    let (toml, spawns) = slugs();
    let mut c = build_with_toml(&toml, &spawns, 0).unwrap();
    c.start_turn();
    let announced = c.next_move(0).unwrap().to_string();
    kill(&mut c, 2);
    assert_eq!(c.next_move(0), Some("STUNNED"));
    assert_eq!(c.next_move(1), Some("STUNNED"));
    assert_eq!(c.enemies()[0].power(STRENGTH), 4);
    assert_eq!(c.enemies()[1].power(STRENGTH), 4);
    assert_eq!(c.enemies()[2].power(STRENGTH), 0);
    assert_eq!(announced, "JAB_MOVE");
}

#[test]
fn a_stunned_turn_does_nothing_and_then_the_announced_move_resumes_with_the_strength() {
    // The stunned turn deals no damage; the move that was announced before the stun comes next,
    // and its Jab of 3 now carries the 4 Strength.
    let (toml, spawns) = slugs();
    let mut c = build_with_toml(&toml, &spawns, 0).unwrap();
    c.start_turn();
    c.player_mut().hp = 10_000;
    kill(&mut c, 1);
    kill(&mut c, 2);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 10_000, "the stunned turn deals nothing");
    assert_eq!(
        c.next_move(0),
        Some("JAB_MOVE"),
        "the announced move, resumed"
    );
    c.end_turn().unwrap();
    assert_eq!(
        c.player().hp,
        10_000 - 3 - 8,
        "Jab 3 plus the two deaths' 8 Strength"
    );
}

#[test]
fn two_deaths_before_the_stunned_turn_stun_once_but_give_strength_twice() {
    let (toml, spawns) = slugs();
    let mut c = build_with_toml(&toml, &spawns, 0).unwrap();
    c.start_turn();
    kill(&mut c, 1);
    kill(&mut c, 2);
    assert_eq!(c.next_move(0), Some("STUNNED"));
    assert_eq!(c.enemies()[0].power(STRENGTH), 8);
}

#[test]
fn the_stun_intent_shows_stun_and_no_damage() {
    let (toml, spawns) = slugs();
    let mut c = build_with_toml(&toml, &spawns, 0).unwrap();
    c.start_turn();
    kill(&mut c, 2);
    let shown = c.intents(0);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].kind, IntentKind::Stun);
    assert_eq!(shown[0].damage, None);
}

#[test]
fn a_monster_without_ravenous_is_not_stunned_by_a_death() {
    let toml = attacking_toml("");
    let mut c = build_with_toml(
        &toml,
        &[MonsterSpawn::new("INKLET"), MonsterSpawn::new("INKLET")],
        0,
    )
    .unwrap();
    c.start_turn();
    kill(&mut c, 1);
    assert_eq!(c.next_move(0), Some("JAB_MOVE"));
    assert_eq!(c.enemies()[0].power(RAVENOUS), 0);
}

// ---- The real monsters: Overgrowth -------------------------------------------------------------------

/// The HP the player lost each turn, from the HP after each of them.
fn drops(start: u32, hps: &[u32]) -> Vec<u32> {
    let mut before = start;
    hps.iter()
        .map(|hp| {
            let lost = before - hp;
            before = *hp;
            lost
        })
        .collect()
}

fn inklet_exp(m: &str) -> Exp {
    // `Inklet`: Jab 3, Whirlwind 2 x `_whirlwindRepeat` 3, Piercing Gaze 10, at Ascension 0.
    let hits = match m {
        "JAB_MOVE" => vec![3],
        "WHIRLWIND_MOVE" => vec![2, 2, 2],
        "PIERCING_GAZE_MOVE" => vec![10],
        other => panic!("unexpected move {other}"),
    };
    Exp {
        hits,
        ..Exp::default()
    }
}

#[test]
fn an_inklet_starts_with_1_slippery_and_11_to_17_hp() {
    // `Inklet.AfterAddedToRoom`: `PowerCmd.Apply<SlipperyPower>(.., 1m, ..)`; `MinInitialHp` 11,
    // `MaxInitialHp` 17 below Ascension 8.
    let c = fight(&[MonsterSpawn::new("INKLET")], 0);
    assert_eq!(c.enemies()[0].power(SLIPPERY), 1);
    assert!((11..=17).contains(&c.enemies()[0].max_hp));
}

#[test]
fn the_middle_inklet_opens_with_whirlwind_the_others_with_jab() {
    // `InkletsNormal` sets `MiddleInklet` on the second of three.
    let c = fight(
        &[
            MonsterSpawn::new("INKLET"),
            MonsterSpawn::new("INKLET").with_flag("MiddleInklet", 1),
            MonsterSpawn::new("INKLET"),
        ],
        0,
    );
    assert_eq!(c.next_move(0), Some("JAB_MOVE"));
    assert_eq!(c.next_move(1), Some("WHIRLWIND_MOVE"));
    assert_eq!(c.next_move(2), Some("JAB_MOVE"));
}

#[test]
fn an_inklet_jabs_then_picks_piercing_gaze_or_whirlwind_and_jabs_again() {
    // `Inklet.GenerateMoveStateMachine`: Jab -> `RAND` (Piercing Gaze or Whirlwind, neither may
    // repeat) -> Jab. Both branches turn up across seeds.
    let mut seen = std::collections::BTreeSet::new();
    for seed in 1..=8 {
        let moves = run_checked("INKLET", seed, 8, inklet_exp);
        for (i, m) in moves.iter().enumerate() {
            if i % 2 == 0 {
                assert_eq!(m, "JAB_MOVE", "seed {seed} move {i}");
            } else {
                assert!(
                    m == "PIERCING_GAZE_MOVE" || m == "WHIRLWIND_MOVE",
                    "seed {seed} move {i}: {m}"
                );
                seen.insert(m.clone());
            }
        }
    }
    assert_eq!(seen.len(), 2, "both random branches came up: {seen:?}");
}

#[test]
fn a_vine_shambler_swipes_twice_for_6_then_vines_for_8_with_tangled_then_chomps_for_16() {
    // `VineShambler`: Swipe (`_swipeRepeat` 2 hits of 6), Grasping Vines (8 and 1 Tangled), Chomp
    // (16), in a ring. 61 HP at Ascension 0. The Tangled lands on the enemy turn and wears off at
    // the end of the player's next turn, before the Chomp.
    let mut c = lone("VINE_SHAMBLER", 7);
    assert_eq!(c.enemies()[0].max_hp, 61);
    assert_eq!(c.next_move(0), Some("SWIPE_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 10_000 - 12);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 10_000 - 12 - 8);
    assert_eq!(c.player().power(TANGLED), 1);
    assert_eq!(c.next_move(0), Some("CHOMP_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 10_000 - 12 - 8 - 16);
    assert_eq!(c.player().power(TANGLED), 0);
    assert_eq!(c.next_move(0), Some("SWIPE_MOVE"));
}

#[test]
fn ascension_9_vine_shambler_has_64_hp_and_hits_harder() {
    // `GetValueIfAscension`: HP 64 from Ascension 8 (ToughEnemies), Swipe 7, Vines 9, Chomp 18 from
    // 9 (DeadlyEnemies).
    let mut c = fight(&[MonsterSpawn::new("VINE_SHAMBLER")], 9);
    assert_eq!(c.enemies()[0].max_hp, 64);
    let mut hps = Vec::new();
    for _ in 0..3 {
        c.end_turn().unwrap();
        hps.push(c.player().hp);
    }
    // The player has 80 HP, and Constrict-like effects are not involved.
    assert_eq!(drops(80, &hps), [14, 9, 18]);
}

#[test]
fn a_strangler_opens_with_constrict_then_thwacks_or_lashes_then_constricts_again() {
    // `SlitheringStrangler`: Constrict (3 stacks), then Thwack (7 and 5 block) or Lash (12), then
    // Constrict again. Constrict hits the player for its stacks at the end of each of their turns.
    let mut c = lone("SLITHERING_STRANGLER", 7);
    assert!((53..=55).contains(&c.enemies()[0].max_hp));
    assert_eq!(c.next_move(0), Some("CONSTRICT"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 10_000, "Constrict itself deals nothing");
    assert_eq!(c.player().power(CONSTRICT), 3);
    let second = c.next_move(0).unwrap().to_string();
    assert!(second == "THWACK" || second == "LASH", "{second}");
    c.end_turn().unwrap();
    let (damage, block) = if second == "THWACK" { (7, 5) } else { (12, 0) };
    assert_eq!(c.player().hp, 10_000 - 3 - damage);
    assert_eq!(c.enemies()[0].block, block);
    assert_eq!(c.next_move(0), Some("CONSTRICT"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 10_000 - 3 - damage - 3);
    assert_eq!(
        c.player().power(CONSTRICT),
        6,
        "the second Constrict stacked"
    );
}

#[test]
fn a_strangler_picks_thwack_or_lash_on_monster_ai() {
    let mut seen = std::collections::BTreeSet::new();
    for seed in 1..=30 {
        let mut c = lone("SLITHERING_STRANGLER", seed);
        c.end_turn().unwrap();
        seen.insert(c.next_move(0).unwrap().to_string());
    }
    assert_eq!(
        seen,
        ["LASH".to_string(), "THWACK".to_string()]
            .into_iter()
            .collect()
    );
}

#[test]
fn a_snapping_jaxfruit_hits_for_3_and_gains_2_strength_every_turn() {
    // `SnappingJaxfruit.EnergyOrb`: `EnergyDamage` 3, then 2 Strength; the Strength grows the next
    // attack: 3, 5, 7.
    let mut c = lone("SNAPPING_JAXFRUIT", 7);
    assert!((31..=33).contains(&c.enemies()[0].max_hp));
    let (hps, moves) = turns(&mut c, 3);
    assert_eq!(drops(10_000, &hps), [3, 5, 7]);
    assert_eq!(moves, ["ENERGY_ORB_MOVE"; 3]);
    assert_eq!(c.enemies()[0].power(STRENGTH), 6);
}

#[test]
fn a_cubex_construct_starts_with_no_block_because_block_gain_is_skipped_before_the_fight_is_in_progress_but_keeps_1_artifact()
 {
    // `CubexConstruct.AfterAddedToRoom`: `GainBlock(13)`, `Apply<ArtifactPower>(1)`. The game runs
    // it in `StartCombatInternal`'s `AfterCreatureAdded` loop, before `IsInProgress` is set
    // (`CombatManager.cs:586-592`), and `CreatureCmd.GainBlock` returns on `IsOverOrEnding`
    // (`CreatureCmd.cs:670`), so the 13 Block never lands (live, step 4.5: 0 Block in 3 of 3
    // fights, and a first Strike took its full 6). `PowerCmd.Apply` has no such guard.
    let mut c = lone("CUBEX_CONSTRUCT", 7);
    assert_eq!(c.enemies()[0].max_hp, 65);
    assert_eq!(
        (c.enemies()[0].block, c.enemies()[0].power(ARTIFACT)),
        (0, 1)
    );
    assert_eq!(strike(&mut c, 0), 6, "a Strike's 6 is not soaked");
    assert_eq!(c.enemies()[0].hp, 59);
}

#[test]
fn a_cubex_constructs_artifact_cancels_the_first_debuff_only() {
    let mut c = lone("CUBEX_CONSTRUCT", 7);
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 0);
    assert_eq!(c.enemies()[0].power(ARTIFACT), 0);
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 2);
}

#[test]
fn a_cubex_construct_charges_up_then_blasts_twice_then_expels_with_growing_strength() {
    // `CubexConstruct`: Charge Up (+2 Strength), Repeater Blast x2 (7, then +2 Strength each),
    // Expel (`ExpelDamage` 5 x `_expelRepeats` 2), then the blasts again. Strength is gained
    // after each attack, so the damage per turn is 0, 9, 11, 2 x 11, 13, 15.
    let mut c = lone("CUBEX_CONSTRUCT", 7);
    let (hps, moves) = turns(&mut c, 6);
    assert_eq!(drops(10_000, &hps), [0, 9, 11, 22, 13, 15]);
    assert_eq!(
        moves,
        [
            "REPEATER_BLAST_MOVE",
            "REPEATER_BLAST_MOVE_2",
            "EXPEL_MOVE",
            "REPEATER_BLAST_MOVE",
            "REPEATER_BLAST_MOVE_2",
            "EXPEL_MOVE",
        ]
    );
    assert_eq!(c.enemies()[0].power(STRENGTH), 10);
}

// ---- The real monsters: Underdocks -------------------------------------------------------------------

fn slug(idx: i32) -> MonsterSpawn {
    MonsterSpawn::new("CORPSE_SLUG").with_flag("StarterMoveIdx", idx)
}

#[test]
fn a_corpse_slugs_starter_move_idx_picks_whip_slap_glomp_or_goop() {
    // `CorpseSlug.GenerateMoveStateMachine`: `StarterMoveIdx % 3` is 0, 1 or 2. The encounter gives
    // three slugs consecutive indices so that no two open alike.
    let c = fight(&[slug(0), slug(1), slug(2)], 0);
    assert_eq!(c.next_move(0), Some("WHIP_SLAP_MOVE"));
    assert_eq!(c.next_move(1), Some("GLOMP_MOVE"));
    assert_eq!(c.next_move(2), Some("GOOP_MOVE"));
    let c = fight(&[MonsterSpawn::new("CORPSE_SLUG")], 0);
    assert_eq!(c.next_move(0), Some("WHIP_SLAP_MOVE"), "unset is index 0");
}

#[test]
fn a_corpse_slug_whips_twice_for_3_glomps_for_8_then_goops_2_frail() {
    // `CorpseSlug`: Whip Slap (3 x 2), Glomp (8), Goop (`GoopFrailAmt` 2 Frail), a ring; 25-27 HP,
    // and 4 Ravenous at Ascension 0.
    let mut c = lone("CORPSE_SLUG", 7);
    assert!((25..=27).contains(&c.enemies()[0].max_hp));
    assert_eq!(c.enemies()[0].power(RAVENOUS), 4);
    let (hps, moves) = turns(&mut c, 4);
    assert_eq!(drops(10_000, &hps), [6, 8, 0, 6]);
    assert_eq!(
        moves,
        ["GLOMP_MOVE", "GOOP_MOVE", "WHIP_SLAP_MOVE", "GLOMP_MOVE"]
    );
}

#[test]
fn a_corpse_slugs_goop_puts_2_frail_on_the_player() {
    let mut c = lone("CORPSE_SLUG", 7);
    c.end_turn().unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.player().power(FRAIL), 0);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(FRAIL), 2);
}

#[test]
fn ascension_9_corpse_slugs_have_more_hp_glomp_harder_and_5_ravenous() {
    // HP 27-29 from Ascension 8; Glomp 9 and `RavenousStr` 5 from Ascension 9.
    let mut c = fight(&[MonsterSpawn::new("CORPSE_SLUG")], 9);
    assert!((27..=29).contains(&c.enemies()[0].max_hp));
    assert_eq!(c.enemies()[0].power(RAVENOUS), 5);
    c.end_turn().unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 80 - 6 - 9);
}

#[test]
fn a_real_slugs_death_stuns_its_neighbour_which_then_whips_with_the_ravenous_strength() {
    // `RavenousPower.AfterDeath`: the survivor is stunned, gains 4 Strength, keeps the move it had
    // announced (Whip Slap, 3 + 4 per hit) and performs it after the stunned turn.
    let mut c = fight(&[slug(0), slug(1)], 0);
    c.player_mut().hp = 10_000;
    kill(&mut c, 1);
    assert_eq!(c.next_move(0), Some("STUNNED"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 10_000, "the stunned turn does nothing");
    assert_eq!(c.next_move(0), Some("WHIP_SLAP_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 10_000 - 2 * (3 + 4));
}

fn stalker_exp(m: &str) -> Exp {
    // `FossilStalker` at Ascension 0: Tackle 9 and 1 Frail, Latch 12, Lash 3 x 2; each gives its
    // owner 3 Strength per hit that took HP (`SuckPower`), after the attack.
    match m {
        "TACKLE_MOVE" => Exp {
            hits: vec![9],
            player: Some(("FRAIL_POWER", 1)),
            own: Some(("STRENGTH_POWER", 3)),
            ..Exp::default()
        },
        "LATCH_MOVE" => Exp {
            hits: vec![12],
            own: Some(("STRENGTH_POWER", 3)),
            ..Exp::default()
        },
        "LASH_MOVE" => Exp {
            hits: vec![3, 3],
            own: Some(("STRENGTH_POWER", 6)),
            ..Exp::default()
        },
        other => panic!("unexpected move {other}"),
    }
}

#[test]
fn a_fossil_stalker_starts_with_3_suck_and_latches_first() {
    let c = lone("FOSSIL_STALKER", 7);
    assert!((51..=53).contains(&c.enemies()[0].max_hp));
    assert_eq!(c.enemies()[0].power("SUCK_POWER"), 3);
    assert_eq!(c.next_move(0), Some("LATCH_MOVE"));
}

#[test]
fn a_fossil_stalkers_moves_hit_and_suck_strength_as_the_class_says() {
    // 10 turns on 6 seeds, every intent and effect checked against `stalker_exp`.
    for seed in 1..=6 {
        run_checked("FOSSIL_STALKER", seed, 10, stalker_exp);
    }
}

#[test]
fn a_fossil_stalker_never_makes_the_same_move_three_times_in_a_row() {
    // `AddBranch(.., 2)`: `CanRepeatXTimes` with a limit of 2.
    for seed in 1..=12 {
        let moves = run_checked("FOSSIL_STALKER", seed, 14, stalker_exp);
        assert!(
            moves.windows(3).all(|w| !(w[0] == w[1] && w[1] == w[2])),
            "seed {seed}: {moves:?}"
        );
    }
}

#[test]
fn a_punch_construct_readies_10_block_then_fast_punches_then_strong_punches() {
    // `PunchConstruct`: Ready (10 block), Fast Punch (5 x 2 and 1 Frail), Strong Punch (14), a
    // ring; 55 HP and 1 Artifact at Ascension 0.
    let mut c = lone("PUNCH_CONSTRUCT", 7);
    assert_eq!(c.enemies()[0].max_hp, 55);
    assert_eq!(c.enemies()[0].power(ARTIFACT), 1);
    assert_eq!(c.next_move(0), Some("READY_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].block, 10);
    let (hps, moves) = turns(&mut c, 2);
    assert_eq!(drops(10_000, &hps), [10, 14]);
    assert_eq!(moves, ["STRONG_PUNCH_MOVE", "READY_MOVE"]);
}

#[test]
fn a_punch_constructs_fast_punch_gives_1_frail() {
    let mut c = lone("PUNCH_CONSTRUCT", 7);
    c.end_turn().unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.player().power(FRAIL), 1);
}

#[test]
fn a_punch_construct_that_starts_with_fast_punch_opens_with_it() {
    // `PunchOffEventEncounter` sets `StartsWithFastPunch`.
    let mut c = fight(
        &[MonsterSpawn::new("PUNCH_CONSTRUCT").with_flag("StartsWithFastPunch", 1)],
        0,
    );
    assert_eq!(c.next_move(0), Some("FAST_PUNCH_MOVE"));
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 80 - 10);
    assert_eq!(c.next_move(0), Some("STRONG_PUNCH_MOVE"));
}

#[test]
fn a_punch_constructs_starting_hp_reduction_never_goes_below_1_and_leaves_the_max() {
    // `AfterAddedToRoom`: `SetCurrentHpInternal(Math.Max(1, CurrentHp - StartingHpReduction))`
    // after the Artifact.
    let hp = |reduction| {
        let c = fight(
            &[MonsterSpawn::new("PUNCH_CONSTRUCT").with_flag("StartingHpReduction", reduction)],
            0,
        );
        (
            c.enemies()[0].hp,
            c.enemies()[0].max_hp,
            c.enemies()[0].power(ARTIFACT),
        )
    };
    assert_eq!(hp(0), (55, 55, 1));
    assert_eq!(hp(9), (46, 55, 1));
    assert_eq!(hp(500), (1, 55, 1));
}

#[test]
fn a_seapunk_kicks_for_11_spins_for_4_hits_of_2_then_bubbles_and_kicks_harder() {
    // `Seapunk`: Sea Kick 11, Spinning Kick 2 x `SpinningKickRepeat` 4, Bubble Burp (7 block and
    // 1 Strength), a ring. The Strength shows from the next kick: 12, then (2 + 1) x 4.
    let mut c = lone("SEAPUNK", 7);
    assert!((44..=46).contains(&c.enemies()[0].max_hp));
    let (hps, moves) = turns(&mut c, 5);
    assert_eq!(drops(10_000, &hps), [11, 8, 0, 12, 12]);
    assert_eq!(
        moves,
        [
            "SPINNING_KICK_MOVE",
            "BUBBLE_BURP_MOVE",
            "SEA_KICK_MOVE",
            "SPINNING_KICK_MOVE",
            "BUBBLE_BURP_MOVE",
        ]
    );
}

#[test]
fn a_seapunks_bubble_burp_scales_with_the_ascension() {
    // `BubbleBlock` is 8 from Ascension 8 (ToughEnemies); `BubbleStr` is 2 from 9 (DeadlyEnemies).
    for (ascension, block, strength) in [(0, 7, 1), (8, 8, 1), (9, 8, 2)] {
        let mut c = fight(&[MonsterSpawn::new("SEAPUNK")], ascension);
        c.player_mut().hp = 10_000;
        for _ in 0..3 {
            c.end_turn().unwrap();
        }
        assert_eq!(
            (c.enemies()[0].block, c.enemies()[0].power(STRENGTH)),
            (block, strength),
            "Ascension {ascension}"
        );
    }
}

#[test]
fn a_sewer_clam_starts_with_8_plating_and_blocks_on_the_players_first_turn() {
    // `SewerClam.AfterAddedToRoom`: 8 Plating below Ascension 8; `PlatingPower` gives that as block
    // while the round is 1, so a Strike's 6 is soaked.
    let mut c = lone("SEWER_CLAM", 7);
    assert_eq!(c.enemies()[0].max_hp, 56);
    assert_eq!(
        (c.enemies()[0].power(PLATING), c.enemies()[0].block),
        (8, 8)
    );
    assert_eq!(strike(&mut c, 0), 0);
    assert_eq!(c.enemies()[0].block, 2);
}

#[test]
fn a_sewer_clams_plating_wears_down_one_stack_a_round_from_round_2() {
    let mut c = lone("SEWER_CLAM", 7);
    let state = |c: &Combat| (c.enemies()[0].power(PLATING), c.enemies()[0].block);
    c.end_turn().unwrap();
    assert_eq!(state(&c), (8, 8));
    c.end_turn().unwrap();
    assert_eq!(state(&c), (7, 7));
    c.end_turn().unwrap();
    assert_eq!(state(&c), (6, 6));
}

#[test]
fn a_sewer_clam_jets_for_10_then_pressurizes_4_strength_then_jets_for_14() {
    // `SewerClam`: Jet (`JetDamage` 10), Pressurize (4 Strength, a literal), a ring.
    let mut c = lone("SEWER_CLAM", 7);
    let (hps, moves) = turns(&mut c, 3);
    assert_eq!(drops(10_000, &hps), [10, 0, 14]);
    assert_eq!(moves, ["PRESSURIZE_MOVE", "JET_MOVE", "PRESSURIZE_MOVE"]);
}

#[test]
fn an_ascension_8_sewer_clam_has_58_hp_and_9_plating_and_ascension_9_jets_for_11() {
    let c = fight(&[MonsterSpawn::new("SEWER_CLAM")], 8);
    assert_eq!(c.enemies()[0].max_hp, 58);
    assert_eq!(
        (c.enemies()[0].power(PLATING), c.enemies()[0].block),
        (9, 9)
    );
    let mut c = fight(&[MonsterSpawn::new("SEWER_CLAM")], 9);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 80 - 11);
}
