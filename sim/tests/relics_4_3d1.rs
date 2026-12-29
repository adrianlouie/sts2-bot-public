//! Behaviour tests of step 4.3d1: relics in combat. Expected numbers are read from `relics.json`
//! and worked out by hand from the decompiled relic classes named in each test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, TargetType};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::Hand;
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

const STRENGTH: &str = "STRENGTH_POWER";
const DEXTERITY: &str = "DEXTERITY_POWER";
const PLATING: &str = "PLATING_POWER";
const VULNERABLE: &str = "VULNERABLE_POWER";
const WEAK: &str = "WEAK_POWER";
const VICIOUS: &str = "VICIOUS_POWER";

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn relic_db() -> RelicDb {
    RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap()
}

/// What a relic's var is in the data, e.g. `("VAJRA", "StrengthPower")`.
fn var(relic: &str, name: &str) -> i32 {
    relic_db().var(relic, name).unwrap() as i32
}

/// A fight holding `relics` in that order against enemies of the given HP, with nothing started.
fn unstarted(relics: &[&str], enemy_hp: &[u32]) -> Combat {
    unstarted_with(
        relics.iter().map(|id| RelicInstance::new(id)).collect(),
        enemy_hp,
    )
}

/// [`unstarted`] for relics that carry state (a counter, a flag) from an earlier fight.
fn unstarted_with(held: Vec<RelicInstance>, enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let mut setup = CombatSetup::with_dummy_enemy(&deck);
    setup.enemies = enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect();
    Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held)
        .unwrap()
}

/// [`unstarted`] with turn 1 begun.
fn fight(relics: &[&str], enemy_hp: &[u32]) -> Combat {
    let mut c = unstarted(relics, enemy_hp);
    c.start_turn();
    c
}

#[test]
fn vajra_oddly_smooth_stone_and_gorget_apply_their_powers_before_turn_1() {
    // `AfterRoomEntered` in a combat room applies the var to the owner.
    let c = fight(&["VAJRA", "ODDLY_SMOOTH_STONE", "GORGET"], &[100]);
    assert_eq!(c.player().power(STRENGTH), var("VAJRA", "StrengthPower"));
    assert_eq!(
        c.player().power(DEXTERITY),
        var("ODDLY_SMOOTH_STONE", "DexterityPower")
    );
    // Gorget's Plating loses nothing on turn 1 (`PlatingPower.AfterSideTurnStart`).
    assert_eq!(c.player().power(PLATING), var("GORGET", "PlatingPower"));
}

#[test]
fn relics_apply_powers_in_held_order() {
    // The player's powers are listed in the order they were applied, which is the order of the
    // relics (`IterateHookListeners` walks relics in the order obtained).
    let c = fight(&["GORGET", "VAJRA"], &[100]);
    let ids: Vec<&str> = c.player().powers.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, [PLATING, STRENGTH]);
    let c = fight(&["VAJRA", "GORGET"], &[100]);
    let ids: Vec<&str> = c.player().powers.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, [STRENGTH, PLATING]);
}

#[test]
fn anchor_block_is_unpowered_and_survives_turn_1() {
    // `BlockVar(10, Unpowered)`: Oddly Smooth Stone's Dexterity does not add to it. Block is not
    // cleared on turn 1.
    let c = fight(&["ANCHOR", "ODDLY_SMOOTH_STONE"], &[100]);
    assert_eq!(c.block(), var("ANCHOR", "Block") as u32);
}

#[test]
fn bag_of_marbles_and_red_mask_hit_every_enemy_on_turn_1_only() {
    let mut c = fight(&["BAG_OF_MARBLES", "RED_MASK"], &[100, 100]);
    for enemy in c.enemies() {
        assert_eq!(
            enemy.power(VULNERABLE),
            var("BAG_OF_MARBLES", "VulnerablePower")
        );
        assert_eq!(enemy.power(WEAK), var("RED_MASK", "WeakPower"));
    }
    // Turn 2 adds nothing: the debuffs only wear off (`TurnNumber <= 1`).
    next_turn(&mut c);
    for enemy in c.enemies() {
        assert!(enemy.power(VULNERABLE) <= var("BAG_OF_MARBLES", "VulnerablePower"));
        assert!(enemy.power(WEAK) <= var("RED_MASK", "WeakPower"));
    }
}

#[test]
fn bag_of_marbles_vulnerable_triggers_vicious() {
    // The player is the applier, so `ViciousPower.AfterPowerAmountChanged` draws a card before the
    // hand draw.
    let mut c = unstarted(&["BAG_OF_MARBLES"], &[100]);
    c.apply_player_power(VICIOUS, 1);
    c.start_turn();
    assert_eq!(c.pile(Hand).len(), 5 + 1);
}

#[test]
fn burning_blood_heals_after_a_win() {
    let mut c = fight(&["BURNING_BLOOD"], &[6]);
    c.player_mut().hp = 50;
    let card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(card);
    let last = c.pile(Hand).len() - 1;
    c.play(last, Some(0)).unwrap();
    assert_eq!(c.state(), FightState::Won);
    assert_eq!(c.player().hp, 50 + var("BURNING_BLOOD", "Heal") as u32);
}

#[test]
fn burning_blood_heals_only_once() {
    let mut c = fight(&["BURNING_BLOOD"], &[1]);
    c.player_mut().hp = 50;
    c.enemies_mut()[0].hp = 0;
    c.lose_hp(0);
    c.lose_hp(0);
    assert_eq!(c.player().hp, 50 + var("BURNING_BLOOD", "Heal") as u32);
}

#[test]
fn burning_blood_does_not_heal_on_a_loss() {
    let mut c = fight(&["BURNING_BLOOD"], &[100]);
    c.player_mut().block = 0;
    c.lose_hp(1000);
    assert_eq!(c.state(), FightState::Lost);
    assert_eq!(c.player().hp, 0);
}

#[test]
fn fight_start_hooks_run_once() {
    let mut c = fight(&["VAJRA", "ANCHOR"], &[100]);
    next_turn(&mut c);
    assert_eq!(c.player().power(STRENGTH), var("VAJRA", "StrengthPower"));
    assert_eq!(c.block(), 0);
}

#[test]
fn with_relics_rejects_an_unknown_relic() {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let setup = CombatSetup::with_dummy_enemy(&deck);
    let held = vec![RelicInstance::new("NOT_A_RELIC")];
    let result = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held);
    assert!(result.is_err());
}

#[test]
fn with_relics_needs_power_data_for_a_relic_that_applies_a_power() {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let setup = CombatSetup::with_dummy_enemy(&deck);
    let held = vec![RelicInstance::new("VAJRA")];
    let result = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held);
    assert!(result.is_err());
}

/// Ends the player's turn; `Combat::end_turn` runs the enemy side and starts the next turn.
fn next_turn(c: &mut Combat) {
    c.end_turn().unwrap();
}

/// A relic held with a saved counter.
fn with_counter(id: &str, counter: i32) -> RelicInstance {
    RelicInstance {
        counter,
        ..RelicInstance::new(id)
    }
}

/// The energy of the next three turns, each started with nothing spent.
fn energy_over_three_turns(relics: &[&str]) -> [u32; 3] {
    let mut c = fight(relics, &[100]);
    let mut seen = [c.energy(), 0, 0];
    for slot in &mut seen[1..] {
        next_turn(&mut c);
        *slot = c.energy();
    }
    seen
}

#[test]
fn ice_cream_keeps_unspent_energy_from_turn_2() {
    // `IceCream.ShouldPlayerResetEnergy` is true only on turn 1; otherwise the turn adds
    // `MaxEnergy` to what is left (`PlayerCombatState.AddMaxEnergyToCurrent`).
    assert_eq!(energy_over_three_turns(&["ICE_CREAM"]), [3, 6, 9]);
}

#[test]
fn ice_cream_resets_on_turn_1() {
    let mut c = unstarted(&["ICE_CREAM"], &[100]);
    c.set_energy(7);
    c.start_turn();
    assert_eq!(c.energy(), 3);
}

#[test]
fn a_fight_without_relics_resets_energy_each_turn() {
    assert_eq!(energy_over_three_turns(&[]), [3, 3, 3]);
}

#[test]
fn venerable_tea_set_gives_energy_once_after_a_rest_site() {
    // `AfterEnergyReset` gains `Energy` while the flag the rest site set is up, then clears it.
    let bonus = var("VENERABLE_TEA_SET", "Energy") as u32;
    let flagged = RelicInstance {
        flag: true,
        ..RelicInstance::new("VENERABLE_TEA_SET")
    };
    let mut c = unstarted_with(vec![flagged], &[100]);
    c.start_turn();
    assert_eq!(c.energy(), 3 + bonus);
    assert!(!c.relics()[0].flag);
    next_turn(&mut c);
    assert_eq!(c.energy(), 3);
    assert_eq!(fight(&["VENERABLE_TEA_SET"], &[100]).energy(), 3);
}

#[test]
fn pendulum_draws_one_more_every_third_turn() {
    // `Pendulum.BeforeHandDraw` counts the turn; `ModifyHandDraw` adds `Cards` when it wraps to 0.
    let extra = var("PENDULUM", "Cards") as usize;
    let mut c = fight(&["PENDULUM"], &[100]);
    let mut hands = vec![c.pile(Hand).len()];
    for _ in 0..2 {
        next_turn(&mut c);
        hands.push(c.pile(Hand).len());
    }
    assert_eq!(hands, [5, 5, 5 + extra]);
}

#[test]
fn pendulum_counter_carries_over_from_the_last_fight() {
    let mut c = unstarted_with(vec![with_counter("PENDULUM", 2)], &[100]);
    c.start_turn();
    assert_eq!(c.pile(Hand).len(), 5 + var("PENDULUM", "Cards") as usize);
    assert_eq!(c.relics()[0].counter, 0);
}

#[test]
fn bag_of_preparation_draws_more_on_turn_1_only() {
    let extra = var("BAG_OF_PREPARATION", "Cards") as usize;
    let mut c = fight(&["BAG_OF_PREPARATION"], &[100]);
    assert_eq!(c.pile(Hand).len(), 5 + extra);
    next_turn(&mut c);
    assert_eq!(c.pile(Hand).len(), 5);
}

#[test]
fn festive_popper_hits_every_enemy_unpowered_on_turn_1() {
    // `DamageVar(9, Unpowered)`: Vajra's Strength does not add to it.
    let damage = var("FESTIVE_POPPER", "Damage") as u32;
    let mut c = fight(&["VAJRA", "FESTIVE_POPPER"], &[100, 100]);
    assert!(c.enemies().iter().all(|e| e.hp == 100 - damage));
    next_turn(&mut c);
    assert!(c.enemies().iter().all(|e| e.hp == 100 - damage));
}

#[test]
fn festive_popper_can_win_the_fight_and_burning_blood_heals() {
    let mut c = unstarted(&["FESTIVE_POPPER", "BURNING_BLOOD"], &[9]);
    c.player_mut().hp = 50;
    c.start_turn();
    assert_eq!(c.state(), FightState::Won);
    assert_eq!(c.player().hp, 50 + var("BURNING_BLOOD", "Heal") as u32);
}

#[test]
fn blood_vial_heals_on_turn_1_only() {
    let heal = var("BLOOD_VIAL", "Heal") as u32;
    let mut c = unstarted(&["BLOOD_VIAL"], &[100]);
    c.player_mut().hp = 50;
    c.start_turn();
    assert_eq!(c.player().hp, 50 + heal);
    next_turn(&mut c);
    assert_eq!(c.player().hp, 50 + heal);
}

#[test]
fn lantern_gives_energy_on_turn_1_only() {
    let extra = var("LANTERN", "Energy") as u32;
    assert_eq!(energy_over_three_turns(&["LANTERN"]), [3 + extra, 3, 3]);
}

#[test]
fn happy_flower_gives_energy_every_third_turn() {
    let extra = var("HAPPY_FLOWER", "Energy") as u32;
    assert_eq!(
        energy_over_three_turns(&["HAPPY_FLOWER"]),
        [3, 3, 3 + extra]
    );
}

#[test]
fn happy_flower_counter_carries_over_from_the_last_fight() {
    let mut c = unstarted_with(vec![with_counter("HAPPY_FLOWER", 2)], &[100]);
    c.start_turn();
    assert_eq!(c.energy(), 3 + var("HAPPY_FLOWER", "Energy") as u32);
    assert_eq!(c.relics()[0].counter, 0);
}

#[test]
fn bread_loses_energy_on_turn_1_then_adds_some() {
    // `Bread.ModifyMaxEnergy` adds `GainEnergy` except on turn 1, and `AfterSideTurnStart` takes
    // `LoseEnergy` on turn 1.
    let lose = var("BREAD", "LoseEnergy") as u32;
    let gain = var("BREAD", "GainEnergy") as u32;
    assert_eq!(
        energy_over_three_turns(&["BREAD"]),
        [3 - lose, 3 + gain, 3 + gain]
    );
}

#[test]
fn brimstone_gives_strength_to_both_sides_every_turn() {
    let mine = var("BRIMSTONE", "SelfStrength");
    let theirs = var("BRIMSTONE", "EnemyStrength");
    let mut c = fight(&["BRIMSTONE"], &[100, 100]);
    assert_eq!(c.player().power(STRENGTH), mine);
    assert!(c.enemies().iter().all(|e| e.power(STRENGTH) == theirs));
    next_turn(&mut c);
    assert_eq!(c.player().power(STRENGTH), 2 * mine);
    assert!(c.enemies().iter().all(|e| e.power(STRENGTH) == 2 * theirs));
}

const BARRICADE: &str = "BARRICADE_POWER";
const SELF_FORMING_CLAY: &str = "SELF_FORMING_CLAY_POWER";

/// Puts a new card in the hand and plays it at enemy 0.
fn play_card(c: &mut Combat, id: &str) {
    let card = c.make_card(id, 0).unwrap();
    c.add_to_hand(card);
    let index = c.pile(Hand).len() - 1;
    let target = (c.db().def(card.def).target == TargetType::AnyEnemy).then_some(0);
    c.play(index, target).unwrap();
}

fn enemy_hp(c: &Combat) -> u32 {
    c.enemies()[0].hp
}

#[test]
fn strike_dummy_adds_damage_to_strikes_only() {
    // `StrikeDummy.ModifyDamageAdditive`: `ExtraDamage` for a powered attack whose card has the
    // Strike tag, in the additive pass with Strength.
    let extra = var("STRIKE_DUMMY", "ExtraDamage") as u32;
    let mut c = fight(&["STRIKE_DUMMY", "VAJRA"], &[100]);
    play_card(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(enemy_hp(&c), 100 - (6 + extra + 1));
    let before = enemy_hp(&c);
    play_card(&mut c, "ANGER");
    assert_eq!(enemy_hp(&c), before - (6 + 1));
}

#[test]
fn strike_dummy_does_not_add_to_unpowered_damage() {
    let damage = var("FESTIVE_POPPER", "Damage") as u32;
    let c = fight(&["STRIKE_DUMMY", "FESTIVE_POPPER"], &[100]);
    assert_eq!(enemy_hp(&c), 100 - damage);
}

#[test]
fn paper_phrog_raises_vulnerable_to_175_percent() {
    // 1.5 + 0.25 on a powered attack: a Strike's 6 becomes 10.5, and 10 HP are lost.
    let mut c = fight(&["PAPER_PHROG"], &[100]);
    c.apply_enemy_power(0, VULNERABLE, 2);
    play_card(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(enemy_hp(&c), 100 - 10);
    let mut plain = fight(&[], &[100]);
    plain.apply_enemy_power(0, VULNERABLE, 2);
    play_card(&mut plain, "STRIKE_IRONCLAD");
    assert_eq!(enemy_hp(&plain), 100 - 9);
}

#[test]
fn paper_phrog_does_not_help_the_owner_take_more() {
    let mut c = fight(&["PAPER_PHROG"], &[100]);
    c.apply_player_power(VULNERABLE, 2);
    assert_eq!(c.enemy_attack(0, 10, 1), 15);
}

#[test]
fn paper_krane_cuts_the_damage_a_weakened_enemy_deals_to_the_owner() {
    // Weak's 0.75 becomes 0.60 against the owner: 20 is 12, not 15.
    let mut c = fight(&["PAPER_KRANE"], &[100]);
    c.apply_enemy_power(0, WEAK, 2);
    assert_eq!(c.enemy_attack(0, 20, 1), 12);
    let mut plain = fight(&[], &[100]);
    plain.apply_enemy_power(0, WEAK, 2);
    assert_eq!(plain.enemy_attack(0, 20, 1), 15);
}

#[test]
fn paper_krane_leaves_weak_on_other_targets_alone() {
    let mut c = fight(&["PAPER_KRANE"], &[100]);
    c.apply_player_power(WEAK, 2);
    play_card(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(enemy_hp(&c), 100 - 4);
}

#[test]
fn charons_ashes_hits_every_living_enemy_unpowered_on_each_exhaust() {
    let damage = var("CHARONS_ASHES", "Damage") as u32;
    let mut c = fight(&["VAJRA", "CHARONS_ASHES"], &[100, 100, 100]);
    c.apply_enemy_power(0, VULNERABLE, 2);
    c.enemies_mut()[2].hp = 0;
    c.exhaust(0).unwrap();
    assert_eq!(c.enemies()[0].hp, 100 - damage);
    assert_eq!(c.enemies()[1].hp, 100 - damage);
    assert_eq!(c.enemies()[2].hp, 0);
}

#[test]
fn charons_ashes_triggers_on_an_ethereal_exhaust_at_turn_end() {
    let damage = var("CHARONS_ASHES", "Damage") as u32;
    let mut c = fight(&["CHARONS_ASHES"], &[100]);
    let dazed = c.make_card("DAZED", 0).unwrap();
    c.add_to_hand(dazed);
    c.end_turn().unwrap();
    assert_eq!(enemy_hp(&c), 100 - damage);
}

#[test]
fn self_forming_clay_gives_block_at_the_next_turn_start() {
    let block = var("SELF_FORMING_CLAY", "BlockNextTurn") as u32;
    let mut c = fight(&["SELF_FORMING_CLAY"], &[100]);
    assert_eq!(c.enemy_attack(0, 5, 1), 5);
    assert_eq!(c.player().power(SELF_FORMING_CLAY), block as i32);
    assert_eq!(c.block(), 0);
    next_turn(&mut c);
    assert_eq!(c.block(), block);
    assert_eq!(c.player().power(SELF_FORMING_CLAY), 0);
}

#[test]
fn self_forming_clay_stacks_per_unblocked_hit_and_ignores_fully_blocked_hits() {
    let block = var("SELF_FORMING_CLAY", "BlockNextTurn");
    let mut c = fight(&["SELF_FORMING_CLAY"], &[100]);
    c.gain_block(10);
    assert_eq!(c.enemy_attack(0, 5, 1), 0);
    assert_eq!(c.player().power(SELF_FORMING_CLAY), 0);
    c.player_mut().block = 0;
    c.enemy_attack(0, 5, 2);
    assert_eq!(c.player().power(SELF_FORMING_CLAY), 2 * block);
}

#[test]
fn self_forming_clay_block_ignores_dexterity_and_adds_to_barricade_block() {
    let block = var("SELF_FORMING_CLAY", "BlockNextTurn") as u32;
    let mut c = fight(&["SELF_FORMING_CLAY"], &[100]);
    c.apply_player_power(DEXTERITY, 5);
    c.apply_player_power(BARRICADE, 1);
    c.enemy_attack(0, 5, 1);
    c.gain_block(4);
    next_turn(&mut c);
    assert_eq!(c.block(), 4 + block);
}

#[test]
fn demon_tongue_heals_the_first_hp_loss_on_the_owners_turn_only() {
    let mut c = fight(&["DEMON_TONGUE"], &[100]);
    c.lose_hp(10);
    assert_eq!(c.player().hp, 80);
    c.lose_hp(10);
    assert_eq!(c.player().hp, 70);
    next_turn(&mut c);
    c.lose_hp(10);
    assert_eq!(c.player().hp, 70);
}

#[test]
fn centennial_puzzle_draws_cards_on_the_first_hp_loss_only() {
    let cards = var("CENTENNIAL_PUZZLE", "Cards") as usize;
    let mut c = fight(&["CENTENNIAL_PUZZLE"], &[100]);
    c.gain_block(10);
    c.enemy_attack(0, 5, 1);
    assert_eq!(c.pile(Hand).len(), 5);
    c.player_mut().block = 0;
    c.enemy_attack(0, 5, 1);
    assert_eq!(c.pile(Hand).len(), 5 + cards);
    c.enemy_attack(0, 5, 1);
    assert_eq!(c.pile(Hand).len(), 5 + cards);
}

#[test]
fn red_skull_gives_strength_at_half_hp_and_takes_it_back_when_healed() {
    let strength = var("RED_SKULL", "StrengthPower");
    let mut c = fight(&["RED_SKULL"], &[100]);
    assert_eq!(c.player().power(STRENGTH), 0);
    c.lose_hp(45);
    assert_eq!(c.player().power(STRENGTH), strength);
    play_card(&mut c, "NOT_YET");
    assert_eq!(c.player().power(STRENGTH), 0);
    c.lose_hp(10);
    assert_eq!(c.player().power(STRENGTH), strength);
}

#[test]
fn red_skull_threshold_includes_exactly_half() {
    let strength = var("RED_SKULL", "StrengthPower");
    let mut at_half = unstarted(&["RED_SKULL"], &[100]);
    at_half.player_mut().hp = 40;
    at_half.start_turn();
    assert_eq!(at_half.player().power(STRENGTH), strength);
    let mut above = unstarted(&["RED_SKULL"], &[100]);
    above.player_mut().hp = 41;
    above.start_turn();
    assert_eq!(above.player().power(STRENGTH), 0);
}

#[test]
fn red_skull_and_centennial_puzzle_both_answer_one_hit() {
    let mut c = fight(&["RED_SKULL", "CENTENNIAL_PUZZLE"], &[100]);
    c.enemy_attack(0, 45, 1);
    assert_eq!(
        c.player().power(STRENGTH),
        var("RED_SKULL", "StrengthPower")
    );
    assert_eq!(
        c.pile(Hand).len(),
        5 + var("CENTENNIAL_PUZZLE", "Cards") as usize
    );
}

#[test]
fn ruined_helmet_doubles_only_the_first_strength_gain_of_a_fight() {
    let mut c = fight(&["RUINED_HELMET"], &[100]);
    c.apply_player_power(STRENGTH, -1);
    assert_eq!(c.player().power(STRENGTH), -1);
    c.apply_player_power(STRENGTH, 2);
    assert_eq!(c.player().power(STRENGTH), -1 + 4);
    c.apply_player_power(STRENGTH, 2);
    assert_eq!(c.player().power(STRENGTH), -1 + 4 + 2);
}

#[test]
fn ruined_helmet_doubles_red_skulls_strength_but_not_its_removal() {
    // `RedSkull` applies +3 (doubled to 6) and later -3 (not above 0, so not doubled): 3 stay.
    let strength = var("RED_SKULL", "StrengthPower");
    let mut c = fight(&["RED_SKULL", "RUINED_HELMET"], &[100]);
    c.lose_hp(45);
    assert_eq!(c.player().power(STRENGTH), 2 * strength);
    play_card(&mut c, "NOT_YET");
    assert_eq!(c.player().power(STRENGTH), strength);
}
