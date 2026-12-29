//! Behaviour tests of step 4.3d3e: the turn structure relics, Pael's Eye (an extra player turn) and
//! Whispering Earring (Vakuu plays the first turn). Expected numbers are worked out by hand from
//! the decompiled classes named in each test (`MegaCrit.Sts2.Core.Models.Relics`,
//! `CombatManager`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState, Side};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn relic_db() -> RelicDb {
    RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap()
}

/// What a relic's var is in the data, e.g. `("IRON_CLUB", "Cards")`.
fn var(relic: &str, name: &str) -> i32 {
    relic_db().var(relic, name).unwrap() as i32
}

/// A fight of thirty Strikes against enemies of the given HP, holding `relics`, with turn 1 begun.
fn fight_of(relics: &[&str], enemy_hp: &[u32]) -> Combat {
    fight_held(
        &[("STRIKE_IRONCLAD", 0); 30],
        relics.iter().map(|id| RelicInstance::new(id)).collect(),
        enemy_hp,
    )
}

/// [`fight_of`] with a chosen deck and relics that carry state from earlier fights.
fn fight_held(deck: &[(&str, u8)], held: Vec<RelicInstance>, enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(deck);
    setup.player_hp = 80;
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

/// Replaces the hand with these cards, in order, and gives plenty of energy.
fn set_hand(c: &mut Combat, ids: &[&str]) {
    let cards = ids.iter().map(|id| c.make_card(id, 0).unwrap()).collect();
    c.replace_pile(PileKind::Hand, cards);
    c.set_energy(99);
}

/// A fight with `deck` and `relics` whose turn 1 has not begun, so a test can fix the draw pile
/// first. Drawing takes from the top, and the hand fills in draw order.
fn fight_unstarted(deck: &[(&str, u8)], relics: &[&str], enemy_hp: &[u32]) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(deck);
    setup.enemies = enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect();
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held)
        .unwrap()
}

/// Puts these cards on the draw pile, first on top, and begins turn 1.
fn start_with_draw(c: &mut Combat, ids: &[&str]) {
    let cards = ids.iter().map(|id| c.make_card(id, 0).unwrap()).collect();
    c.replace_pile(PileKind::Draw, cards);
    c.start_turn();
}

fn hand(c: &Combat) -> usize {
    c.pile(PileKind::Hand).len()
}

// ---- Pael's Eye (`PaelsEye.cs`, `CombatManager.SwitchFromPlayerToEnemySide`) ----

#[test]
fn paels_eye_exhausts_the_hand_and_takes_an_extra_turn_when_nothing_was_played() {
    let mut c = fight_of(&["PAELS_EYE"], &[1000]);
    assert_eq!((c.turn(), c.round()), (1, 1));
    c.end_turn().unwrap();
    // The turn number moves, the round does not, and the player is back on the player side.
    assert_eq!((c.turn(), c.round()), (2, 1));
    assert_eq!(c.side(), Side::Player);
    assert_eq!(c.pile(PileKind::Exhaust).len(), 5);
    assert_eq!(hand(&c), 5);
}

#[test]
fn paels_eye_does_nothing_after_a_card_is_played() {
    let mut c = fight_of(&["PAELS_EYE"], &[1000]);
    c.play(0, Some(0)).unwrap();
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (2, 2));
    assert_eq!(c.pile(PileKind::Exhaust).len(), 0);
}

#[test]
fn paels_eye_works_once_per_fight() {
    let mut c = fight_of(&["PAELS_EYE"], &[1000]);
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (2, 1));
    // The extra turn also ends without a card, but the relic is used up: the enemy side runs.
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (3, 2));
    assert_eq!(c.pile(PileKind::Exhaust).len(), 5);
}

#[test]
fn the_extra_turn_skips_the_enemy_side() {
    let mut c = fight_of(&["PAELS_EYE"], &[1000]);
    c.enemies_mut()[0].block = 7;
    c.gain_block(9);
    c.end_turn().unwrap();
    // No enemy turn: its block is kept; the player's block is cleared at the new turn's start.
    assert_eq!(c.enemies()[0].block, 7);
    assert_eq!(c.block(), 0);
}

#[test]
fn a_card_exhausted_in_the_turn_before_an_extra_turn_is_not_exhausted_this_turn() {
    // `CombatHistoryEntry.HappenedThisTurn` compares the player's turn number too, and the round
    // stays put in an extra turn. Pael's Eye exhausts the hand at turn 1's end; Evil Eye played in
    // turn 2 must then gain its Block once (Evil Eye doubles it only after an exhaust this turn).
    let mut fresh = fight_of(&[], &[1000]);
    set_hand(&mut fresh, &["EVIL_EYE"]);
    fresh.play(0, None).unwrap();
    let once = fresh.block();
    assert!(once > 0);
    let mut c = fight_of(&["PAELS_EYE"], &[1000]);
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (2, 1));
    set_hand(&mut c, &["EVIL_EYE"]);
    c.play(0, None).unwrap();
    assert_eq!(c.block(), once);
}

#[test]
fn paels_eye_exhaust_triggers_exhaust_hooks() {
    // Charon's Ashes hurts every enemy per exhausted card (`CharonsAshes.AfterCardExhausted`).
    let mut c = fight_of(&["PAELS_EYE", "CHARONS_ASHES"], &[1000]);
    let per_card = var("CHARONS_ASHES", "Damage");
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 1000 - 5 * per_card as u32);
}

#[test]
fn paels_eye_ignores_auto_plays() {
    // Only a hand play counts (`!IsAutoPlay`): Stampede's auto-played Strike leaves the relic armed.
    let mut c = fight_of(&["PAELS_EYE"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    c.apply_player_power("STAMPEDE_POWER", 1);
    c.end_turn().unwrap();
    assert!(c.enemies()[0].hp < 1000, "Stampede played the Strike");
    assert_eq!((c.turn(), c.round()), (2, 1));
}

// ---- Whispering Earring (`WhisperingEarring.cs`, `VakuuCardSelector.cs`) ----

#[test]
fn whispering_earring_adds_one_max_energy() {
    // `ModifyMaxEnergy` adds the relic's Energy var (1) on top of the Ironclad's 3.
    let c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING"],
        &[1000],
    );
    assert_eq!(
        c.max_energy(),
        3 + var("WHISPERING_EARRING", "Energy") as u32
    );
}

#[test]
fn whispering_earring_plays_the_first_turn() {
    // Energy 4: Bash (2, 8 damage and Vulnerable), Defend (1, 5 block), Strike (1, 6 x 1.5 = 9)
    // at the first enemy; the second Strike no longer fits, so the loop ends.
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING"],
        &[1000, 1000],
    );
    start_with_draw(
        &mut c,
        &[
            "BASH",
            "DEFEND_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
        ],
    );
    assert_eq!(
        c.pile_ids(PileKind::Discard),
        ["BASH", "DEFEND_IRONCLAD", "STRIKE_IRONCLAD"]
    );
    assert_eq!(hand(&c), 2);
    assert_eq!(c.energy(), 0);
    assert_eq!(c.block(), 5);
    assert_eq!(c.enemies()[0].hp, 1000 - 8 - 9);
    assert_eq!(c.enemies()[1].hp, 1000);
    assert_eq!(c.side(), Side::Player);
    assert!(c.pending_choice().is_none());
}

#[test]
fn whispering_earring_skips_an_unplayable_card() {
    // `hand.FirstOrDefault(c => c.CanPlay())`: the Wound comes first but cannot be played.
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING"],
        &[1000],
    );
    start_with_draw(
        &mut c,
        &[
            "WOUND",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
        ],
    );
    assert_eq!(c.pile_ids(PileKind::Discard), ["STRIKE_IRONCLAD"; 4]);
    assert_eq!(c.pile_ids(PileKind::Hand), ["WOUND"]);
}

#[test]
fn whispering_earring_skips_a_card_it_cannot_afford() {
    // After three Strikes 1 energy is left: Bash (2) is passed over for the last Strike.
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING"],
        &[1000],
    );
    start_with_draw(
        &mut c,
        &[
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "BASH",
            "STRIKE_IRONCLAD",
        ],
    );
    assert_eq!(c.pile_ids(PileKind::Discard), ["STRIKE_IRONCLAD"; 4]);
    assert_eq!(c.pile_ids(PileKind::Hand), ["BASH"]);
    assert_eq!(c.energy(), 0);
}

#[test]
fn whispering_earring_stops_at_13_plays() {
    // Four Bloodlettings give 8 energy for free (12 with the 4 of the turn); then Burning Pact
    // keeps the hand stocked, so energy would allow 16 plays but the loop stops at 13.
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING"],
        &[1000],
    );
    let mut order = vec!["BLOODLETTING"; 4];
    order.extend(["BURNING_PACT"; 26]);
    start_with_draw(&mut c, &order);
    // 4 Bloodlettings and then 9 Burning Pacts, each drawing 2 of the 25 cards left after the hand.
    assert_eq!(c.pile(PileKind::Draw).len(), 25 - 2 * 9);
    assert!(c.energy() > 0, "the cap, not the energy, ended the loop");
}

#[test]
fn whispering_earring_stops_when_the_fight_is_won() {
    let mut c = fight_unstarted(&[("STRIKE_IRONCLAD", 0); 30], &["WHISPERING_EARRING"], &[6]);
    start_with_draw(&mut c, &["STRIKE_IRONCLAD"; 5]);
    assert_eq!(c.state(), FightState::Won);
    assert_eq!(hand(&c), 4);
    assert_eq!(c.energy(), 3);
}

#[test]
fn whispering_earring_answers_choices_with_the_first_option() {
    // Burning Pact asks which hand card to exhaust; `VakuuCardSelector` takes the first option.
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING"],
        &[1000],
    );
    start_with_draw(
        &mut c,
        &[
            "BURNING_PACT",
            "DEFEND_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
        ],
    );
    assert!(c.pending_choice().is_none());
    assert_eq!(c.pile_ids(PileKind::Exhaust), ["DEFEND_IRONCLAD"]);
}

#[test]
fn whispering_earring_x_cost_spends_all_the_energy_as_x() {
    // `SpendResources` captures the energy spent as X: Whirlwind hits 4 times for 5.
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING"],
        &[1000],
    );
    start_with_draw(
        &mut c,
        &[
            "WHIRLWIND",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
        ],
    );
    assert_eq!(c.enemies()[0].hp, 1000 - 4 * 5);
    assert_eq!(c.energy(), 0);
    assert_eq!(hand(&c), 4);
}

#[test]
fn whispering_earring_acts_on_the_first_turn_only() {
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING"],
        &[1000],
    );
    c.start_turn();
    let hp = c.enemies()[0].hp;
    assert_eq!(hp, 1000 - 4 * 6);
    c.end_turn().unwrap();
    assert_eq!(c.turn(), 2);
    assert_eq!(c.enemies()[0].hp, hp);
    assert_eq!(hand(&c), 5);
    assert_eq!(c.energy(), 4);
}

#[test]
fn history_course_replays_a_card_vakuu_played() {
    // Vakuu's plays are finished Attack plays in the history, so History Course copies the last
    // one at turn 2's start: 4 Strikes on turn 1, a fifth (the dupe) on turn 2.
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING", "HISTORY_COURSE"],
        &[1000],
    );
    c.start_turn();
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 1000 - 5 * 6);
}

#[test]
fn paels_eye_never_fires_on_turn_one_with_whispering_earring() {
    // `PaelsEye.AnyCardsPlayedThisTurn`: on turn 1 with the Earring held, Vakuu counts as playing.
    let mut c = fight_unstarted(
        &[("STRIKE_IRONCLAD", 0); 30],
        &["WHISPERING_EARRING", "PAELS_EYE"],
        &[1000],
    );
    c.start_turn();
    c.end_turn().unwrap();
    assert_eq!((c.turn(), c.round()), (2, 2));
}
