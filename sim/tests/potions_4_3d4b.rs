//! Behaviour tests of step 4.3d4b: the potions that apply a power, and the powers' own hooks.
//! Expected numbers are worked out by hand from the decompiled classes named in each test
//! (`MegaCrit.Sts2.Core.Models.Potions` and `.Powers`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::potion::{PotionDb, PotionEffectDb};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight of thirty Strikes against enemies of the given HP, with the potions in the belt slots,
/// and turn 1 begun. The player has 80 HP.
fn fight(belt: &[&str], enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let potions = PotionDb::load(&root().join("../data/v0.111.1/potions.json")).unwrap();
    let fx = PotionEffectDb::load(&root().join("effects/potions.toml"), &potions).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(&[("STRIKE_IRONCLAD", 0); 30]);
    setup.player_hp = 80;
    setup.enemies = enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect();
    let slots = belt.iter().map(|p| Some(p.to_string())).collect();
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_potions(Arc::new(potions), Arc::new(fx), slots)
        .unwrap();
    c.start_turn();
    c
}

fn hand(c: &Combat) -> usize {
    c.pile(PileKind::Hand).len()
}

fn strength(c: &Combat) -> i32 {
    c.player().power("STRENGTH_POWER")
}

// ---- Ritual (Mazaleth's Gift) ----

#[test]
fn mazaleths_gift_gives_strength_at_the_end_of_each_player_turn() {
    // `RitualPower.AfterSideTurnEnd`: Strength equal to its stacks, for its owner's side.
    let mut c = fight(&["MAZALETHS_GIFT"], &[1000]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().power("RITUAL_POWER"), 1);
    assert_eq!(strength(&c), 0);
    c.end_turn().unwrap();
    assert_eq!(strength(&c), 1);
    c.end_turn().unwrap();
    assert_eq!(strength(&c), 2);
}

#[test]
fn an_enemy_ritual_skips_the_turn_end_after_it_was_applied() {
    // `RitualPower.AfterApplied` sets `WasJustAppliedByEnemy` for an enemy owner, and the next
    // `AfterSideTurnEnd` only clears it.
    let mut c = fight(&[], &[1000]);
    c.apply_enemy_power(0, "RITUAL_POWER", 2);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power("STRENGTH_POWER"), 0);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power("STRENGTH_POWER"), 2);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].power("STRENGTH_POWER"), 4);
}

// ---- Regen ----

#[test]
fn regen_potion_heals_then_loses_a_stack_at_each_turn_end() {
    // `RegenPower.BeforeSideTurnEndEarly`: heal the stacks, then decrement: 5, 4, 3, 2, 1.
    let mut c = fight(&["REGEN_POTION"], &[1000]);
    c.player_mut().hp = 40;
    c.use_potion(0, None).unwrap();
    let mut expected = 40;
    for stacks in (1..=5).rev() {
        c.end_turn().unwrap();
        expected += stacks;
        assert_eq!(c.player().hp, expected);
    }
    assert_eq!(c.player().power("REGEN_POWER"), 0);
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, expected);
}

#[test]
fn regen_does_not_heal_past_max_hp() {
    let mut c = fight(&["REGEN_POTION"], &[1000]);
    c.player_mut().hp = 78;
    c.use_potion(0, None).unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 80);
}

#[test]
fn regen_and_plating_both_act_before_the_turn_ends() {
    // Both are `BeforeSideTurnEndEarly`; Plating's block arrives with the heal.
    let mut c = fight(&["HEART_OF_IRON", "REGEN_POTION"], &[1000]);
    c.player_mut().hp = 40;
    c.use_potion(0, None).unwrap();
    c.use_potion(1, None).unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.player().hp, 45);
    // Plating's block was cleared at the start of turn 2; the stack lost one then.
    assert_eq!(c.player().power("PLATING_POWER"), 6);
}

// ---- Clarity ----

#[test]
fn clarity_draws_one_now_and_one_extra_card_for_three_hand_draws() {
    // `Clarity.OnUse` draws `Cards` (1), then `ClarityPower` 3: `ModifyHandDraw` +1 (once per power),
    // and `AfterSideTurnStart` takes a stack, so turns 2 to 4 draw 6 and turn 5 draws 5.
    let mut c = fight(&["CLARITY"], &[1000]);
    assert_eq!(hand(&c), 5);
    c.use_potion(0, None).unwrap();
    assert_eq!(hand(&c), 6);
    for _ in 0..3 {
        c.end_turn().unwrap();
        assert_eq!(hand(&c), 6);
    }
    c.end_turn().unwrap();
    assert_eq!(hand(&c), 5);
    assert_eq!(c.player().power("CLARITY_POWER"), 0);
}

// ---- Radiance (Radiant Tincture) ----

#[test]
fn radiant_tincture_gives_energy_now_and_at_the_next_three_turn_starts() {
    // `RadiantTincture.OnUse`: `GainEnergy(1)`, then `RadiancePower` 3; `AfterEnergyReset` gives
    // the power's `Energy` var and loses a stack.
    let mut c = fight(&["RADIANT_TINCTURE"], &[1000]);
    assert_eq!(c.energy(), 3);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.energy(), 4);
    for _ in 0..3 {
        c.end_turn().unwrap();
        assert_eq!(c.energy(), 4);
    }
    c.end_turn().unwrap();
    assert_eq!(c.energy(), 3);
}

// ---- Retain Hand (Stable Serum) ----

#[test]
fn stable_serum_keeps_the_whole_hand_for_two_turn_ends() {
    // `RetainHandPower.ShouldFlush` is false for its owner; `AfterSideTurnEnd` takes a stack. Two
    // stacks keep the hand at two turn ends; the third flushes it.
    let mut c = fight(&["STABLE_SERUM"], &[1000]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().power("RETAIN_HAND_POWER"), 2);
    c.end_turn().unwrap();
    assert_eq!(hand(&c), 10);
    c.end_turn().unwrap();
    assert_eq!(hand(&c), 10);
    c.end_turn().unwrap();
    assert_eq!(hand(&c), 5);
}

// ---- Block Next Turn (Ship in a Bottle) ----

#[test]
fn ship_in_a_bottle_gives_block_now_and_again_after_the_next_clear() {
    // `ShipInABottle.OnUse`: unpowered block, then `BlockNextTurnPower` with the same amount, which
    // gives it in `AfterBlockCleared` and removes itself.
    let mut c = fight(&["SHIP_IN_A_BOTTLE"], &[1000]);
    c.apply_player_power("DEXTERITY_POWER", 5);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().block, 10);
    c.end_turn().unwrap();
    assert_eq!(c.player().block, 10);
    assert_eq!(c.player().power("BLOCK_NEXT_TURN_POWER"), 0);
    c.end_turn().unwrap();
    assert_eq!(c.player().block, 0);
}

// ---- Thorns (Liquid Bronze) ----

#[test]
fn liquid_bronze_hits_the_attacker_for_each_hit_even_when_block_soaks_it() {
    // `ThornsPower.BeforeDamageReceived` runs before block (`CreatureCmd.cs:285`), so a fully
    // blocked powered attack still pays: 3 per hit.
    let mut c = fight(&["LIQUID_BRONZE"], &[100]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().power("THORNS_POWER"), 3);
    c.gain_block(100);
    assert_eq!(c.enemy_attack(0, 10, 2), 0);
    assert_eq!(c.enemies()[0].hp, 94);
}

#[test]
fn thorns_ignores_unpowered_damage_such_as_the_players_own_hp_loss() {
    let mut c = fight(&["LIQUID_BRONZE"], &[100]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.lose_hp(5), 5);
    assert_eq!(c.enemies()[0].hp, 100);
}

#[test]
fn a_thorns_kill_stops_the_attack_after_the_hit_that_died_landed() {
    // The hit that triggers Thorns still lands (only the top of `CreatureCmd.Damage` checks the
    // dealer); the dealer is dead before the next hit, so the attack stops.
    let mut c = fight(&["LIQUID_BRONZE"], &[4]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.enemy_attack(0, 10, 3), 20);
    assert_eq!(c.state(), FightState::Won);
}

// ---- Buffer (Lucky Tonic) ----

#[test]
fn lucky_tonic_stops_one_hit_and_is_used_up() {
    // `BufferPower.ModifyHpLostAfterOstyLate` sets the loss to 0; `AfterModifyingHpLostAfterOsty`
    // takes a stack.
    let mut c = fight(&["LUCKY_TONIC"], &[1000]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.enemy_attack(0, 10, 2), 10);
    assert_eq!(c.player().hp, 70);
    assert_eq!(c.player().power("BUFFER_POWER"), 0);
}

#[test]
fn buffer_is_not_spent_by_a_hit_that_block_took_whole() {
    // `Hook.ModifyHpLost` lists a modifier only when it changed the whole-number amount.
    let mut c = fight(&["LUCKY_TONIC"], &[1000]);
    c.use_potion(0, None).unwrap();
    c.gain_block(10);
    assert_eq!(c.enemy_attack(0, 10, 1), 0);
    assert_eq!(c.player().power("BUFFER_POWER"), 1);
}

#[test]
fn buffer_also_stops_the_players_own_hp_loss() {
    let mut c = fight(&["LUCKY_TONIC"], &[1000]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.lose_hp(5), 0);
    assert_eq!(c.player().hp, 80);
    assert_eq!(c.player().power("BUFFER_POWER"), 0);
}

// ---- Shrink (Beetle Juice) ----

#[test]
fn beetle_juice_cuts_the_enemys_powered_attacks_by_thirty_percent_for_four_turns() {
    // `ShrinkPower.ModifyDamageMultiplicative`: (100 - 30) / 100 for its owner as dealer;
    // `AfterSideTurnEnd` takes a stack at the end of the enemy turn.
    let mut c = fight(&["BEETLE_JUICE"], &[1000]);
    c.use_potion(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].power("SHRINK_POWER"), 4);
    assert_eq!(c.enemy_attack(0, 10, 1), 7);
    for left in (0..4).rev() {
        c.end_turn().unwrap();
        assert_eq!(c.enemies()[0].power("SHRINK_POWER"), left);
    }
    assert_eq!(c.enemy_attack(0, 10, 1), 10);
}

// ---- Demise (Powdered Demise) ----

#[test]
fn powdered_demise_hurts_the_enemy_at_each_enemy_turn_end_and_never_wears_off() {
    // `DemisePower.AfterSideTurnEnd`: `Damage(owner, Amount, Unblockable | Unpowered)`.
    let mut c = fight(&["POWDERED_DEMISE"], &[100]);
    c.use_potion(0, Some(0)).unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 91);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 82);
    assert_eq!(c.enemies()[0].power("DEMISE_POWER"), 9);
}

#[test]
fn demise_that_kills_the_last_enemy_ends_the_fight_without_a_new_turn() {
    let mut c = fight(&["POWDERED_DEMISE"], &[9]);
    c.use_potion(0, Some(0)).unwrap();
    let turn = c.turn();
    c.end_turn().unwrap();
    assert_eq!(c.state(), FightState::Won);
    assert_eq!(c.turn(), turn);
}

// ---- Duplication (Duplicator) ----

/// Puts the given cards in the hand and gives plenty of energy.
fn set_hand(c: &mut Combat, ids: &[&str]) {
    let cards = ids.iter().map(|id| c.make_card(id, 0).unwrap()).collect();
    c.replace_pile(PileKind::Hand, cards);
    c.set_energy(99);
}

#[test]
fn duplicator_plays_the_next_card_twice_and_is_used_up() {
    // `DuplicationPower.ModifyCardPlayCount` adds a pass for any card; `AfterModifyingCardPlayCount`
    // takes the stack. A Strike does 6, so the first is 12 and the second 6.
    let mut c = fight(&["DUPLICATOR"], &[1000]);
    set_hand(
        &mut c,
        &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD", "DEFEND_IRONCLAD"],
    );
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().power("DUPLICATION_POWER"), 1);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 988);
    assert_eq!(c.player().power("DUPLICATION_POWER"), 0);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 982);
}

#[test]
fn duplicator_doubles_a_skill_too() {
    let mut c = fight(&["DUPLICATOR"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD"]);
    c.use_potion(0, None).unwrap();
    c.play(0, None).unwrap();
    assert_eq!(c.player().block, 10);
}

#[test]
fn an_unused_duplicator_is_removed_at_the_end_of_the_turn() {
    // `DuplicationPower.AfterSideTurnEnd` removes it.
    let mut c = fight(&["DUPLICATOR"], &[1000]);
    c.use_potion(0, None).unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.player().power("DUPLICATION_POWER"), 0);
}

#[test]
fn duplicator_and_one_two_punch_each_add_a_pass_to_an_attack() {
    // Three passes of a Strike: 18 damage.
    let mut c = fight(&["DUPLICATOR"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    c.apply_player_power("ONE_TWO_PUNCH_POWER", 1);
    c.use_potion(0, None).unwrap();
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 982);
}

// ---- Gigantification ----

#[test]
fn gigantification_triples_the_next_attack_after_strength_and_is_used_up() {
    // `GigantificationPower.ModifyDamageMultiplicative` is x3 and comes after the additive pass:
    // (6 + 2) * 3 = 24; the next Strike does 8.
    let mut c = fight(&["GIGANTIFICATION_POTION"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]);
    c.apply_player_power("STRENGTH_POWER", 2);
    c.use_potion(0, None).unwrap();
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 976);
    assert_eq!(c.player().power("GIGANTIFICATION_POWER"), 0);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 968);
}

#[test]
fn gigantification_ignores_potion_damage_and_a_skill() {
    // Potion damage has no card source; a Defend is not an attack.
    let mut c = fight(&["GIGANTIFICATION_POTION", "FIRE_POTION"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD"]);
    c.use_potion(0, None).unwrap();
    c.use_potion(1, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 980);
    c.play(0, None).unwrap();
    assert_eq!(c.player().power("GIGANTIFICATION_POWER"), 1);
}

#[test]
fn gigantification_is_spent_by_the_first_pass_of_a_duplicated_attack() {
    // The power locks onto one attack command and takes its stack when that command ends
    // (`AfterAttack`), so the replay does 6: 18 + 6.
    let mut c = fight(&["GIGANTIFICATION_POTION", "DUPLICATOR"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    c.use_potion(0, None).unwrap();
    c.use_potion(1, None).unwrap();
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 976);
}
