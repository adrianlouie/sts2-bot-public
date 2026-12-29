//! Behaviour tests of step 4.3d2c: the card-play counter and exhaust relics. Expected numbers are
//! read from `relics.json` and worked out by hand from the decompiled relic classes named in each
//! test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

const BARRICADE: &str = "BARRICADE_POWER";
const STRENGTH: &str = "STRENGTH_POWER";
const DEXTERITY: &str = "DEXTERITY_POWER";

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn relic_db() -> RelicDb {
    RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap()
}

/// What a relic's var is in the data, e.g. `("KUNAI", "Cards")`.
fn var(relic: &str, name: &str) -> i32 {
    relic_db().var(relic, name).unwrap() as i32
}

/// A fight of `deck` holding `relics`, against enemies of the given HP, with turn 1 begun.
fn fight_of(deck: &[(&str, u8)], relics: &[&str], enemy_hp: &[u32]) -> Combat {
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    fight_held(deck, held, enemy_hp)
}

/// [`fight_of`] with relics that carry state from earlier fights.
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

/// Replaces the hand with these cards, in order.
fn set_hand(c: &mut Combat, ids: &[&str]) {
    let cards = ids.iter().map(|id| c.make_card(id, 0).unwrap()).collect();
    c.replace_pile(PileKind::Hand, cards);
}

/// A hand of `n` copies of a card, with energy for all of them.
fn hand_of(c: &mut Combat, id: &str, n: usize) {
    set_hand(c, &vec![id; n]);
    c.set_energy(99);
}

/// Plays the card at the top of the hand once, aimed at the first enemy if it takes a target.
fn play_top(c: &mut Combat) {
    let aimed = matches!(c.pile_ids(PileKind::Hand)[0], "STRIKE_IRONCLAD" | "BASH");
    c.play(0, aimed.then_some(0)).unwrap();
}

/// Plays the card at the top of the hand `n` times.
fn play_first(c: &mut Combat, n: usize) {
    for _ in 0..n {
        play_top(c);
    }
}

const STRIKES: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];
const DEFENDS: [(&str, u8); 10] = [("DEFEND_IRONCLAD", 0); 10];

#[test]
fn kunai_gives_dexterity_on_every_third_attack_of_a_turn() {
    // `Kunai.AfterCardPlayed`: `AttacksPlayedThisTurn % Cards == 0`.
    let mut c = fight_of(&STRIKES, &["KUNAI"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 2);
    assert_eq!(c.player().power(DEXTERITY), 0);
    play_first(&mut c, 1);
    assert_eq!(c.player().power(DEXTERITY), var("KUNAI", "DexterityPower"));
}

#[test]
fn kunai_forgets_the_attacks_of_the_last_turn() {
    // `Kunai.BeforeSideTurnStart` resets the count: 2 + 2 attacks over two turns give nothing.
    let mut c = fight_of(&STRIKES, &["KUNAI"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 2);
    c.end_turn().unwrap();
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 2);
    assert_eq!(c.player().power(DEXTERITY), 0);
}

#[test]
fn kunai_ignores_skills() {
    let mut c = fight_of(&DEFENDS, &["KUNAI"], &[1000]);
    hand_of(&mut c, "DEFEND_IRONCLAD", 5);
    play_first(&mut c, 5);
    assert_eq!(c.player().power(DEXTERITY), 0);
}

#[test]
fn shuriken_gives_strength_on_every_third_attack_of_a_turn() {
    let mut c = fight_of(&STRIKES, &["SHURIKEN"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 6);
    play_first(&mut c, 3);
    assert_eq!(c.player().power(STRENGTH), var("SHURIKEN", "StrengthPower"));
    play_first(&mut c, 3);
    assert_eq!(
        c.player().power(STRENGTH),
        2 * var("SHURIKEN", "StrengthPower")
    );
}

#[test]
fn ornamental_fan_gives_unpowered_block_on_every_third_attack() {
    // `OrnamentalFan.AfterCardPlayed`: `BlockVar(4, Unpowered)`, so Dexterity adds nothing.
    let mut c = fight_of(&STRIKES, &["ORNAMENTAL_FAN"], &[1000]);
    c.apply_player_power(DEXTERITY, 3);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 2);
    assert_eq!(c.block(), 0);
    play_first(&mut c, 1);
    assert_eq!(c.block() as i32, var("ORNAMENTAL_FAN", "Block"));
}

#[test]
fn kusarigama_hurts_a_random_enemy_on_every_third_attack() {
    // `Kusarigama.AfterCardPlayed`: `Damage` unpowered to one `HittableEnemies` pick.
    let damage = var("KUSARIGAMA", "Damage") as u32;
    let mut c = fight_of(&STRIKES, &["KUSARIGAMA"], &[1000, 1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 3);
    play_first(&mut c, 3);
    let lost: u32 = c.enemies().iter().map(|e| 1000 - e.hp).sum();
    assert_eq!(lost, 3 * 6 + damage);
}

#[test]
fn kusarigama_never_picks_a_dead_enemy() {
    let damage = var("KUSARIGAMA", "Damage") as u32;
    let mut c = fight_of(&STRIKES, &["KUSARIGAMA"], &[1000, 1000]);
    c.enemies_mut()[1].hp = 0;
    hand_of(&mut c, "STRIKE_IRONCLAD", 3);
    play_first(&mut c, 3);
    assert_eq!(c.enemies()[0].hp, 1000 - 3 * 6 - damage);
    assert_eq!(c.enemies()[1].hp, 0);
}

#[test]
fn kusarigama_drops_its_count_when_the_turn_ends() {
    let mut c = fight_of(&STRIKES, &["KUSARIGAMA"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 2);
    c.end_turn().unwrap();
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 2);
    assert_eq!(c.enemies()[0].hp, 1000 - 4 * 6);
}

#[test]
fn letter_opener_hurts_every_enemy_on_every_third_skill() {
    // `LetterOpener.AfterCardPlayed`: `Damage` unpowered to all `HittableEnemies`.
    let damage = var("LETTER_OPENER", "Damage") as u32;
    let mut c = fight_of(&DEFENDS, &["LETTER_OPENER"], &[1000, 1000]);
    hand_of(&mut c, "DEFEND_IRONCLAD", 5);
    play_first(&mut c, 2);
    assert_eq!(c.enemies()[0].hp, 1000);
    play_first(&mut c, 1);
    assert_eq!(c.enemies()[0].hp, 1000 - damage);
    assert_eq!(c.enemies()[1].hp, 1000 - damage);
}

#[test]
fn letter_opener_counts_skills_of_one_turn_only() {
    let mut c = fight_of(&DEFENDS, &["LETTER_OPENER"], &[1000]);
    hand_of(&mut c, "DEFEND_IRONCLAD", 5);
    play_first(&mut c, 2);
    c.end_turn().unwrap();
    hand_of(&mut c, "DEFEND_IRONCLAD", 5);
    play_first(&mut c, 2);
    assert_eq!(c.enemies()[0].hp, 1000);
}

#[test]
fn nunchaku_gives_energy_on_every_tenth_attack_across_fights() {
    // `Nunchaku.AttacksPlayed` is a saved property: the run's count starts this fight at 9.
    let mut nunchaku = RelicInstance::new("NUNCHAKU");
    nunchaku.counter = 9;
    let mut c = fight_held(&STRIKES, vec![nunchaku], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    c.set_energy(10);
    play_first(&mut c, 1);
    assert_eq!(c.energy() as i32, 10 - 1 + var("NUNCHAKU", "Energy"));
    assert_eq!(c.relics()[0].counter, 0);
}

#[test]
fn nunchaku_counts_up_without_paying_before_the_tenth() {
    let mut c = fight_of(&STRIKES, &["NUNCHAKU"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    c.set_energy(10);
    play_first(&mut c, 5);
    assert_eq!(c.energy(), 5);
    assert_eq!(c.relics()[0].counter, 5);
}

#[test]
fn tuning_fork_gives_unpowered_block_on_every_tenth_skill() {
    // `TuningFork.AfterCardPlayed`: `SkillsPlayed >= Cards`, then `SkillsPlayed -= Cards`.
    let mut fork = RelicInstance::new("TUNING_FORK");
    fork.counter = 9;
    let mut c = fight_held(&DEFENDS, vec![fork], &[1000]);
    hand_of(&mut c, "DEFEND_IRONCLAD", 5);
    play_first(&mut c, 1);
    assert_eq!(c.block() as i32, 5 + var("TUNING_FORK", "Block"));
    assert_eq!(c.relics()[0].counter, 0);
}

#[test]
fn tuning_fork_keeps_its_count_between_turns() {
    let mut c = fight_of(&DEFENDS, &["TUNING_FORK"], &[1000]);
    hand_of(&mut c, "DEFEND_IRONCLAD", 5);
    play_first(&mut c, 4);
    c.end_turn().unwrap();
    assert_eq!(c.relics()[0].counter, 4);
}

#[test]
fn game_piece_draws_when_a_power_is_played() {
    let mut c = fight_of(&STRIKES, &["GAME_PIECE"], &[1000]);
    set_hand(&mut c, &["INFLAME"]);
    c.play(0, None).unwrap();
    assert_eq!(
        c.pile(PileKind::Hand).len() as i32,
        var("GAME_PIECE", "Cards")
    );
}

#[test]
fn game_piece_ignores_attacks() {
    let mut c = fight_of(&STRIKES, &["GAME_PIECE"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_first(&mut c, 1);
    assert_eq!(c.pile(PileKind::Hand).len(), 0);
}

#[test]
fn permafrost_gives_block_for_the_first_power_of_the_fight_only() {
    let mut c = fight_of(&STRIKES, &["PERMAFROST"], &[1000]);
    set_hand(&mut c, &["INFLAME", "INFLAME"]);
    c.set_energy(99);
    c.play(0, None).unwrap();
    assert_eq!(c.block() as i32, var("PERMAFROST", "Block"));
    c.play(0, None).unwrap();
    assert_eq!(c.block() as i32, var("PERMAFROST", "Block"));
}

#[test]
fn rainbow_ring_needs_an_attack_a_skill_and_a_power_in_one_turn() {
    let mut c = fight_of(&STRIKES, &["RAINBOW_RING"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD", "DEFEND_IRONCLAD", "INFLAME"]);
    c.set_energy(99);
    play_first(&mut c, 2);
    assert_eq!(c.player().power(DEXTERITY), 0);
    play_first(&mut c, 1);
    assert_eq!(
        c.player().power(DEXTERITY),
        var("RAINBOW_RING", "DexterityPower")
    );
}

#[test]
fn rainbow_ring_activates_once_per_turn_and_again_the_next() {
    let mut c = fight_of(&STRIKES, &["RAINBOW_RING"], &[1000]);
    let round = ["STRIKE_IRONCLAD", "DEFEND_IRONCLAD", "INFLAME"];
    set_hand(&mut c, &[round, round].concat());
    c.set_energy(99);
    play_first(&mut c, 6);
    assert_eq!(c.player().power(DEXTERITY), 1);
    c.end_turn().unwrap();
    set_hand(&mut c, &round);
    c.set_energy(99);
    play_first(&mut c, 3);
    assert_eq!(c.player().power(DEXTERITY), 2);
}

#[test]
fn ripple_basin_gives_block_when_no_attack_was_played_this_turn() {
    // `RippleBasin.BeforeSideTurnEnd`. Barricade keeps the block into the next turn.
    let mut c = fight_of(&DEFENDS, &["RIPPLE_BASIN"], &[1000]);
    c.apply_player_power(BARRICADE, 1);
    c.end_turn().unwrap();
    assert_eq!(c.block() as i32, var("RIPPLE_BASIN", "Block"));
}

#[test]
fn ripple_basin_gives_nothing_after_an_attack() {
    let mut c = fight_of(&STRIKES, &["RIPPLE_BASIN"], &[1000]);
    c.apply_player_power(BARRICADE, 1);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 1);
    c.end_turn().unwrap();
    assert_eq!(c.block(), 0);
}

#[test]
fn intimidating_helmet_gives_block_for_a_card_that_costs_two_or_more() {
    // `IntimidatingHelmet.BeforeCardPlayed`: `EnergyValue >= Energy`.
    let mut c = fight_of(&STRIKES, &["INTIMIDATING_HELMET"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD", "BASH"]);
    c.set_energy(99);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.block(), 0);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.block() as i32, var("INTIMIDATING_HELMET", "Block"));
}

#[test]
fn art_of_war_gives_energy_after_a_turn_with_no_attack() {
    // `ArtOfWar.AfterEnergyReset`: from turn 2, when the last turn had no Attack.
    let mut c = fight_of(&DEFENDS, &["ART_OF_WAR"], &[1000]);
    assert_eq!(c.energy(), 3);
    c.end_turn().unwrap();
    assert_eq!(c.energy() as i32, 3 + var("ART_OF_WAR", "Energy"));
}

#[test]
fn art_of_war_gives_nothing_after_a_turn_with_an_attack() {
    let mut c = fight_of(&STRIKES, &["ART_OF_WAR"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 1);
    c.end_turn().unwrap();
    assert_eq!(c.energy(), 3);
}

#[test]
fn art_of_war_looks_only_at_the_last_turn() {
    // An Attack on turn 1 blocks turn 2's energy, an empty turn 2 pays on turn 3.
    let mut c = fight_of(&STRIKES, &["ART_OF_WAR"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 1);
    c.end_turn().unwrap();
    assert_eq!(c.energy(), 3);
    c.end_turn().unwrap();
    assert_eq!(c.energy() as i32, 3 + var("ART_OF_WAR", "Energy"));
}

#[test]
fn pocketwatch_draws_more_after_a_quiet_turn() {
    // `Pocketwatch.ModifyHandDraw`: after turn 1, `Cards` more when the last turn had at most
    // `CardThreshold` plays; turn 1 itself is never changed.
    let mut c = fight_of(&STRIKES, &["POCKETWATCH"], &[1000]);
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, var("POCKETWATCH", "CardThreshold") as usize);
    c.end_turn().unwrap();
    assert_eq!(
        c.pile(PileKind::Hand).len() as i32,
        5 + var("POCKETWATCH", "Cards")
    );
}

#[test]
fn pocketwatch_draws_no_extra_after_a_busy_turn() {
    let mut c = fight_of(&STRIKES, &["POCKETWATCH"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, var("POCKETWATCH", "CardThreshold") as usize + 1);
    c.end_turn().unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
}

#[test]
fn mummified_hand_makes_one_card_free_after_a_power() {
    let mut c = fight_of(&STRIKES, &["MUMMIFIED_HAND"], &[1000]);
    set_hand(&mut c, &["INFLAME", "BASH", "BASH", "BASH"]);
    c.set_energy(99);
    c.play(0, None).unwrap();
    let free = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .filter(|card| c.cost(card) == sts2_sim::card::Cost::Energy(0))
        .count();
    assert_eq!(free, 1);
}

#[test]
fn mummified_hand_wears_off_when_the_turn_ends() {
    let mut c = fight_of(&STRIKES, &["MUMMIFIED_HAND"], &[1000]);
    set_hand(&mut c, &["INFLAME", "BASH"]);
    c.set_energy(99);
    c.play(0, None).unwrap();
    c.end_turn().unwrap();
    let all: Vec<_> = [PileKind::Hand, PileKind::Discard, PileKind::Draw]
        .into_iter()
        .flat_map(|k| c.pile(k).cards().to_vec())
        .collect();
    let bash = all
        .iter()
        .find(|card| c.db().def(card.def).id == "BASH")
        .unwrap();
    assert_eq!(c.cost(bash), sts2_sim::card::Cost::Energy(2));
}

#[test]
fn mummified_hand_does_nothing_with_an_empty_hand_and_ignores_attacks() {
    let mut c = fight_of(&STRIKES, &["MUMMIFIED_HAND"], &[1000]);
    set_hand(&mut c, &["INFLAME"]);
    c.set_energy(99);
    c.play(0, None).unwrap();
    assert!(c.pile(PileKind::Hand).is_empty());
    set_hand(&mut c, &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]);
    c.play(0, Some(0)).unwrap();
    let left = c.pile(PileKind::Hand).cards()[0];
    assert_eq!(c.cost(&left), sts2_sim::card::Cost::Energy(1));
}

#[test]
fn burning_sticks_copies_the_first_skill_exhausted_in_a_fight() {
    // `BurningSticks.AfterCardExhausted`: only the first Skill, one copy into the hand.
    let mut c = fight_of(&DEFENDS, &["BURNING_STICKS"], &[1000]);
    set_hand(
        &mut c,
        &["DEFEND_IRONCLAD", "DEFEND_IRONCLAD", "DEFEND_IRONCLAD"],
    );
    c.exhaust(0).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 3);
    c.exhaust(0).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 2);
    assert_eq!(c.pile(PileKind::Exhaust).len(), 2);
}

#[test]
fn burning_sticks_ignores_an_exhausted_attack() {
    let mut c = fight_of(&STRIKES, &["BURNING_STICKS"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD", "DEFEND_IRONCLAD"]);
    c.exhaust(0).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 1);
    // The relic is still unspent: the Skill is copied.
    c.exhaust(0).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 1);
}

#[test]
fn burning_sticks_sends_the_copy_to_the_discard_pile_when_the_hand_is_full() {
    let mut c = fight_of(&DEFENDS, &["BURNING_STICKS"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD"; 10]);
    c.exhaust(0).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 10);
}

#[test]
fn joss_paper_draws_when_the_count_reaches_the_threshold() {
    // `JossPaper.DrawIfThresholdMet`: `count / ExhaustAmount` cards, the rest is kept.
    let mut joss = RelicInstance::new("JOSS_PAPER");
    joss.counter = var("JOSS_PAPER", "ExhaustAmount") - 1;
    let mut c = fight_held(&STRIKES, vec![joss], &[1000]);
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
    c.exhaust(0).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
    assert_eq!(c.relics()[0].counter, 0);
}

#[test]
fn joss_paper_only_counts_below_the_threshold() {
    let mut c = fight_of(&STRIKES, &["JOSS_PAPER"], &[1000]);
    c.exhaust(0).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 4);
    assert_eq!(c.relics()[0].counter, 1);
}

#[test]
fn joss_paper_counts_an_ethereal_exhaust_after_the_hand_is_flushed() {
    // `JossPaper.AfterSideTurnEnd`: the card it draws is not flushed, so the next turn has one more.
    let mut joss = RelicInstance::new("JOSS_PAPER");
    joss.counter = var("JOSS_PAPER", "ExhaustAmount") - 1;
    let deck = [("STRIKE_IRONCLAD", 0); 20];
    let mut c = fight_held(&deck, vec![joss], &[1000]);
    set_hand(&mut c, &["DAZED"]);
    c.end_turn().unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 1);
    assert_eq!(c.relics()[0].counter, 0);
    assert_eq!(c.pile(PileKind::Hand).len(), 6);
}

#[test]
fn ghost_seed_makes_every_basic_strike_and_defend_ethereal() {
    // `GhostSeed.AfterRoomEntered`: the deck's Strikes exhaust at the end of the turn.
    let mut c = fight_of(&STRIKES, &["GHOST_SEED"], &[1000]);
    assert_eq!(c.pile(PileKind::Exhaust).len(), 0);
    c.end_turn().unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 5);
}

#[test]
fn ghost_seed_leaves_other_cards_alone() {
    let mut c = fight_of(&STRIKES, &["GHOST_SEED"], &[1000]);
    set_hand(&mut c, &["BASH"]);
    c.end_turn().unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 0);
}

#[test]
fn ghost_seed_touches_a_strike_that_joins_the_fight_later() {
    // `GhostSeed.AfterCardEnteredCombat`.
    let mut c = fight_of(&STRIKES, &["GHOST_SEED"], &[1000]);
    set_hand(&mut c, &[]);
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(strike);
    c.end_turn().unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 1);
}

#[test]
fn without_ghost_seed_the_strikes_are_discarded() {
    let mut c = fight_of(&STRIKES, &[], &[1000]);
    c.end_turn().unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 0);
}

#[test]
fn pen_nib_doubles_the_tenth_attack_only() {
    // `PenNib`: the Attack that brings the count to 10 deals double, the next is plain.
    let mut nib = RelicInstance::new("PEN_NIB");
    nib.counter = 9;
    let mut c = fight_held(&STRIKES, vec![nib], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 1);
    assert_eq!(c.enemies()[0].hp, 1000 - 12);
    assert_eq!(c.relics()[0].counter, 0);
    play_first(&mut c, 1);
    assert_eq!(c.enemies()[0].hp, 1000 - 12 - 6);
}

#[test]
fn pen_nib_doubles_after_strength_and_vulnerable() {
    // The doubling is multiplicative: (6 + Strength 3) * Vulnerable 1.5 * 2, truncated.
    let mut nib = RelicInstance::new("PEN_NIB");
    nib.counter = 9;
    let mut c = fight_held(&STRIKES, vec![nib], &[1000]);
    c.apply_player_power(STRENGTH, 3);
    c.apply_enemy_power(0, "VULNERABLE_POWER", 2);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 1);
    assert_eq!(c.enemies()[0].hp, 1000 - 27);
}

#[test]
fn pen_nib_counts_attacks_not_skills() {
    let mut nib = RelicInstance::new("PEN_NIB");
    nib.counter = 9;
    let mut c = fight_held(&DEFENDS, vec![nib], &[1000]);
    hand_of(&mut c, "DEFEND_IRONCLAD", 3);
    play_first(&mut c, 3);
    assert_eq!(c.relics()[0].counter, 9);
}

#[test]
fn pen_nib_counts_across_fights_up_to_the_tenth_attack() {
    let mut c = fight_of(&STRIKES, &["PEN_NIB"], &[1000]);
    hand_of(&mut c, "STRIKE_IRONCLAD", 5);
    play_first(&mut c, 5);
    assert_eq!(c.relics()[0].counter, 5);
    assert_eq!(c.enemies()[0].hp, 1000 - 30);
}

const VULNERABLE: &str = "VULNERABLE_POWER";
const MANGLE: &str = "MANGLE_POWER";

#[test]
fn unsettling_lamp_doubles_the_debuffs_of_the_first_card_that_gives_one() {
    // `UnsettlingLamp.ModifyPowerAmountGivenMultiplicative`: Bash's 2 Vulnerable become 4.
    let mut c = fight_of(&STRIKES, &["UNSETTLING_LAMP"], &[1000]);
    set_hand(&mut c, &["BASH"]);
    c.set_energy(99);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].power(VULNERABLE), 4);
}

#[test]
fn unsettling_lamp_is_spent_once_its_card_is_played_out() {
    // `UnsettlingLamp.AfterCardPlayed`: the second Bash gives its plain 2.
    let mut c = fight_of(&STRIKES, &["UNSETTLING_LAMP"], &[1000]);
    set_hand(&mut c, &["BASH", "BASH"]);
    c.set_energy(99);
    play_first(&mut c, 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 4 + 2);
}

#[test]
fn unsettling_lamp_waits_for_a_card_that_gives_a_debuff() {
    let mut c = fight_of(&STRIKES, &["UNSETTLING_LAMP"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD", "BASH"]);
    c.set_energy(99);
    play_first(&mut c, 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 4);
}

#[test]
fn unsettling_lamp_leaves_a_debuff_no_card_gave_alone() {
    let mut c = fight_of(&STRIKES, &["UNSETTLING_LAMP"], &[1000]);
    c.apply_enemy_power(0, VULNERABLE, 2);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 2);
}

#[test]
fn unsettling_lamp_doubles_a_temporary_strength_loss_once() {
    // Mangle's 10 becomes 20, and the Strength it takes away is 20, not 40: the lamp skips the
    // Strength of a power it has doubled (`HasDoubledTemporaryPowerSource`).
    let mut c = fight_of(&STRIKES, &["UNSETTLING_LAMP"], &[1000]);
    set_hand(&mut c, &["MANGLE"]);
    c.set_energy(99);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].power(MANGLE), 20);
    assert_eq!(c.enemies()[0].power(STRENGTH), -20);
}

#[test]
fn mangle_takes_its_plain_strength_without_the_lamp() {
    let mut c = fight_of(&STRIKES, &[], &[1000]);
    set_hand(&mut c, &["MANGLE"]);
    c.set_energy(99);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.enemies()[0].power(STRENGTH), -10);
}
