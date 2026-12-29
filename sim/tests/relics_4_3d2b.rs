//! Behaviour tests of step 4.3d2b: the damage, block and HP relics. Expected numbers are read
//! from `relics.json` and worked out by hand from the decompiled relic classes named in each
//! test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState};
use sts2_sim::effect::EffectDb;
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

const BARRICADE: &str = "BARRICADE_POWER";
const VULNERABLE: &str = "VULNERABLE_POWER";

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn relic_db() -> RelicDb {
    RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap()
}

/// What a relic's var is in the data, e.g. `("ORICHALCUM", "Block")`.
fn var(relic: &str, name: &str) -> i32 {
    relic_db().var(relic, name).unwrap() as i32
}

/// A fight of `deck` holding `relics`, against enemies of the given HP, with turn 1 begun.
fn fight_of(deck: &[(&str, u8)], relics: &[&str], enemy_hp: &[u32], player_hp: u32) -> Combat {
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    fight_held(deck, held, enemy_hp, player_hp)
}

/// [`fight_of`] with relics that carry state from earlier fights.
fn fight_held(
    deck: &[(&str, u8)],
    held: Vec<RelicInstance>,
    enemy_hp: &[u32],
    player_hp: u32,
) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(deck);
    setup.player_hp = player_hp;
    setup.enemies = enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect();
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held)
        .unwrap();
    c.start_turn();
    c
}

const STRIKES: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];
const DEFENDS: [(&str, u8); 10] = [("DEFEND_IRONCLAD", 0); 10];
const THREE_STRIKES: [(&str, u8); 3] = [("STRIKE_IRONCLAD", 0); 3];

/// Plays every card of the hand, in order, at the first enemy.
fn play_hand(c: &mut Combat) {
    while !c.pile(sts2_sim::pile::PileKind::Hand).is_empty() {
        c.play(0, Some(0)).unwrap();
    }
}

#[test]
fn cloak_clasp_gives_block_for_each_card_left_in_the_hand() {
    // `CloakClasp.BeforeSideTurnEnd`: `(int)(cards in hand * Block)`. Barricade keeps the block
    // through the start of the next turn so the test can read it.
    let mut c = fight_of(&STRIKES, &["CLOAK_CLASP"], &[1000], 80);
    c.apply_player_power(BARRICADE, 1);
    c.end_turn().unwrap();
    assert_eq!(c.block() as i32, 5 * var("CLOAK_CLASP", "Block"));
}

#[test]
fn cloak_clasp_gives_nothing_for_an_empty_hand() {
    let mut c = fight_of(&THREE_STRIKES, &["CLOAK_CLASP"], &[1000], 80);
    c.apply_player_power(BARRICADE, 1);
    play_hand(&mut c);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 0);
}

#[test]
fn screaming_flagon_hurts_every_enemy_when_the_hand_is_empty() {
    // `ScreamingFlagon.BeforeSideTurnEnd`: unpowered damage, so Vulnerable changes nothing.
    let damage = var("SCREAMING_FLAGON", "Damage") as u32;
    let mut c = fight_of(&THREE_STRIKES, &["SCREAMING_FLAGON"], &[1000, 1000], 80);
    c.apply_enemy_power(0, VULNERABLE, 2);
    play_hand(&mut c);
    let before: Vec<u32> = c.enemies().iter().map(|e| e.hp).collect();
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, before[0] - damage);
    assert_eq!(c.enemies()[1].hp, before[1] - damage);
}

#[test]
fn screaming_flagon_does_nothing_while_cards_remain_in_the_hand() {
    let mut c = fight_of(&STRIKES, &["SCREAMING_FLAGON"], &[1000], 80);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 1000);
}

#[test]
fn screaming_flagon_skips_a_dead_enemy() {
    let damage = var("SCREAMING_FLAGON", "Damage") as u32;
    let mut c = fight_of(&THREE_STRIKES, &["SCREAMING_FLAGON"], &[1000, 1000], 80);
    c.enemies_mut()[1].hp = 0;
    play_hand(&mut c);
    let before = c.enemies()[0].hp;
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, before - damage);
    assert_eq!(c.enemies()[1].hp, 0);
}

#[test]
fn orichalcum_gives_block_when_the_turn_ends_with_none() {
    let block = var("ORICHALCUM", "Block") as u32;
    let mut c = fight_of(&STRIKES, &["ORICHALCUM"], &[1000], 80);
    c.apply_player_power(BARRICADE, 1);
    c.end_turn().unwrap();
    assert_eq!(c.block(), block);
    // The next turn end has block 6 left (Barricade), so it does not arm: no second gift.
    c.end_turn().unwrap();
    assert_eq!(c.block(), block);
}

#[test]
fn orichalcum_gives_nothing_when_the_player_has_block_at_the_turn_end() {
    let mut c = fight_of(&DEFENDS, &["ORICHALCUM"], &[1000], 80);
    c.apply_player_power(BARRICADE, 1);
    c.play(0, None).unwrap();
    let blocked = c.block();
    assert!(blocked > 0);
    c.end_turn().unwrap();
    assert_eq!(c.block(), blocked);
}

#[test]
fn orichalcum_checks_block_before_cloak_clasp_gives_any() {
    // `Orichalcum.BeforeSideTurnEndVeryEarly` arms it at block 0, before any
    // `BeforeSideTurnEnd` relic runs, so Cloak Clasp's block does not stop it.
    let clasp = 5 * var("CLOAK_CLASP", "Block") as u32;
    let orichalcum = var("ORICHALCUM", "Block") as u32;
    for order in [["CLOAK_CLASP", "ORICHALCUM"], ["ORICHALCUM", "CLOAK_CLASP"]] {
        let mut c = fight_of(&STRIKES, &order, &[1000], 80);
        c.apply_player_power(BARRICADE, 1);
        c.end_turn().unwrap();
        assert_eq!(c.block(), clasp + orichalcum, "{order:?}");
    }
}

#[test]
fn parrying_shield_hurts_an_enemy_when_the_player_ends_the_turn_with_enough_block() {
    // `ParryingShield.AfterSideTurnEnd`: at least `Block` block, then `Damage` unpowered.
    let damage = var("PARRYING_SHIELD", "Damage") as u32;
    let mut c = fight_of(&DEFENDS, &["PARRYING_SHIELD"], &[1000], 80);
    c.play(0, None).unwrap();
    c.play(0, None).unwrap();
    assert_eq!(c.block(), 10);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 1000 - damage);
}

#[test]
fn parrying_shield_does_nothing_below_its_block_threshold() {
    let mut c = fight_of(&DEFENDS, &["PARRYING_SHIELD"], &[1000], 80);
    c.play(0, None).unwrap();
    assert_eq!(c.block(), 5);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 1000);
}

#[test]
fn parrying_shield_never_picks_a_dead_enemy() {
    let damage = var("PARRYING_SHIELD", "Damage") as u32;
    let mut c = fight_of(&DEFENDS, &["PARRYING_SHIELD"], &[1000, 1000], 80);
    c.enemies_mut()[0].hp = 0;
    c.play(0, None).unwrap();
    c.play(0, None).unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 0);
    assert_eq!(c.enemies()[1].hp, 1000 - damage);
}

#[test]
fn parrying_shield_can_win_the_fight_before_the_enemy_side() {
    let damage = var("PARRYING_SHIELD", "Damage");
    let mut c = fight_of(&DEFENDS, &["PARRYING_SHIELD"], &[damage as u32], 80);
    c.play(0, None).unwrap();
    c.play(0, None).unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.state(), FightState::Won);
}

#[test]
fn sturdy_clamp_keeps_block_up_to_its_cap_into_the_next_turn() {
    // `SturdyClamp.ShouldClearBlock` keeps it, `AfterPreventingBlockClear` removes the excess
    // above 10.
    let mut c = fight_of(&STRIKES, &["STURDY_CLAMP"], &[1000], 80);
    c.gain_block(25);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 10);
}

#[test]
fn sturdy_clamp_keeps_block_below_its_cap_whole() {
    let mut c = fight_of(&STRIKES, &["STURDY_CLAMP"], &[1000], 80);
    c.gain_block(8);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 8);
}

#[test]
fn sturdy_clamp_is_never_asked_when_barricade_already_keeps_the_block() {
    // Powers come before relics in the listener order, so Barricade is the preventer.
    let mut c = fight_of(&STRIKES, &["STURDY_CLAMP"], &[1000], 80);
    c.apply_player_power(BARRICADE, 1);
    c.gain_block(25);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 25);
}

#[test]
fn block_is_cleared_without_sturdy_clamp() {
    let mut c = fight_of(&STRIKES, &[], &[1000], 80);
    c.gain_block(25);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 0);
}

/// The first enemy hits the player `hits` times for `damage`; returns the HP lost.
fn hit(c: &mut Combat, damage: u32, hits: u32) -> u32 {
    c.enemy_attack(0, damage, hits)
}

#[test]
fn tungsten_rod_takes_one_off_every_hp_loss() {
    // `TungstenRod.ModifyHpLostAfterOsty`: `max(0, amount - HpLossReduction)` after block.
    let reduction = var("TUNGSTEN_ROD", "HpLossReduction") as u32;
    let mut c = fight_of(&STRIKES, &["TUNGSTEN_ROD"], &[1000], 80);
    assert_eq!(hit(&mut c, 10, 1), 10 - reduction);
    c.gain_block(4);
    assert_eq!(hit(&mut c, 10, 1), 6 - reduction);
}

#[test]
fn tungsten_rod_never_makes_an_hp_loss_negative() {
    let mut c = fight_of(&STRIKES, &["TUNGSTEN_ROD"], &[1000], 80);
    assert_eq!(hit(&mut c, 1, 1), 0);
    assert_eq!(c.player().hp, 80);
}

#[test]
fn tungsten_rod_takes_its_point_off_the_decimal_loss() {
    // 7 damage on a Vulnerable player is 10.5; 9.5 is 9 HP once the fraction is dropped.
    let mut c = fight_of(&STRIKES, &["TUNGSTEN_ROD"], &[1000], 80);
    c.apply_player_power(VULNERABLE, 2);
    assert_eq!(hit(&mut c, 7, 1), 9);
}

#[test]
fn tungsten_rod_also_reduces_hp_a_card_costs() {
    let mut c = fight_of(&STRIKES, &["TUNGSTEN_ROD"], &[1000], 80);
    assert_eq!(c.lose_hp(5), 4);
}

#[test]
fn beating_remnant_stops_the_player_losing_more_than_its_cap_in_a_turn() {
    // `BeatingRemnant.ModifyHpLostAfterOsty`: `min(amount, MaxHpLoss - lost this turn)`.
    let cap = var("BEATING_REMNANT", "MaxHpLoss") as u32;
    let mut c = fight_of(&STRIKES, &["BEATING_REMNANT"], &[1000], 80);
    assert_eq!(hit(&mut c, 15, 1), 15);
    assert_eq!(hit(&mut c, 15, 1), cap - 15);
    assert_eq!(hit(&mut c, 15, 1), 0);
    assert_eq!(c.player().hp, 80 - cap);
}

#[test]
fn beating_remnant_counts_only_the_hp_lost_not_the_block() {
    let cap = var("BEATING_REMNANT", "MaxHpLoss") as u32;
    let mut c = fight_of(&STRIKES, &["BEATING_REMNANT"], &[1000], 80);
    c.gain_block(10);
    assert_eq!(hit(&mut c, 15, 1), 5);
    assert_eq!(hit(&mut c, 100, 1), cap - 5);
}

#[test]
fn beating_remnant_starts_over_on_the_players_next_turn() {
    let cap = var("BEATING_REMNANT", "MaxHpLoss") as u32;
    let mut c = fight_of(&STRIKES, &["BEATING_REMNANT"], &[1000], 80);
    assert_eq!(hit(&mut c, 100, 1), cap);
    c.end_turn().unwrap();
    assert_eq!(hit(&mut c, 100, 1), cap);
}

#[test]
fn a_lethal_hit_still_kills_a_player_with_beating_remnant_below_its_cap() {
    let mut c = fight_of(&STRIKES, &["BEATING_REMNANT"], &[1000], 80);
    c.player_mut().hp = 10;
    assert_eq!(hit(&mut c, 15, 1), 10);
    assert_eq!(c.state(), FightState::Lost);
}

#[test]
fn lizard_tail_saves_the_player_once_and_heals_half_of_max_hp() {
    // `LizardTail.ShouldDieLate` refuses the death once; `AfterPreventingDeath` heals
    // `max(1, MaxHp * Heal / 100)`.
    let mut c = fight_of(&STRIKES, &["LIZARD_TAIL"], &[1000], 80);
    c.player_mut().hp = 10;
    hit(&mut c, 50, 1);
    assert_eq!(c.player().hp, 40);
    assert_eq!(c.state(), FightState::Ongoing);
    assert!(c.relics()[0].used_up);
    c.player_mut().hp = 10;
    hit(&mut c, 50, 1);
    assert_eq!(c.state(), FightState::Lost);
}

#[test]
fn lizard_tail_drops_the_fraction_of_its_heal() {
    let mut c = fight_of(&STRIKES, &["LIZARD_TAIL"], &[1000], 75);
    c.player_mut().hp = 5;
    hit(&mut c, 50, 1);
    assert_eq!(c.player().hp, 37);
}

#[test]
fn lizard_tail_saves_the_player_from_hp_a_card_costs() {
    let mut c = fight_of(&STRIKES, &["LIZARD_TAIL"], &[1000], 80);
    c.player_mut().hp = 5;
    c.lose_hp(5);
    assert_eq!(c.player().hp, 40);
    assert_eq!(c.state(), FightState::Ongoing);
}

#[test]
fn a_used_up_lizard_tail_does_not_save_the_player() {
    let spent = RelicInstance {
        used_up: true,
        ..RelicInstance::new("LIZARD_TAIL")
    };
    let mut c = fight_held(&STRIKES, vec![spent], &[1000], 80);
    c.player_mut().hp = 5;
    hit(&mut c, 50, 1);
    assert_eq!(c.state(), FightState::Lost);
}

#[test]
fn gremlin_horn_gives_energy_and_a_card_when_an_enemy_dies() {
    // `GremlinHorn.AfterDeath`: Energy and Cards for an enemy's death.
    let mut c = fight_of(&STRIKES, &["GREMLIN_HORN"], &[6, 1000], 80);
    let hand = c.pile(sts2_sim::pile::PileKind::Hand).len();
    let energy = c.energy();
    c.play(0, Some(0)).unwrap();
    // The Strike costs 1 energy and leaves the hand; the horn pays one back and draws one.
    assert_eq!(
        c.energy(),
        energy - 1 + var("GREMLIN_HORN", "Energy") as u32
    );
    assert_eq!(c.pile(sts2_sim::pile::PileKind::Hand).len(), hand);
}

#[test]
fn gremlin_horn_ignores_a_hit_that_does_not_kill() {
    let mut c = fight_of(&STRIKES, &["GREMLIN_HORN"], &[1000], 80);
    let energy = c.energy();
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.energy(), energy - 1);
}

#[test]
fn gremlin_horn_ignores_the_players_own_death_prevented_by_lizard_tail() {
    // The horn checks `target.Side != owner.Side`.
    let mut c = fight_of(&STRIKES, &["GREMLIN_HORN", "LIZARD_TAIL"], &[1000], 80);
    c.player_mut().hp = 5;
    let energy = c.energy();
    hit(&mut c, 50, 1);
    assert_eq!(c.energy(), energy);
}

#[test]
fn meat_on_the_bone_heals_after_a_win_at_or_below_its_threshold() {
    // `MeatOnTheBone.AfterCombatVictoryEarly`: `HP <= (int)(MaxHp * HpThreshold / 100)`.
    let heal = var("MEAT_ON_THE_BONE", "Heal") as u32;
    let threshold = 80 * var("MEAT_ON_THE_BONE", "HpThreshold") as u32 / 100;
    for (hp, healed) in [(threshold, heal), (threshold + 1, 0)] {
        let mut c = fight_of(&STRIKES, &["MEAT_ON_THE_BONE"], &[6], 80);
        c.player_mut().hp = hp;
        c.play(0, Some(0)).unwrap();
        assert_eq!(c.state(), FightState::Won);
        assert_eq!(c.player().hp, hp + healed, "from {hp}");
    }
}

#[test]
fn meat_on_the_bone_does_not_heal_during_the_fight() {
    let mut c = fight_of(&STRIKES, &["MEAT_ON_THE_BONE"], &[1000], 80);
    c.player_mut().hp = 10;
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.player().hp, 10);
}

#[test]
fn meat_on_the_bone_heals_before_burning_blood_and_both_apply() {
    let meat = var("MEAT_ON_THE_BONE", "Heal") as u32;
    let blood = var("BURNING_BLOOD", "Heal") as u32;
    let mut c = fight_of(&STRIKES, &["BURNING_BLOOD", "MEAT_ON_THE_BONE"], &[6], 80);
    c.player_mut().hp = 40;
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.player().hp, 40 + meat + blood);
}

#[test]
fn lava_lamp_notes_the_first_hp_lost_in_the_fight() {
    // `LavaLamp.AfterDamageReceived`: unblocked damage above 0 that is not Unblockable.
    let mut c = fight_of(&STRIKES, &["LAVA_LAMP"], &[1000], 80);
    assert!(!c.relics()[0].flag);
    c.gain_block(10);
    hit(&mut c, 10, 1);
    assert!(
        !c.relics()[0].flag,
        "fully blocked damage is not a hit taken"
    );
    hit(&mut c, 1, 1);
    assert!(c.relics()[0].flag);
}

#[test]
fn lava_lamp_ignores_unblockable_hp_loss() {
    let mut c = fight_of(&STRIKES, &["LAVA_LAMP"], &[1000], 80);
    c.lose_hp(5);
    assert!(!c.relics()[0].flag);
}

#[test]
fn lava_lamp_forgets_the_last_fights_damage_when_a_room_is_entered() {
    let dented = RelicInstance {
        flag: true,
        ..RelicInstance::new("LAVA_LAMP")
    };
    let c = fight_held(&STRIKES, vec![dented], &[1000], 80);
    assert!(!c.relics()[0].flag);
}

#[test]
fn miniature_cannon_adds_damage_to_an_upgraded_attack_only() {
    // `MiniatureCannon.ModifyDamageAdditive`: `ExtraDamage` on a powered attack from an upgraded
    // card. Strike deals 6, 9 once upgraded.
    let extra = var("MINIATURE_CANNON", "ExtraDamage") as u32;
    let deck = [("STRIKE_IRONCLAD", 1); 10];
    let mut c = fight_of(&deck, &["MINIATURE_CANNON"], &[1000], 80);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 1000 - 9 - extra);
    let mut c = fight_of(&STRIKES, &["MINIATURE_CANNON"], &[1000], 80);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].hp, 1000 - 6);
}

#[test]
fn miniature_cannon_does_not_change_unpowered_damage() {
    let deck = [("STRIKE_IRONCLAD", 1); 3];
    let mut c = fight_of(
        &deck,
        &["MINIATURE_CANNON", "SCREAMING_FLAGON"],
        &[1000],
        80,
    );
    play_hand(&mut c);
    let before = c.enemies()[0].hp;
    c.end_turn().unwrap();
    assert_eq!(
        before - c.enemies()[0].hp,
        var("SCREAMING_FLAGON", "Damage") as u32
    );
}

/// An X-cost fight: a Whirlwind and four Strikes, all in the first hand.
fn x_fight(relics: &[&str]) -> Combat {
    let deck = [
        ("WHIRLWIND", 0),
        ("STRIKE_IRONCLAD", 0),
        ("STRIKE_IRONCLAD", 0),
        ("STRIKE_IRONCLAD", 0),
        ("STRIKE_IRONCLAD", 0),
    ];
    fight_of(&deck, relics, &[1000], 80)
}

/// The hand index of Whirlwind.
fn whirlwind_at(c: &Combat) -> usize {
    c.pile_ids(sts2_sim::pile::PileKind::Hand)
        .iter()
        .position(|id| *id == "WHIRLWIND")
        .unwrap()
}

#[test]
fn chemical_x_adds_to_the_x_a_card_is_played_with_not_to_the_energy_spent() {
    // `CardModel.ResolveEnergyXValue` runs `Hook.ModifyXValue` over the captured X.
    let increase = var("CHEMICAL_X", "Increase") as u32;
    let mut c = x_fight(&["CHEMICAL_X"]);
    let at = whirlwind_at(&c);
    c.play(at, None).unwrap();
    assert_eq!(c.energy(), 0);
    assert_eq!(c.last_x(), 3);
    assert_eq!(c.enemies()[0].hp, 1000 - 5 * (3 + increase));
}

#[test]
fn chemical_x_still_gives_its_increase_at_zero_energy() {
    let increase = var("CHEMICAL_X", "Increase") as u32;
    let mut c = x_fight(&["CHEMICAL_X"]);
    for _ in 0..3 {
        let at = c
            .pile_ids(sts2_sim::pile::PileKind::Hand)
            .iter()
            .position(|id| *id == "STRIKE_IRONCLAD")
            .unwrap();
        c.play(at, Some(0)).unwrap();
    }
    let before = c.enemies()[0].hp;
    let at = whirlwind_at(&c);
    c.play(at, None).unwrap();
    assert_eq!(c.last_x(), 0);
    assert_eq!(before - c.enemies()[0].hp, 5 * increase);
}

#[test]
fn an_x_card_without_chemical_x_uses_the_energy_left() {
    let mut c = x_fight(&[]);
    let at = whirlwind_at(&c);
    c.play(at, None).unwrap();
    assert_eq!(c.enemies()[0].hp, 1000 - 5 * 3);
}

#[test]
fn vambrace_doubles_the_first_block_of_the_fight_only() {
    // `Vambrace.ModifyBlockMultiplicative`: x2 until the card it doubled has been played.
    let mut c = fight_of(&DEFENDS, &["VAMBRACE"], &[1000], 80);
    c.play(0, None).unwrap();
    assert_eq!(c.block(), 10);
    c.play(0, None).unwrap();
    assert_eq!(c.block(), 15);
}

#[test]
fn vambrace_applies_dexterity_before_doubling_and_frail_with_it() {
    let mut c = fight_of(&DEFENDS, &["VAMBRACE"], &[1000], 80);
    c.apply_player_power("DEXTERITY_POWER", 2);
    c.play(0, None).unwrap();
    assert_eq!(c.block(), (5 + 2) * 2);
    let mut c = fight_of(&DEFENDS, &["VAMBRACE"], &[1000], 80);
    c.apply_player_power("FRAIL_POWER", 2);
    c.play(0, None).unwrap();
    // 5 * 0.75 * 2 = 7.5, truncated when it is added.
    assert_eq!(c.block(), 7);
}

#[test]
fn vambrace_ignores_block_that_no_card_gave() {
    // Cloak Clasp's block has no card source, so it neither doubles nor spends Vambrace.
    let mut c = fight_of(&DEFENDS, &["VAMBRACE", "CLOAK_CLASP"], &[1000], 80);
    c.apply_player_power(BARRICADE, 1);
    c.end_turn().unwrap();
    let kept = c.block();
    assert_eq!(kept, 5);
    c.play(0, None).unwrap();
    assert_eq!(c.block(), kept + 10);
}

#[test]
fn the_abacus_gives_block_when_the_discard_pile_is_shuffled_in() {
    // `CardPileCmd.Shuffle` ends in `Hook.AfterShuffle`; the opening shuffle does not.
    let block = var("THE_ABACUS", "Block");
    let mut c = fight_of(&STRIKES, &["THE_ABACUS"], &[1000], 80);
    assert_eq!(c.block(), 0, "the fight's opening shuffle gives nothing");
    for _ in 0..3 {
        c.play(0, Some(0)).unwrap();
    }
    c.draw(5);
    assert_eq!(c.block(), 0, "the draw pile still had cards");
    c.draw(1);
    assert_eq!(c.block() as i32, block);
}

#[test]
fn unceasing_top_draws_a_card_when_a_play_empties_the_hand() {
    // `UnceasingTop.AfterHandEmptied`, checked after each play. Three Strikes cost the turn's
    // three energy and leave the hand empty; the discard pile is shuffled in for the draw.
    let hand = |c: &Combat| c.pile(sts2_sim::pile::PileKind::Hand).len();
    let mut c = fight_of(&THREE_STRIKES, &["UNCEASING_TOP"], &[1000], 80);
    for _ in 0..3 {
        c.play(0, Some(0)).unwrap();
    }
    assert_eq!(
        hand(&c),
        1,
        "the last play emptied the hand, so a card came back"
    );
    let mut c = fight_of(&THREE_STRIKES, &[], &[1000], 80);
    play_hand(&mut c);
    assert_eq!(hand(&c), 0);
}

#[test]
fn unceasing_top_does_nothing_while_the_hand_has_cards() {
    let mut c = fight_of(&STRIKES, &["UNCEASING_TOP"], &[1000], 80);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.pile(sts2_sim::pile::PileKind::Hand).len(), 4);
}
