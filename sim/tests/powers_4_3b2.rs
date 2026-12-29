//! Behaviour tests of step 4.3b2: what the card-event powers do (Corruption, Free Attack, Feel No
//! Pain, Dark Embrace, Juggernaut, Rage, Rupture, Vicious, Juggling). Expected numbers are worked
//! out by hand from the decompiled power classes named in each test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, Cost};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, PlayOutcome};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::CombatRngs;

const DEXTERITY: &str = "DEXTERITY_POWER";
const FRAIL: &str = "FRAIL_POWER";
const UNMOVABLE: &str = "UNMOVABLE_POWER";
const CORRUPTION: &str = "CORRUPTION_POWER";
const FREE_ATTACK: &str = "FREE_ATTACK_POWER";
const FEEL_NO_PAIN: &str = "FEEL_NO_PAIN_POWER";
const DARK_EMBRACE: &str = "DARK_EMBRACE_POWER";
const NO_DRAW: &str = "NO_DRAW_POWER";
const RAGE: &str = "RAGE_POWER";
const RUPTURE: &str = "RUPTURE_POWER";
const JUGGLING: &str = "JUGGLING_POWER";
const STRENGTH: &str = "STRENGTH_POWER";
const JUGGERNAUT: &str = "JUGGERNAUT_POWER";
const VICIOUS: &str = "VICIOUS_POWER";
const VULNERABLE: &str = "VULNERABLE_POWER";

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight against enemies of the given HP, turn 1 started, 10 energy and empty piles, with the
/// power data loaded.
fn fight(enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let setup = CombatSetup {
        deck: &deck,
        player_hp: 80,
        enemies: enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect(),
        card_pool: "IRONCLAD_CARD_POOL",
        locked_cards: &[],
    };
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap();
    c.start_turn();
    c.set_energy(10);
    for kind in [Draw, Hand, Discard, Exhaust, Play] {
        c.replace_pile(kind, Vec::new());
    }
    c
}

/// Puts `n` new Strikes on the draw pile.
fn stock_draw_pile(c: &mut Combat, n: usize) {
    let cards: Vec<_> = (0..n)
        .map(|_| c.make_card("STRIKE_IRONCLAD", 0).unwrap())
        .collect();
    c.replace_pile(Draw, cards);
}

/// Plays a new card from the hand at enemy 0.
fn play(c: &mut Combat, id: &str) {
    let card = c.make_card(id, 0).unwrap();
    c.add_to_hand(card);
    let index = c.pile(Hand).len() - 1;
    let target = (c.db().def(card.def).target == sts2_sim::card::TargetType::AnyEnemy).then_some(0);
    assert_eq!(c.play(index, target), Ok(PlayOutcome::Done), "{id}");
}

#[test]
fn a_block_gain_below_one_still_counts_for_unmovable() {
    // `CreatureCmd.GainBlock` writes the history for a modified amount above 0 before it is
    // truncated (`CreatureCmd.cs:684`): Defend with -4 Dexterity and Frail is 0.75, no block.
    let mut c = fight(&[100]);
    c.apply_player_power(DEXTERITY, -4);
    c.apply_player_power(FRAIL, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 0);
    c.apply_player_power(UNMOVABLE, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    // The first gain used up Unmovable's one play, so this one is not doubled: 0.75, not 1.5.
    assert_eq!(c.block(), 0);
}

#[test]
fn corruption_makes_skills_cost_zero_and_exhausts_them_when_played() {
    // CorruptionPower.TryModifyEnergyCostInCombatLate and ModifyCardPlayResultLocation.
    let mut c = fight(&[100]);
    c.set_energy(3);
    c.apply_player_power(CORRUPTION, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.energy(), 3);
    assert_eq!(c.block(), 5);
    assert_eq!(c.pile_ids(Exhaust), ["DEFEND_IRONCLAD"]);
    assert!(c.pile_ids(Discard).is_empty());
}

#[test]
fn corruption_leaves_attacks_and_x_cost_cards_alone() {
    let mut c = fight(&[100]);
    c.set_energy(3);
    c.apply_player_power(CORRUPTION, 1);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.energy(), 2);
    assert_eq!(c.pile_ids(Discard), ["STRIKE_IRONCLAD"]);
    // An X-cost card still spends everything (`CardEnergyCost.GetWithModifiers` returns early).
    play(&mut c, "WHIRLWIND");
    assert_eq!(c.energy(), 0);
}

#[test]
fn corruption_exhausts_a_skill_that_an_auto_play_plays() {
    // The result location is worked out for an auto-play too (`OnPlayWrapper`, isAutoPlay).
    let mut c = fight(&[100]);
    c.set_energy(1);
    c.apply_player_power(CORRUPTION, 1);
    let defend = c.make_card("DEFEND_IRONCLAD", 0).unwrap();
    c.replace_pile(Draw, vec![defend]);
    play(&mut c, "CASCADE");
    assert_eq!(c.block(), 5);
    // Cascade is a Skill too, so it is exhausted after the card it played.
    assert_eq!(c.pile_ids(Exhaust), ["DEFEND_IRONCLAD", "CASCADE"]);
    assert!(c.pile_ids(Discard).is_empty());
}

#[test]
fn free_attack_makes_the_next_attack_free_and_is_used_up_by_it() {
    // FreeAttackPower: cost 0 in hand or play, and BeforeCardPlayed decrements it.
    let mut c = fight(&[100]);
    c.set_energy(3);
    c.apply_player_power(FREE_ATTACK, 2);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.energy(), 2, "a Skill is not free");
    play(&mut c, "STRIKE_IRONCLAD");
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.energy(), 2);
    assert_eq!(c.player().power(FREE_ATTACK), 0);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.energy(), 1);
}

#[test]
fn free_attack_is_used_up_by_an_auto_played_attack() {
    let mut c = fight(&[100]);
    c.set_energy(1);
    c.apply_player_power(FREE_ATTACK, 1);
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.replace_pile(Draw, vec![strike]);
    play(&mut c, "CASCADE");
    assert_eq!(c.enemies()[0].hp, 94);
    assert_eq!(c.player().power(FREE_ATTACK), 0);
}

#[test]
fn feel_no_pain_gains_block_for_each_exhausted_card_ignoring_dexterity() {
    // FeelNoPainPower.AfterCardExhausted: GainBlock(amount, Unpowered, no card play).
    let mut c = fight(&[100]);
    c.apply_player_power(FEEL_NO_PAIN, 4);
    c.apply_player_power(DEXTERITY, 3);
    for _ in 0..2 {
        let card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
        c.add_to_hand(card);
        c.exhaust(0).unwrap();
    }
    assert_eq!(c.block(), 8);
}

#[test]
fn dark_embrace_draws_at_once_for_a_non_ethereal_exhaust() {
    let mut c = fight(&[100]);
    stock_draw_pile(&mut c, 5);
    c.apply_player_power(DARK_EMBRACE, 2);
    let card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(card);
    c.exhaust(0).unwrap();
    assert_eq!(c.pile(Hand).len(), 2);
    assert_eq!(c.pile(Draw).len(), 3);
}

#[test]
fn dark_embrace_defers_ethereal_exhausts_to_after_the_hand_is_flushed() {
    // DarkEmbracePower: causedByEthereal only counts, AfterSideTurnEnd draws amount * count.
    let mut c = fight(&[100]);
    stock_draw_pile(&mut c, 3);
    c.apply_player_power(DARK_EMBRACE, 1);
    let dazed = c.make_card("DAZED", 0).unwrap();
    c.add_to_hand(dazed);
    c.end_turn().unwrap();
    // One card from Dark Embrace, then the next turn's draw takes the other two.
    assert_eq!(c.pile_ids(Exhaust), ["DAZED"]);
    assert_eq!(c.pile(Hand).len(), 3);
    assert!(c.pile(Draw).is_empty());
    assert_eq!(c.player().power_instance(DARK_EMBRACE).unwrap().counter, 0);
}

#[test]
fn dark_embrace_draw_respects_no_draw_in_listener_order() {
    // Both powers act in `AfterSideTurnEnd` in the order they were applied: with No Draw first it
    // is gone before Dark Embrace draws, with Dark Embrace first the draw is stopped.
    for (first, extra_draw) in [(NO_DRAW, 1), (DARK_EMBRACE, 0)] {
        let mut c = fight(&[100]);
        stock_draw_pile(&mut c, 10);
        let second = if first == NO_DRAW {
            DARK_EMBRACE
        } else {
            NO_DRAW
        };
        c.apply_player_power(first, 1);
        c.apply_player_power(second, 1);
        let dazed = c.make_card("DAZED", 0).unwrap();
        c.add_to_hand(dazed);
        c.end_turn().unwrap();
        assert_eq!(c.pile(Hand).len(), 5 + extra_draw, "{first} first");
    }
}

#[test]
fn rage_gives_block_after_each_attack_and_wears_off_at_turn_end() {
    // RagePower.AfterCardPlayed: GainBlock(amount, Unpowered) for an Attack; AfterSideTurnEnd
    // removes it.
    let mut c = fight(&[100]);
    c.apply_player_power(RAGE, 3);
    c.apply_player_power(DEXTERITY, 2);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.block(), 3, "Dexterity does not change Rage's block");
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 3 + 7, "a Skill gives no Rage block");
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.block(), 13);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(RAGE), 0);
}

#[test]
fn rage_block_does_not_count_for_unmovable() {
    // Rage's block has no card play, so it is not in the history Unmovable counts.
    let mut c = fight(&[100]);
    c.apply_player_power(RAGE, 3);
    c.apply_player_power(UNMOVABLE, 1);
    play(&mut c, "STRIKE_IRONCLAD");
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 3 + 10, "the Defend is still doubled");
}

#[test]
fn rupture_applies_strength_after_the_card_that_cost_hp_finishes() {
    // Hemokinesis loses 2 HP, then deals 15: RupturePower holds the Strength until
    // AfterCardPlayed, so those 15 are not raised.
    let mut c = fight(&[100]);
    c.apply_player_power(RUPTURE, 1);
    play(&mut c, "HEMOKINESIS");
    assert_eq!(c.enemies()[0].hp, 85);
    assert_eq!(c.player().hp, 78);
    assert_eq!(c.player().power(STRENGTH), 1);
}

#[test]
fn rupture_applies_strength_at_once_for_hp_lost_outside_a_card() {
    let mut c = fight(&[100]);
    c.apply_player_power(RUPTURE, 2);
    c.lose_hp(3);
    assert_eq!(c.player().power(STRENGTH), 2);
}

#[test]
fn rupture_ignores_fully_blocked_damage() {
    let mut c = fight(&[100]);
    c.apply_player_power(RUPTURE, 1);
    c.gain_block(10);
    c.enemy_attack(0, 5, 1);
    assert_eq!(c.player().power(STRENGTH), 0);
    c.enemy_attack(0, 12, 1);
    assert_eq!(c.player().power(STRENGTH), 1);
}

#[test]
fn juggling_adds_clones_of_the_third_attack_this_turn_to_the_hand() {
    // JugglingPower.BeforeCardPlayed: at exactly 3 Attacks, Amount clones.
    let mut c = fight(&[200]);
    c.apply_player_power(JUGGLING, 2);
    play(&mut c, "STRIKE_IRONCLAD");
    play(&mut c, "STRIKE_IRONCLAD");
    assert!(c.pile(Hand).is_empty());
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.pile_ids(Hand), ["STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.pile(Hand).len(), 2, "a fourth Attack adds nothing");
}

#[test]
fn juggling_counts_attacks_already_played_when_applied() {
    // JugglingPower.AfterApplied reads CardPlaysStarted of this turn.
    let mut c = fight(&[200]);
    play(&mut c, "STRIKE_IRONCLAD");
    play(&mut c, "STRIKE_IRONCLAD");
    c.apply_player_power(JUGGLING, 1);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.pile_ids(Hand), ["STRIKE_IRONCLAD"]);
}

#[test]
fn juggling_resets_at_turn_end() {
    let mut c = fight(&[200]);
    c.apply_player_power(JUGGLING, 1);
    play(&mut c, "STRIKE_IRONCLAD");
    play(&mut c, "STRIKE_IRONCLAD");
    c.end_turn().unwrap();
    assert_eq!(c.player().power_instance(JUGGLING).unwrap().counter, 0);
    // Without the reset this would be the third Attack and clone itself.
    let before = c.pile(Hand).len();
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.pile(Hand).len(), before - 1);
}

#[test]
fn juggling_clones_go_to_discard_on_a_full_hand_and_skip_stomps_catch_up() {
    let mut c = fight(&[500]);
    c.apply_player_power(JUGGLING, 2);
    play(&mut c, "STRIKE_IRONCLAD");
    play(&mut c, "STRIKE_IRONCLAD");
    // Stomp is added after two Attacks, so it already costs 3 - 2.
    let stomp = c.make_card("STOMP", 0).unwrap();
    c.add_to_hand(stomp);
    for _ in 0..9 {
        let filler = c.make_card("DEFEND_IRONCLAD", 0).unwrap();
        c.add_to_hand(filler);
    }
    assert_eq!(c.pile(Hand).len(), 10);
    let index = c
        .pile_ids(Hand)
        .iter()
        .position(|id| *id == "STOMP")
        .unwrap();
    c.play(index, None).unwrap();
    // One clone fits in the hand, the second goes to the discard pile.
    assert_eq!(c.pile(Hand).len(), 10);
    let clone = *c
        .pile(Hand)
        .cards()
        .iter()
        .find(|card| c.db().def(card.def).id == "STOMP")
        .unwrap();
    // The clone copied Stomp's cost of 1 but did not hear this play's reduction.
    assert_eq!(c.cost(&clone), Cost::Energy(1));
    assert_eq!(
        c.pile_ids(Discard)
            .iter()
            .filter(|i| **i == "STOMP")
            .count(),
        2
    );
}

#[test]
fn juggernaut_hits_a_random_enemy_with_the_targets_stream_on_every_block_gain() {
    // JuggernautPower.AfterBlockGained: NextItem(HittableEnemies) on `combat_targets`, then
    // Unpowered damage equal to its stacks.
    let mut c = fight(&[100, 100]);
    c.apply_player_power(JUGGERNAUT, 5);
    c.apply_player_power(STRENGTH, 3);
    let pick = CombatRngs::from_run_seed(1)
        .targets
        .next_item_index(2)
        .unwrap();
    play(&mut c, "DEFEND_IRONCLAD");
    for (i, enemy) in c.enemies().iter().enumerate() {
        let expected = if i == pick { 95 } else { 100 };
        assert_eq!(enemy.hp, expected, "enemy {i}: Strength does not add to it");
    }
}

#[test]
fn juggernaut_triggers_twice_for_evil_eyes_two_gains() {
    let mut c = fight(&[100]);
    c.apply_player_power(JUGGERNAUT, 5);
    let card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(card);
    c.exhaust(0).unwrap();
    play(&mut c, "EVIL_EYE");
    assert_eq!(c.block(), 16);
    assert_eq!(c.enemies()[0].hp, 90);
}

#[test]
fn juggernaut_ignores_a_gain_of_zero() {
    let mut c = fight(&[100]);
    c.apply_player_power(JUGGERNAUT, 5);
    c.apply_player_power(DEXTERITY, -5);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 0);
    assert_eq!(c.enemies()[0].hp, 100);
}

#[test]
fn juggernaut_killing_the_last_enemy_stops_later_power_hooks() {
    let mut c = fight(&[5]);
    c.apply_player_power(JUGGERNAUT, 5);
    c.apply_player_power(FEEL_NO_PAIN, 4);
    let card = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(card);
    play(&mut c, "DEFEND_IRONCLAD");
    assert!(c.enemies()[0].is_dead());
    // The fight is decided, so hooks that act through `IterateCombatHookListeners` stop: Feel No
    // Pain's block for an exhaust after the kill is not gained.
    c.exhaust(0).unwrap();
    assert_eq!(c.block(), 5);
}

#[test]
fn vicious_draws_when_its_owner_applies_vulnerable() {
    // ViciousPower.AfterPowerAmountChanged: applier is the owner and the power is Vulnerable.
    let mut c = fight(&[100]);
    stock_draw_pile(&mut c, 5);
    c.apply_player_power(VICIOUS, 2);
    play(&mut c, "BASH");
    assert_eq!(c.pile(Hand).len(), 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 2);
}

#[test]
fn vicious_does_not_draw_for_vulnerable_applied_with_no_applier() {
    let mut c = fight(&[100]);
    stock_draw_pile(&mut c, 5);
    c.apply_player_power(VICIOUS, 2);
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert!(c.pile(Hand).is_empty());
}
