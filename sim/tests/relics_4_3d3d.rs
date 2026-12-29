//! Behaviour tests of step 4.3d3d: the card play, damage and turn structure relics. Expected
//! numbers are read from `relics.json` and worked out by hand from the decompiled relic classes
//! named in each test (`MegaCrit.Sts2.Core.Models.Relics`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup};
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

/// Plays the card at the top of the hand once, aimed at the first enemy if it takes a target.
fn play_top(c: &mut Combat) {
    let aimed = matches!(
        c.pile_ids(PileKind::Hand)[0],
        "STRIKE_IRONCLAD" | "BASH" | "HEADBUTT"
    );
    c.play(0, aimed.then_some(0)).unwrap();
}

fn hand(c: &Combat) -> usize {
    c.pile(PileKind::Hand).len()
}

#[test]
fn daughter_of_the_wind_gives_block_for_an_attack_only() {
    // `DaughterOfTheWind.AfterCardPlayed`: an Attack gives `Block`, unpowered.
    let mut c = fight_of(&["DAUGHTER_OF_THE_WIND"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD", "STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.block(), 5, "a Skill gives only its own block");
    play_top(&mut c);
    assert_eq!(c.block() as i32, 5 + var("DAUGHTER_OF_THE_WIND", "Block"));
}

#[test]
fn lost_wisp_hurts_every_enemy_when_a_power_is_played() {
    // `LostWisp.AfterCardPlayed`: a Power deals `Damage`, unpowered, to every hittable enemy.
    let mut c = fight_of(&["LOST_WISP"], &[1000, 1000]);
    c.enemies_mut()[1].hp = 0;
    set_hand(&mut c, &["STRIKE_IRONCLAD", "INFLAME"]);
    play_top(&mut c);
    let after_strike = c.enemies()[0].hp;
    play_top(&mut c);
    let damage = var("LOST_WISP", "Damage") as u32;
    assert_eq!(c.enemies()[0].hp, after_strike - damage);
    assert_eq!(c.enemies()[1].hp, 0, "a dead enemy is left alone");
}

#[test]
fn lost_wisp_ignores_attacks() {
    let mut c = fight_of(&["LOST_WISP"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - 6);
}

#[test]
fn iron_club_draws_on_every_fourth_card_played() {
    // `IronClub.AfterCardPlayed`: `CardsPlayed % Cards == 0` draws one.
    let cards = var("IRON_CLUB", "Cards") as usize;
    let mut c = fight_of(&["IRON_CLUB"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD"; 8]);
    for played in 1..=cards {
        play_top(&mut c);
        let drew = usize::from(played == cards);
        assert_eq!(hand(&c), 8 - played + drew, "after {played} plays");
    }
}

#[test]
fn iron_club_counter_carries_into_the_next_fight() {
    // `[SavedProperty] CardsPlayed`: the run's relic keeps its count between fights.
    let cards = var("IRON_CLUB", "Cards");
    let mut club = RelicInstance::new("IRON_CLUB");
    club.counter = cards - 1;
    let mut c = fight_held(&[("DEFEND_IRONCLAD", 0); 30], vec![club], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD"; 3]);
    play_top(&mut c);
    assert_eq!(hand(&c), 3, "one card played, one drawn");
}

#[test]
fn forgotten_soul_hurts_a_random_enemy_for_each_exhaust() {
    // `ForgottenSoul.AfterCardExhausted`: `Damage` to one enemy from `CombatTargets`.
    let mut c = fight_of(&["FORGOTTEN_SOUL"], &[1000, 1000]);
    let mut stream = CombatRngs::from_run_seed(1).targets;
    let pick = stream.next_item_index(2).unwrap();
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    c.exhaust(0).unwrap();
    let damage = var("FORGOTTEN_SOUL", "Damage") as u32;
    for (i, e) in c.enemies().iter().enumerate() {
        assert_eq!(e.hp, 1000 - if i == pick { damage } else { 0 }, "enemy {i}");
    }
}

#[test]
fn forgotten_soul_rolls_nothing_with_no_enemy_left() {
    let mut c = fight_of(&["FORGOTTEN_SOUL"], &[1000]);
    c.enemies_mut()[0].hp = 0;
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    c.exhaust(0).unwrap();

    assert_eq!(c.enemies()[0].hp, 0);
}

#[test]
fn fake_strike_dummy_adds_damage_to_strikes_only() {
    // `FakeStrikeDummy.ModifyDamageAdditive`: `ExtraDamage` on a powered Strike attack.
    let mut c = fight_of(&["FAKE_STRIKE_DUMMY"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD", "BASH"]);
    play_top(&mut c);
    assert_eq!(
        c.enemies()[0].hp as i32,
        1000 - 6 - var("FAKE_STRIKE_DUMMY", "ExtraDamage")
    );
    let before = c.enemies()[0].hp;
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, before - 8, "Bash is not a Strike");
}

#[test]
fn razor_tooth_upgrades_attacks_and_skills_as_they_are_played() {
    // `RazorTooth.AfterCardPlayed`: an Attack or Skill that can be upgraded is, and the upgraded
    // card is what lands in the discard pile.
    let mut c = fight_of(&["RAZOR_TOOTH"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD", "DEFEND_IRONCLAD", "INFLAME"]);
    for _ in 0..3 {
        play_top(&mut c);
    }
    let discard = c.pile(PileKind::Discard).cards();
    assert_eq!(discard.len(), 2);
    assert!(discard.iter().all(|card| card.upgrade == 1), "{discard:?}");
}

#[test]
fn razor_tooth_leaves_a_power_alone() {
    let mut c = fight_of(&["RAZOR_TOOTH"], &[1000]);
    set_hand(&mut c, &["INFLAME"]);
    play_top(&mut c);
    assert!(c.pile(PileKind::Discard).is_empty() && c.pile(PileKind::Exhaust).is_empty());
}

#[test]
fn music_box_clones_the_first_attack_of_a_turn_as_ethereal() {
    // `MusicBox`: the first Attack of the turn is cloned into the hand with Ethereal after its
    // play, once a turn. An Ethereal clone left in hand is exhausted when the turn ends.
    let mut c = fight_of(&["MUSIC_BOX"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(hand(&c), 2, "one Strike left and the clone");
    play_top(&mut c);
    assert_eq!(hand(&c), 1, "no second clone in the same turn");
    c.end_turn().unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 1, "the clone, Ethereal");
}

#[test]
fn music_box_ignores_skills_and_clones_again_next_turn() {
    let mut c = fight_of(&["MUSIC_BOX"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD", "STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(hand(&c), 1, "a Skill is not cloned");
    play_top(&mut c);
    assert_eq!(hand(&c), 1, "the Attack is cloned");
    c.end_turn().unwrap();
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(hand(&c), 1, "a new turn clones again");
}

#[test]
fn velvet_choker_adds_energy_and_refuses_plays_after_its_limit() {
    // `VelvetChoker`: `ModifyMaxEnergy` +`Energy`; `ShouldPlay` is false once `Cards` plays have
    // finished this turn; `BeforeSideTurnStart` starts the count over.
    let limit = var("VELVET_CHOKER", "Cards") as usize;
    let plain = fight_of(&[], &[1000]);
    let mut c = fight_of(&["VELVET_CHOKER"], &[1000]);
    assert_eq!(
        c.energy(),
        plain.energy() + var("VELVET_CHOKER", "Energy") as u32
    );
    set_hand(&mut c, &["DEFEND_IRONCLAD"; 8]);
    for _ in 0..limit {
        play_top(&mut c);
    }
    assert!(matches!(
        c.play(0, None),
        Err(sts2_sim::combat::PlayError::BlockedByHook)
    ));
    assert_eq!(hand(&c), 8 - limit, "the refused card stays in the hand");
    c.end_turn().unwrap();
    set_hand(&mut c, &["DEFEND_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(hand(&c), 0, "a new turn plays again");
}

#[test]
fn brilliant_scarf_makes_the_fifth_card_of_a_turn_free() {
    // `BrilliantScarf.TryModifyEnergyCostInCombatLate`: the `Cards`-th play costs 0, then the
    // cost is back; `BeforeSideTurnStart` resets the count.
    let nth = var("BRILLIANT_SCARF", "Cards") as usize;
    let mut c = fight_of(&["BRILLIANT_SCARF"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD"; 8]);
    c.set_energy(nth as u32 - 1);
    let cost_of_top = |c: &Combat| c.cost(&c.pile(PileKind::Hand).cards()[0]);
    for played in 0..nth - 1 {
        assert_eq!(
            cost_of_top(&c),
            sts2_sim::card::Cost::Energy(1),
            "play {played}"
        );
        play_top(&mut c);
    }
    assert_eq!(c.energy(), 0);
    assert_eq!(cost_of_top(&c), sts2_sim::card::Cost::Energy(0));
    play_top(&mut c);
    assert_eq!(c.energy(), 0, "the free card spent nothing");
    assert_eq!(cost_of_top(&c), sts2_sim::card::Cost::Energy(1));
    c.end_turn().unwrap();
    set_hand(&mut c, &["DEFEND_IRONCLAD"]);
    assert_eq!(cost_of_top(&c), sts2_sim::card::Cost::Energy(1));
}

#[test]
fn throwing_axe_replays_the_first_card_of_the_fight_only() {
    // `ThrowingAxe.ModifyCardPlayCount`: +1 for the first card, then `AfterModifyingCardPlayCount`
    // spends it for the rest of the fight (even into the next turn).
    let mut c = fight_of(&["THROWING_AXE"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"; 2]);
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - 12, "the first Strike plays twice");
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - 18, "the second plays once");
    c.end_turn().unwrap();
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - 24, "and so does a later turn's");
}

#[test]
fn throwing_axe_replays_an_x_cost_card_with_the_same_x() {
    let mut plain = fight_of(&[], &[1000]);
    set_hand(&mut plain, &["WHIRLWIND"]);
    plain.set_energy(2);
    play_top(&mut plain);
    let once = 1000 - plain.enemies()[0].hp;
    let mut c = fight_of(&["THROWING_AXE"], &[1000]);
    set_hand(&mut c, &["WHIRLWIND"]);
    c.set_energy(2);
    play_top(&mut c);
    assert_eq!(c.energy(), 0);
    assert_eq!(1000 - c.enemies()[0].hp, 2 * once);
}

#[test]
fn razor_tooth_upgrades_before_the_next_pass_of_a_replayed_card() {
    // Throwing Axe replays the first card; the upgrade lands after pass one, so pass two (and the
    // discard pile) see the upgraded Strike: 6, then 9.
    let mut c = fight_of(&["RAZOR_TOOTH", "THROWING_AXE"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - 6 - 9);
    assert_eq!(c.pile(PileKind::Discard).cards()[0].upgrade, 1);
}

const VULNERABLE: &str = "VULNERABLE_POWER";

#[test]
fn the_boot_raises_a_small_attack_hit_to_the_minimum() {
    // `TheBoot.ModifyHpLostAfterOstyLate`: HP lost of at least 1 and under `DamageMinimum` from the
    // player's powered attack becomes `DamageMinimum`. Block takes its share first: 6 - 4 = 2.
    let minimum = var("THE_BOOT", "DamageMinimum") as u32;
    let mut c = fight_of(&["THE_BOOT"], &[1000]);
    c.enemies_mut()[0].block = 4;
    set_hand(&mut c, &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - minimum);
    play_top(&mut c);
    assert_eq!(
        c.enemies()[0].hp,
        1000 - minimum - 6,
        "6 is above the minimum"
    );
}

#[test]
fn the_boot_leaves_a_fully_blocked_hit_unpowered_damage_and_enemy_attacks_alone() {
    let mut c = fight_of(&["THE_BOOT", "FORGOTTEN_SOUL"], &[1000]);
    c.enemies_mut()[0].block = 6;
    set_hand(&mut c, &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000, "no HP lost, so nothing to raise");
    c.exhaust(0).unwrap();
    assert_eq!(
        c.enemies()[0].hp,
        999,
        "Forgotten Soul's damage is unpowered"
    );
    let hp = c.player().hp;
    c.enemy_attack(0, 3, 1);
    assert_eq!(
        c.player().hp,
        hp - 3,
        "an enemy's hit on the player is untouched"
    );
}

#[test]
fn hand_drill_makes_an_enemy_vulnerable_when_its_block_breaks() {
    // `HandDrill.AfterBlockBroken`: the player took all of an enemy's block.
    let amount = var("HAND_DRILL", "VulnerablePower");
    let mut c = fight_of(&["HAND_DRILL"], &[1000, 1000]);
    c.enemies_mut()[0].block = 6;
    c.enemies_mut()[1].block = 10;
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.enemies()[0].power(VULNERABLE), amount);
    assert_eq!(c.enemies()[1].power(VULNERABLE), 0);
}

#[test]
fn hand_drill_ignores_a_hit_that_leaves_block_or_finds_none() {
    let mut c = fight_of(&["HAND_DRILL"], &[1000]);
    c.enemies_mut()[0].block = 10;
    set_hand(
        &mut c,
        &["STRIKE_IRONCLAD", "STRIKE_IRONCLAD", "STRIKE_IRONCLAD"],
    );
    play_top(&mut c);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 0, "4 block left");
    play_top(&mut c);
    assert_eq!(
        c.enemies()[0].power(VULNERABLE),
        var("HAND_DRILL", "VulnerablePower")
    );
    c.enemies_mut()[0].powers.clear();
    play_top(&mut c);
    assert_eq!(c.enemies()[0].power(VULNERABLE), 0, "no block to break");
}

#[test]
fn paels_legion_doubles_card_block_then_rests_for_its_turns() {
    // `PaelsLegion`: card block x2 while the cooldown is 0; after the card that was doubled the
    // cooldown is `Turns`, and it ticks down at each turn start.
    let turns = var("PAELS_LEGION", "Turns");
    let mut c = fight_of(&["PAELS_LEGION"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD", "DEFEND_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.block(), 10, "doubled");
    play_top(&mut c);
    assert_eq!(c.block(), 15, "resting");
    for turn in 2..=turns + 1 {
        c.end_turn().unwrap();
        set_hand(&mut c, &["DEFEND_IRONCLAD"]);
        play_top(&mut c);
        let expected = if turn <= turns { 5 } else { 10 };
        assert_eq!(c.block(), expected, "turn {turn}");
    }
}

#[test]
fn paels_legion_leaves_relic_block_alone() {
    let mut c = fight_of(&["PAELS_LEGION", "DAUGHTER_OF_THE_WIND"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.block() as i32, var("DAUGHTER_OF_THE_WIND", "Block"));
}

/// How many Soot are in the hand, draw and discard piles.
fn soot_count(c: &Combat) -> usize {
    [PileKind::Hand, PileKind::Draw, PileKind::Discard]
        .into_iter()
        .map(|kind| c.pile_ids(kind).iter().filter(|id| **id == "SOOT").count())
        .sum()
}

#[test]
fn biiig_hug_adds_one_soot_to_the_draw_pile_at_each_shuffle() {
    // `BiiigHug.AfterShuffle`: a Soot at a random place of the draw pile, once per shuffle.
    let mut c = fight_of(&["BIIIG_HUG"], &[1000]);
    assert_eq!(soot_count(&c), 0, "the first hand drew without a shuffle");
    let discards = vec![c.make_card("STRIKE_IRONCLAD", 0).unwrap(); 3];
    c.replace_pile(PileKind::Draw, vec![]);
    c.replace_pile(PileKind::Discard, discards);
    let before = hand(&c);
    c.draw(1);
    assert_eq!(soot_count(&c), 1);
    assert_eq!(
        c.pile(PileKind::Draw).len() + c.pile(PileKind::Discard).len() + hand(&c),
        before + 3 + 1,
        "three shuffled cards and the Soot"
    );
}

#[test]
fn biiig_hug_adds_nothing_while_the_draw_pile_lasts() {
    let mut c = fight_of(&["BIIIG_HUG"], &[1000]);
    c.draw(5);
    assert_eq!(soot_count(&c), 0);
}

/// Cards in the hand, draw, discard and exhaust piles together.
fn cards_in_piles(c: &Combat) -> usize {
    [
        PileKind::Hand,
        PileKind::Draw,
        PileKind::Discard,
        PileKind::Exhaust,
    ]
    .into_iter()
    .map(|kind| c.pile(kind).len())
    .sum()
}

#[test]
fn history_course_plays_a_dupe_of_last_turns_attack_and_the_dupe_leaves_combat() {
    // `HistoryCourse.AfterAutoPrePlayPhaseEntered`: from turn 2, an auto-played dupe of the last
    // Attack finished last turn. A dupe is removed from combat once played.
    let mut c = fight_of(&["HISTORY_COURSE"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    assert_eq!(c.enemies()[0].hp, 994, "nothing on turn 1");
    let cards = cards_in_piles(&c);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 988, "the dupe Strike hit on turn 2");
    assert_eq!(cards_in_piles(&c), cards, "the dupe is in no pile");
}

#[test]
fn history_course_does_nothing_after_a_turn_with_no_attack_or_after_its_own_dupe() {
    let mut c = fight_of(&["HISTORY_COURSE"], &[1000]);
    set_hand(&mut c, &["DEFEND_IRONCLAD"]);
    play_top(&mut c);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 1000, "a Skill is not copied");
    // Turn 2: play a Strike; turn 3 copies it. Turn 4 has only the dupe, which is skipped.
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 1000 - 12, "turn 3: the dupe");
    c.end_turn().unwrap();
    assert_eq!(
        c.enemies()[0].hp,
        1000 - 12,
        "turn 4: only a dupe was played"
    );
}

#[test]
fn history_course_copies_the_card_as_a_relic_left_it() {
    // Razor Tooth upgrades the Strike after it is played, so the dupe is a Strike+ (9).
    let mut c = fight_of(&["RAZOR_TOOTH", "HISTORY_COURSE"], &[1000]);
    set_hand(&mut c, &["STRIKE_IRONCLAD"]);
    play_top(&mut c);
    c.end_turn().unwrap();
    assert_eq!(c.enemies()[0].hp, 1000 - 6 - 9);
}

#[test]
fn history_course_dupe_that_asks_a_choice_stops_the_turn_start_until_answered() {
    // Headbutt asks which discard card goes on the draw pile; on turn 2 the auto-play pauses the
    // start of the turn, and answering it lets the player act.
    let mut c = fight_of(&["HISTORY_COURSE"], &[1000]);
    set_hand(&mut c, &["HEADBUTT", "DEFEND_IRONCLAD", "DEFEND_IRONCLAD"]);
    play_top(&mut c);
    let pick = c.pending_choice().map(|ch| ch.options[0]);
    if let Some(uid) = pick {
        c.choose(&[uid]).unwrap();
    }
    let outcome = c.end_turn().unwrap();
    assert!(
        matches!(outcome, sts2_sim::combat::PlayOutcome::NeedsChoice(_)),
        "the dupe Headbutt asks"
    );
    let uid = c.pending_choice().unwrap().options[0];
    c.choose(&[uid]).unwrap();
    assert!(c.pending_choice().is_none());
    let before = hand(&c);
    play_top(&mut c);
    assert_eq!(
        hand(&c),
        before - 1,
        "the player can act once the phase is over"
    );
}
