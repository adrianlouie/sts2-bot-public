//! Behaviour tests of step 4.3b3: the play count (One Two Punch), the draw-triggered auto-play
//! (Hellraiser) and the end-of-turn auto-play (Stampede). Expected numbers are worked out by hand
//! from the decompiled power classes named in each test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, CardIdx, CardTag};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, PlayOutcome};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::{CombatRngs, Rng};

const UNMOVABLE: &str = "UNMOVABLE_POWER";
const RAGE: &str = "RAGE_POWER";
const JUGGLING: &str = "JUGGLING_POWER";
const ONE_TWO_PUNCH: &str = "ONE_TWO_PUNCH_POWER";
const HELLRAISER: &str = "HELLRAISER_POWER";
const STAMPEDE: &str = "STAMPEDE_POWER";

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

/// Puts a new card in the hand and plays it at enemy 0, returning what the play left behind.
fn play_outcome(c: &mut Combat, id: &str) -> PlayOutcome {
    let card = c.make_card(id, 0).unwrap();
    c.add_to_hand(card);
    let index = c.pile(Hand).len() - 1;
    let target = (c.db().def(card.def).target == sts2_sim::card::TargetType::AnyEnemy).then_some(0);
    c.play(index, target).unwrap()
}

/// Plays a new card from the hand at enemy 0 and expects it to finish.
fn play(c: &mut Combat, id: &str) {
    assert_eq!(play_outcome(c, id), PlayOutcome::Done, "{id}");
}

fn enemy_hp(c: &Combat) -> u32 {
    c.enemies()[0].hp
}

#[test]
fn one_two_punch_plays_the_next_attack_twice() {
    // `OneTwoPunchPower.ModifyCardPlayCount` adds 1 for an Attack; the card is paid for once.
    let mut c = fight(&[100]);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(enemy_hp(&c), 100 - 12);
    assert_eq!(c.energy(), 9);
    // `AfterModifyingCardPlayCount` took the last stack, so the power is gone.
    assert_eq!(c.player().power(ONE_TWO_PUNCH), 0);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(enemy_hp(&c), 100 - 12 - 6);
}

#[test]
fn one_two_punch_with_two_stacks_covers_two_attacks_then_stops() {
    let mut c = fight(&[100]);
    c.apply_player_power(ONE_TWO_PUNCH, 2);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.player().power(ONE_TWO_PUNCH), 1);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.player().power(ONE_TWO_PUNCH), 0);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(enemy_hp(&c), 100 - 12 - 12 - 6);
}

#[test]
fn one_two_punch_ignores_skills_and_keeps_its_stack() {
    let mut c = fight(&[100]);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    play(&mut c, "DEFEND_IRONCLAD");
    assert_eq!(c.block(), 5);
    assert_eq!(c.player().power(ONE_TWO_PUNCH), 1);
}

#[test]
fn one_two_punch_is_removed_at_the_end_of_the_turn() {
    // `OneTwoPunchPower.AfterSideTurnEnd` removes it when its owner's side ends the turn.
    let mut c = fight(&[100]);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    c.end_turn().unwrap();
    assert_eq!(c.player().power(ONE_TWO_PUNCH), 0);
}

#[test]
fn a_replay_runs_before_and_after_card_played_each_time() {
    // Rage's `AfterCardPlayed` gives 3 block per pass; Juggling's `BeforeCardPlayed` counts a pass.
    let mut c = fight(&[100]);
    c.apply_player_power(RAGE, 3);
    c.apply_player_power(JUGGLING, 1);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.block(), 6);
    assert_eq!(c.player().power_instance(JUGGLING).unwrap().counter, 2);
    assert!(c.pile_ids(Hand).is_empty());
    // The third Attack play of the turn is cloned into the hand.
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.pile_ids(Hand), ["STRIKE_IRONCLAD"]);
}

#[test]
fn a_replayed_card_reaches_its_result_pile_once() {
    let mut c = fight(&[100]);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.pile_ids(Discard), ["STRIKE_IRONCLAD"]);
    assert!(c.pile_ids(Play).is_empty());
}

#[test]
fn a_replay_is_skipped_once_the_fight_is_won() {
    // `OnPlayWrapper` breaks out of the loop on `IsOverOrEnding`, before `BeforeCardPlayed`.
    let mut c = fight(&[6]);
    c.apply_player_power(JUGGLING, 1);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    play(&mut c, "STRIKE_IRONCLAD");
    assert_eq!(c.player().power_instance(JUGGLING).unwrap().counter, 1);
    assert_eq!(c.pile_ids(Discard), ["STRIKE_IRONCLAD"]);
}

#[test]
fn a_replayed_x_cost_card_keeps_its_x() {
    // Whirlwind spends 3 energy once, and both passes hit 3 times for 5.
    let mut c = fight(&[100]);
    c.set_energy(3);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    play(&mut c, "WHIRLWIND");
    assert_eq!(c.energy(), 0);
    assert_eq!(enemy_hp(&c), 100 - 2 * 3 * 5);
}

#[test]
fn a_replayed_headbutt_asks_twice() {
    let mut c = fight(&[100]);
    let strikes: Vec<_> = (0..3)
        .map(|_| c.make_card("STRIKE_IRONCLAD", 0).unwrap())
        .collect();
    c.replace_pile(Discard, strikes);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    assert!(matches!(
        play_outcome(&mut c, "HEADBUTT"),
        PlayOutcome::NeedsChoice(_)
    ));
    let uid = c.pile(Discard).cards()[0].uid;
    assert!(matches!(c.choose(&[uid]), Ok(PlayOutcome::NeedsChoice(_))));
    let uid = c.pile(Discard).cards()[0].uid;
    assert_eq!(c.choose(&[uid]), Ok(PlayOutcome::Done));
    assert_eq!(c.pile(Draw).len(), 2);
    assert_eq!(enemy_hp(&c), 100 - 2 * 9);
    assert_eq!(c.pile_ids(Discard), ["STRIKE_IRONCLAD", "HEADBUTT"]);
}

#[test]
fn each_replay_is_its_own_play_for_unmovable() {
    // Unmovable doubles the block of the first play of the turn that gains block; the replay is a
    // new `CardPlay`, so it is not doubled: Iron Wave gains 10 and then 5.
    let mut c = fight(&[100]);
    c.apply_player_power(UNMOVABLE, 1);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    play(&mut c, "IRON_WAVE");
    assert_eq!(c.block(), 15);
}

/// Puts the given cards (ids, upgrade 0) on the draw pile, top first.
fn stock(c: &mut Combat, ids: &[&str]) {
    let cards: Vec<_> = ids.iter().map(|id| c.make_card(id, 0).unwrap()).collect();
    c.replace_pile(Draw, cards);
}

#[test]
fn hellraiser_auto_plays_a_drawn_strike_at_a_random_enemy() {
    // `HellraiserPower.AfterCardDrawnEarly` -> `CardCmd.AutoPlay`: no energy, a target from the
    // `combat_targets` stream (`Rng.NextItem` over the living enemies).
    let mut c = fight(&[100, 100]);
    c.set_targets_rng(Rng::from_seed(7));
    let pick = Rng::from_seed(7).next_item_index(2).unwrap();
    stock(&mut c, &["STRIKE_IRONCLAD"]);
    c.apply_player_power(HELLRAISER, 1);
    assert_eq!(c.draw(1), 1);
    assert_eq!(c.energy(), 10);
    assert_eq!(c.enemies()[pick].hp, 94);
    assert_eq!(c.enemies()[1 - pick].hp, 100);
    assert!(c.pile_ids(Hand).is_empty());
    assert_eq!(c.pile_ids(Discard), ["STRIKE_IRONCLAD"]);
    assert!(c.pile_ids(Play).is_empty());
}

#[test]
fn hellraiser_leaves_other_drawn_cards_in_hand() {
    let mut c = fight(&[100]);
    stock(&mut c, &["DEFEND_IRONCLAD", "BASH"]);
    c.apply_player_power(HELLRAISER, 1);
    c.draw(2);
    assert_eq!(c.pile_ids(Hand), ["DEFEND_IRONCLAD", "BASH"]);
    assert_eq!(enemy_hp(&c), 100);
}

#[test]
fn hellraiser_fires_on_the_turn_start_hand_draw() {
    let mut c = fight(&[100]);
    stock(&mut c, &["STRIKE_IRONCLAD"; 5]);
    c.apply_player_power(HELLRAISER, 1);
    c.start_turn();
    assert_eq!(enemy_hp(&c), 100 - 5 * 6);
    assert_eq!(c.energy(), 3);
    assert!(c.pile_ids(Hand).is_empty());
    assert_eq!(c.pile(Discard).len(), 5);
}

#[test]
fn a_strike_drawn_mid_play_is_played_before_the_rest_of_the_card() {
    // Pommel Strike hits for 9 and draws a Strike, which Hellraiser plays for 6 before Pommel
    // Strike itself reaches the discard pile.
    let mut c = fight(&[100]);
    stock(&mut c, &["STRIKE_IRONCLAD"]);
    c.apply_player_power(HELLRAISER, 1);
    play(&mut c, "POMMEL_STRIKE");
    assert_eq!(enemy_hp(&c), 100 - 9 - 6);
    assert_eq!(c.pile_ids(Discard), ["STRIKE_IRONCLAD", "POMMEL_STRIKE"]);
}

#[test]
fn an_auto_played_pommel_strike_chains_into_the_next_strike() {
    let mut c = fight(&[100]);
    stock(
        &mut c,
        &["POMMEL_STRIKE", "STRIKE_IRONCLAD", "STRIKE_IRONCLAD"],
    );
    c.apply_player_power(HELLRAISER, 1);
    assert_eq!(c.draw(1), 1);
    assert_eq!(enemy_hp(&c), 100 - 9 - 6);
    assert_eq!(c.pile_ids(Draw), ["STRIKE_IRONCLAD"]);
    assert_eq!(c.pile_ids(Discard), ["STRIKE_IRONCLAD", "POMMEL_STRIKE"]);
    assert!(c.pile_ids(Hand).is_empty());
}

#[test]
fn hellraiser_and_one_two_punch_replay_the_drawn_strike() {
    let mut c = fight(&[100]);
    stock(&mut c, &["STRIKE_IRONCLAD"]);
    c.apply_player_power(HELLRAISER, 1);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    c.draw(1);
    assert_eq!(enemy_hp(&c), 100 - 12);
    assert_eq!(c.player().power(ONE_TWO_PUNCH), 0);
}

#[test]
fn no_strike_card_program_can_pause() {
    // Hellraiser plays a drawn card from inside the draw, which cannot stop to ask for a pick.
    // That is only sound while no Strike has a program that pauses.
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    for i in 0..cards.len() {
        let idx = i as CardIdx;
        if !cards.def(idx).tags.contains(&CardTag::Strike) {
            continue;
        }
        for upgrade in 0..=1 {
            let pauses = effects
                .program(idx, upgrade)
                .is_some_and(|ops| ops.iter().any(|op| op.pauses()));
            assert!(!pauses, "{} pauses", cards.def(idx).id);
        }
    }
}

/// Puts the given cards (ids, upgrade 0) in the hand, in order.
fn hand_of(c: &mut Combat, ids: &[&str]) {
    for id in ids {
        let card = c.make_card(id, 0).unwrap();
        c.add_to_hand(card);
    }
}

#[test]
fn stampede_plays_a_random_hand_attack_at_end_of_turn() {
    // `StampedePower.AfterAutoPostPlayPhaseEntered`: one pick among the hand's Attacks from the
    // `shuffle` stream, played for free; Defend is not a candidate. Strike hits for 6, Bash for 8.
    let mut c = fight(&[100]);
    hand_of(&mut c, &["DEFEND_IRONCLAD", "STRIKE_IRONCLAD", "BASH"]);
    c.apply_player_power(STAMPEDE, 1);
    let pick = c.shuffle_rng().clone().next_item_index(2).unwrap();
    assert_eq!(c.end_turn(), Ok(PlayOutcome::Done));
    assert_eq!(c.turn(), 2);
    assert_eq!(enemy_hp(&c), 100 - [6, 8][pick]);
}

#[test]
fn stampede_with_no_attack_in_hand_draws_no_random_number() {
    let mut c = fight(&[100]);
    stock(&mut c, &["STRIKE_IRONCLAD"; 5]);
    hand_of(&mut c, &["DEFEND_IRONCLAD"]);
    c.apply_player_power(STAMPEDE, 1);
    let before = c.shuffle_rng().counter();
    c.end_turn().unwrap();
    assert_eq!(c.shuffle_rng().counter(), before);
    assert_eq!(enemy_hp(&c), 100);
}

#[test]
fn two_stacks_of_stampede_pick_twice_from_what_is_left() {
    let mut c = fight(&[100]);
    hand_of(&mut c, &["STRIKE_IRONCLAD", "BASH"]);
    c.apply_player_power(STAMPEDE, 2);
    c.end_turn().unwrap();
    assert_eq!(enemy_hp(&c), 100 - 6 - 8);
}

#[test]
fn a_stampede_headbutt_pauses_end_turn_until_chosen() {
    let mut c = fight(&[100]);
    let strikes: Vec<_> = (0..2)
        .map(|_| c.make_card("STRIKE_IRONCLAD", 0).unwrap())
        .collect();
    c.replace_pile(Discard, strikes);
    hand_of(&mut c, &["HEADBUTT"]);
    c.apply_player_power(STAMPEDE, 1);
    assert!(matches!(c.end_turn(), Ok(PlayOutcome::NeedsChoice(_))));
    assert_eq!(c.turn(), 1);
    assert_eq!(
        c.end_turn(),
        Err(sts2_sim::combat::PlayError::ChoicePending)
    );
    let uid = c.pile(Discard).cards()[0].uid;
    assert_eq!(c.choose(&[uid]), Ok(PlayOutcome::Done));
    assert_eq!(c.turn(), 2);
    assert_eq!(enemy_hp(&c), 100 - 9);
}

#[test]
fn stampede_and_howl_from_beyond_both_play() {
    // The Howl in the exhaust pile still plays at the end of the turn, after the powers.
    let howl_only = {
        let mut c = fight(&[1000]);
        let howl = c.make_card("HOWL_FROM_BEYOND", 0).unwrap();
        c.replace_pile(Exhaust, vec![howl]);
        c.end_turn().unwrap();
        1000 - enemy_hp(&c)
    };
    assert!(howl_only > 0);
    let mut c = fight(&[1000]);
    let howl = c.make_card("HOWL_FROM_BEYOND", 0).unwrap();
    c.replace_pile(Exhaust, vec![howl]);
    hand_of(&mut c, &["STRIKE_IRONCLAD"]);
    c.apply_player_power(STAMPEDE, 1);
    c.end_turn().unwrap();
    assert_eq!(enemy_hp(&c), 1000 - howl_only - 6);
}

#[test]
fn one_two_punch_doubles_a_stampede_attack() {
    // The power is removed when the side ends its turn, after the post-play phase.
    let mut c = fight(&[100]);
    hand_of(&mut c, &["STRIKE_IRONCLAD"]);
    c.apply_player_power(STAMPEDE, 1);
    c.apply_player_power(ONE_TWO_PUNCH, 1);
    c.end_turn().unwrap();
    assert_eq!(enemy_hp(&c), 100 - 12);
}
