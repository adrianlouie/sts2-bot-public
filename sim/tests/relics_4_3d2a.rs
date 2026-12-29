//! Behaviour tests of step 4.3d2a: the relics that act at the start of a fight, at the start of
//! a turn, and in the room kinds. Expected numbers are read from `relics.json` and worked out by
//! hand from the decompiled relic classes named in each test.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, RoomKind};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

const STRENGTH: &str = "STRENGTH_POWER";

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn relic_db() -> RelicDb {
    RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap()
}

/// What a relic's var is in the data, e.g. `("SLING_OF_COURAGE", "StrengthPower")`.
fn var(relic: &str, name: &str) -> i32 {
    relic_db().var(relic, name).unwrap() as i32
}

/// A fight of `deck` in `room`, holding `held`, with nothing started.
fn build(
    deck: &[(&str, u8)],
    held: Vec<RelicInstance>,
    room: RoomKind,
    enemy_hp: &[u32],
    player_hp: u32,
) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(deck);
    setup.player_hp = player_hp;
    setup.enemies = enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect();
    Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held)
        .unwrap()
        .with_room(room)
}

const STRIKES: [(&str, u8); 10] = [("STRIKE_IRONCLAD", 0); 10];

/// A fight against one 1000 HP enemy with turn 1 begun.
fn fight(relics: &[&str], room: RoomKind) -> Combat {
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    let mut c = build(&STRIKES, held, room, &[1000], 80);
    c.start_turn();
    c
}

/// How many cards of the draw pile and the hand are upgraded.
fn upgraded_cards(c: &Combat) -> usize {
    [PileKind::Draw, PileKind::Hand]
        .into_iter()
        .flat_map(|k| c.pile(k).cards().iter())
        .filter(|card| card.upgrade > 0)
        .count()
}

#[test]
fn a_fight_is_a_monster_room_unless_told_otherwise() {
    // Sling of Courage acts in an Elite room only (`SlingOfCourage.AfterRoomEntered`).
    let c = fight(&["SLING_OF_COURAGE"], RoomKind::Monster);
    assert_eq!(c.player().power(STRENGTH), 0);
}

#[test]
fn sling_of_courage_gives_strength_in_an_elite_room_only() {
    let c = fight(&["SLING_OF_COURAGE"], RoomKind::Elite);
    assert_eq!(
        c.player().power(STRENGTH),
        var("SLING_OF_COURAGE", "StrengthPower")
    );
    let c = fight(&["SLING_OF_COURAGE"], RoomKind::Boss);
    assert_eq!(c.player().power(STRENGTH), 0);
}

#[test]
fn girya_gives_strength_equal_to_the_times_lifted() {
    // `Girya.AfterRoomEntered`: `TimesLifted` Strength in a combat room, none at 0 lifts.
    let lifted = |n| RelicInstance {
        counter: n,
        ..RelicInstance::new("GIRYA")
    };
    let mut c = build(&STRIKES, vec![lifted(2)], RoomKind::Monster, &[1000], 80);
    c.start_turn();
    assert_eq!(c.player().power(STRENGTH), 2);
    let mut c = build(&STRIKES, vec![lifted(0)], RoomKind::Monster, &[1000], 80);
    c.start_turn();
    assert_eq!(c.player().power(STRENGTH), 0);
    assert!(c.player().powers.is_empty());
}

#[test]
fn pantograph_heals_before_a_boss_fight_only() {
    let held = || vec![RelicInstance::new("PANTOGRAPH")];
    let heal = var("PANTOGRAPH", "Heal") as u32;
    let mut c = build(&STRIKES, held(), RoomKind::Boss, &[1000], 80);
    c.player_mut().hp = 30;
    c.start_turn();
    assert_eq!(c.player().hp, 30 + heal);
    let mut c = build(&STRIKES, held(), RoomKind::Elite, &[1000], 80);
    c.player_mut().hp = 30;
    c.start_turn();
    assert_eq!(c.player().hp, 30);
}

#[test]
fn pantograph_does_not_heal_above_max_hp() {
    let mut c = build(
        &STRIKES,
        vec![RelicInstance::new("PANTOGRAPH")],
        RoomKind::Boss,
        &[1000],
        80,
    );
    c.player_mut().hp = 70;
    c.start_turn();
    assert_eq!(c.player().hp, 80);
}

#[test]
fn stone_cracker_upgrades_cards_of_the_draw_pile_at_the_start_of_the_fight() {
    // `StoneCracker.AfterRoomEntered`: `Cards` random upgradable draw-pile cards, before the
    // first hand is drawn.
    let c = fight(&["STONE_CRACKER"], RoomKind::Monster);
    assert_eq!(upgraded_cards(&c), var("STONE_CRACKER", "Cards") as usize);
}

#[test]
fn stone_cracker_upgrades_what_it_can_when_few_cards_are_upgradable() {
    let mut deck = [("STRIKE_IRONCLAD", 1); 10];
    deck[0].1 = 0;
    let mut c = build(
        &deck,
        vec![RelicInstance::new("STONE_CRACKER")],
        RoomKind::Monster,
        &[1000],
        80,
    );
    c.start_turn();
    assert_eq!(upgraded_cards(&c), 10);
}

#[test]
fn stone_cracker_picks_the_same_cards_for_the_same_seed() {
    let pick = || {
        let c = fight(&["STONE_CRACKER"], RoomKind::Monster);
        let mut uids: Vec<u32> = [PileKind::Draw, PileKind::Hand]
            .into_iter()
            .flat_map(|k| c.pile(k).cards().iter())
            .filter(|card| card.upgrade > 0)
            .map(|card| card.uid)
            .collect();
        uids.sort_unstable();
        uids
    };
    assert_eq!(pick(), pick());
}

#[test]
fn relics_that_act_outside_a_fight_do_nothing_in_one() {
    // Eternal Feather and Planisphere heal at rest sites and unknown rooms, Lucky Fysh pays gold
    // when a card joins the deck: the run step 6.2 owns all three.
    let mut c = build(
        &STRIKES,
        ["ETERNAL_FEATHER", "PLANISPHERE", "LUCKY_FYSH"]
            .iter()
            .map(|id| RelicInstance::new(id))
            .collect(),
        RoomKind::Monster,
        &[1000],
        80,
    );
    c.player_mut().hp = 40;
    c.start_turn();
    assert_eq!(c.player().hp, 40);
}

/// Ends the player's turn, which starts the next one (`Combat::end_turn` ends in `start_turn`).
fn next_turn(c: &mut Combat) {
    c.end_turn().unwrap();
}

/// A held list of fresh relics.
fn held(relics: &[&str]) -> Vec<RelicInstance> {
    relics.iter().map(|id| RelicInstance::new(id)).collect()
}

#[test]
fn candelabra_gives_energy_on_turn_two_only() {
    let extra = var("CANDELABRA", "Energy") as u32;
    let mut c = fight(&["CANDELABRA"], RoomKind::Monster);
    let base = c.energy();
    next_turn(&mut c);
    assert_eq!(c.turn(), 2);
    assert_eq!(c.energy(), base + extra);
    next_turn(&mut c);
    assert_eq!(c.energy(), base);
}

#[test]
fn chandelier_gives_energy_on_turn_three_only() {
    let extra = var("CHANDELIER", "Energy") as u32;
    let mut c = fight(&["CHANDELIER"], RoomKind::Monster);
    let base = c.energy();
    next_turn(&mut c);
    assert_eq!(c.energy(), base);
    next_turn(&mut c);
    assert_eq!(c.turn(), 3);
    assert_eq!(c.energy(), base + extra);
}

#[test]
fn horn_cleat_and_captains_wheel_give_unpowered_block_after_the_block_clear() {
    // `AfterBlockCleared` on the owner's turn 2 and turn 3: the earlier relic's block was cleared
    // at the start of turn 3, so only Captain's Wheel's shows, and Dexterity adds nothing.
    let mut c = fight(
        &["HORN_CLEAT", "CAPTAINS_WHEEL", "ODDLY_SMOOTH_STONE"],
        RoomKind::Monster,
    );
    assert_eq!(c.block(), 0);
    next_turn(&mut c);
    assert_eq!(c.block(), var("HORN_CLEAT", "Block") as u32);
    next_turn(&mut c);
    assert_eq!(c.block(), var("CAPTAINS_WHEEL", "Block") as u32);
    next_turn(&mut c);
    assert_eq!(c.block(), 0);
}

#[test]
fn mercury_hourglass_hurts_every_enemy_each_turn_with_unpowered_damage() {
    // `DamageVar(3, Unpowered)`: Vajra's Strength adds nothing.
    let damage = var("MERCURY_HOURGLASS", "Damage") as u32;
    let mut c = build(
        &STRIKES,
        held(&["VAJRA", "MERCURY_HOURGLASS"]),
        RoomKind::Monster,
        &[100, 50],
        80,
    );
    c.start_turn();
    assert_eq!(c.enemies()[0].hp, 100 - damage);
    assert_eq!(c.enemies()[1].hp, 50 - damage);
    next_turn(&mut c);
    assert_eq!(c.enemies()[0].hp, 100 - 2 * damage);
}

#[test]
fn mercury_hourglass_can_win_the_fight_at_turn_start() {
    let damage = var("MERCURY_HOURGLASS", "Damage");
    let mut c = build(
        &STRIKES,
        held(&["MERCURY_HOURGLASS"]),
        RoomKind::Monster,
        &[damage as u32],
        80,
    );
    c.start_turn();
    assert_eq!(c.state(), sts2_sim::combat::FightState::Won);
}

#[test]
fn bellows_upgrades_the_first_hand_only() {
    let mut c = fight(&["BELLOWS"], RoomKind::Monster);
    let hand = c.pile(PileKind::Hand).cards();
    assert_eq!(hand.len(), 5);
    assert!(hand.iter().all(|card| card.upgrade == 1));
    assert!(
        c.pile(PileKind::Draw)
            .cards()
            .iter()
            .all(|card| card.upgrade == 0)
    );
    next_turn(&mut c);
    assert!(
        c.pile(PileKind::Hand)
            .cards()
            .iter()
            .all(|card| card.upgrade == 0)
    );
}

#[test]
fn stone_calendar_hurts_every_enemy_at_the_end_of_its_turn() {
    // `BeforeSideTurnEnd` on turn `DamageTurn`, unpowered.
    let turn = var("STONE_CALENDAR", "DamageTurn") as u32;
    let damage = var("STONE_CALENDAR", "Damage") as u32;
    let mut c = build(
        &STRIKES,
        held(&["VAJRA", "STONE_CALENDAR"]),
        RoomKind::Monster,
        &[1000, 1000],
        80,
    );
    c.start_turn();
    while c.turn() < turn {
        next_turn(&mut c);
        assert_eq!(c.enemies()[0].hp, 1000, "no damage before turn {turn}");
    }
    next_turn(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - damage);
    assert_eq!(c.enemies()[1].hp, 1000 - damage);
    next_turn(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - damage, "only on that turn");
}

#[test]
fn stone_calendar_can_win_the_fight_as_the_turn_ends() {
    let turn = var("STONE_CALENDAR", "DamageTurn") as u32;
    let damage = var("STONE_CALENDAR", "Damage") as u32;
    let mut c = build(
        &STRIKES,
        held(&["STONE_CALENDAR"]),
        RoomKind::Monster,
        &[damage],
        80,
    );
    c.start_turn();
    while c.turn() < turn {
        next_turn(&mut c);
    }
    next_turn(&mut c);
    assert_eq!(c.state(), sts2_sim::combat::FightState::Won);
}

#[test]
fn ringing_triangle_keeps_the_whole_hand_after_turn_one_only() {
    // `ShouldFlush` is false while the turn number is 1 (`RingingTriangle.ShouldFlush`).
    let mut c = fight(&["RINGING_TRIANGLE"], RoomKind::Monster);
    next_turn(&mut c);
    assert_eq!(c.pile(PileKind::Hand).len(), 10);
    assert!(c.pile(PileKind::Discard).is_empty());
    next_turn(&mut c);
    // Turn 2's end flushed the lot, and turn 3 drew a fresh hand.
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
}

const VIGOR: &str = "VIGOR_POWER";

/// Plays the first Strike or Twin Strike of the hand at the first enemy.
fn play_first(c: &mut Combat) {
    c.play(0, Some(0)).unwrap();
}

#[test]
fn akabeko_gives_vigor_on_turn_one_only() {
    let mut c = fight(&["AKABEKO"], RoomKind::Monster);
    assert_eq!(c.player().power(VIGOR), var("AKABEKO", "VigorPower"));
    next_turn(&mut c);
    assert_eq!(
        c.player().power(VIGOR),
        var("AKABEKO", "VigorPower"),
        "turn 2 adds nothing (`TurnNumber <= 1`)"
    );
}

#[test]
fn vigor_adds_to_the_next_attack_and_is_then_spent() {
    // `VigorPower.ModifyDamageAdditive`, then `AfterAttack` takes the stacks it started with.
    let vigor = var("AKABEKO", "VigorPower");
    let mut c = fight(&["AKABEKO"], RoomKind::Monster);
    play_first(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - (6 + vigor) as u32);
    assert_eq!(c.player().power(VIGOR), 0);
    play_first(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - (6 + vigor) as u32 - 6);
}

#[test]
fn vigor_adds_to_every_hit_of_one_attack() {
    // One attack command, two hits: both get the stacks, and the stacks are spent once.
    let vigor = var("AKABEKO", "VigorPower");
    let mut c = build(
        &[("TWIN_STRIKE", 0); 10],
        held(&["AKABEKO"]),
        RoomKind::Monster,
        &[1000],
        80,
    );
    c.start_turn();
    play_first(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - 2 * (5 + vigor) as u32);
    assert_eq!(c.player().power(VIGOR), 0);
}

#[test]
fn vigor_goes_before_vulnerable_multiplies() {
    let mut c = fight(&["AKABEKO"], RoomKind::Monster);
    c.apply_enemy_power(0, "VULNERABLE_POWER", 2);
    play_first(&mut c);
    let vigor = var("AKABEKO", "VigorPower") as f64;
    assert_eq!(c.enemies()[0].hp, 1000 - ((6.0 + vigor) * 1.5) as u32);
}

#[test]
fn vigor_is_neither_added_to_nor_spent_by_unpowered_damage() {
    let mut c = fight(&["MERCURY_HOURGLASS"], RoomKind::Monster);
    c.apply_player_power(VIGOR, 8);
    let hp = c.enemies()[0].hp;
    next_turn(&mut c);
    let damage = var("MERCURY_HOURGLASS", "Damage") as u32;
    assert_eq!(c.enemies()[0].hp, hp - damage);
    assert_eq!(c.player().power(VIGOR), 8);
}

// ---- relics that ask or generate at the start of the first turn ----

use sts2_sim::combat::{Choice, ChoiceKind, PlayError, PlayOutcome};
use sts2_sim::rng::Rng;

/// A fight of ten Strikes holding `relics` with turn 1 begun, which may now be waiting for a pick.
fn waiting(relics: &[&str]) -> Combat {
    let mut c = build(&STRIKES, held(relics), RoomKind::Monster, &[1000], 80);
    c.start_turn();
    c
}

fn pending(c: &Combat) -> Choice {
    c.pending_choice().expect("a pick is owed").clone()
}

fn id_of(c: &Combat, uid: u32) -> String {
    let card = c
        .offered_cards()
        .iter()
        .chain(c.pile(PileKind::Hand).cards())
        .find(|x| x.uid == uid)
        .expect("the card is offered or in the hand");
    c.db().def(card.def).id.clone()
}

/// The ids a mirror of the `combat_card_generation` stream picks from a pool (`TakeRandom`).
fn mirror_distinct(pool: &str, count: usize) -> Vec<String> {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let mut idx = cards.generation_pool(pool, &[]).unwrap();
    Rng::new(1, "combat_card_generation").unstable_shuffle(&mut idx);
    idx.truncate(count);
    idx.into_iter().map(|i| cards.def(i).id.clone()).collect()
}

#[test]
fn gambling_chip_asks_which_hand_cards_to_replace_on_turn_one() {
    let c = waiting(&["GAMBLING_CHIP"]);
    let choice = pending(&c);
    assert_eq!(choice.kind, ChoiceKind::DiscardAndDrawFromHand);
    let hand: Vec<u32> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    assert_eq!(choice.options, hand);
}

#[test]
fn gambling_chip_picking_nothing_keeps_the_hand() {
    let mut c = waiting(&["GAMBLING_CHIP"]);
    let before: Vec<u32> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    assert_eq!(c.choose(&[]), Ok(PlayOutcome::Done));
    let after: Vec<u32> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    assert_eq!(before, after);
    assert!(c.pending_choice().is_none());
}

#[test]
fn gambling_chip_discards_the_picks_and_draws_as_many() {
    let mut c = waiting(&["GAMBLING_CHIP"]);
    let picks: Vec<u32> = c.pile(PileKind::Hand).cards()[..2]
        .iter()
        .map(|x| x.uid)
        .collect();
    assert_eq!(c.choose(&picks), Ok(PlayOutcome::Done));
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
    assert_eq!(c.pile(PileKind::Draw).len(), 3);
    let discarded: Vec<u32> = c
        .pile(PileKind::Discard)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    assert_eq!(discarded, picks);
    assert!(
        c.pile(PileKind::Hand)
            .cards()
            .iter()
            .all(|x| !picks.contains(&x.uid))
    );
}

#[test]
fn gambling_chip_may_replace_the_whole_hand_and_cannot_pick_a_card_twice() {
    let mut c = waiting(&["GAMBLING_CHIP"]);
    let all: Vec<u32> = pending(&c).options;
    let twice = [all[0], all[0]];
    assert_eq!(c.choose(&twice), Err(PlayError::InvalidChoice));
    assert_eq!(c.choose(&[9999]), Err(PlayError::InvalidChoice));
    assert!(
        c.pending_choice().is_some(),
        "a bad answer keeps the pick open"
    );
    assert_eq!(c.choose(&all), Ok(PlayOutcome::Done));
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
    assert_eq!(c.pile(PileKind::Discard).len(), 5);
}

#[test]
fn gambling_chip_asks_nothing_on_turn_two_or_with_an_empty_hand() {
    let mut c = waiting(&["GAMBLING_CHIP"]);
    c.choose(&[]).unwrap();
    assert_eq!(c.end_turn(), Ok(PlayOutcome::Done));
    assert_eq!(c.turn(), 2);
    assert!(c.pending_choice().is_none());
    let mut empty = build(
        &[],
        held(&["GAMBLING_CHIP"]),
        RoomKind::Monster,
        &[1000],
        80,
    );
    empty.start_turn();
    assert!(empty.pending_choice().is_none());
}

#[test]
fn a_pick_cannot_be_skipped_by_ending_the_turn_and_other_actions_wait() {
    let mut c = waiting(&["GAMBLING_CHIP"]);
    assert_eq!(c.end_turn(), Err(PlayError::ChoicePending));
    assert_eq!(c.play(0, Some(0)), Err(PlayError::ChoicePending));
}

#[test]
fn toolbox_offers_three_distinct_colorless_cards_and_adds_the_pick_to_the_hand() {
    let mut c = waiting(&["TOOLBOX"]);
    let choice = pending(&c);
    assert_eq!(choice.kind, ChoiceKind::ChooseGeneratedCard);
    assert_eq!(choice.options.len(), var("TOOLBOX", "Cards") as usize);
    let ids: Vec<String> = choice.options.iter().map(|u| id_of(&c, *u)).collect();
    assert_eq!(ids, mirror_distinct("COLORLESS_CARD_POOL", 3));
    // Nothing has been drawn yet: the pick comes before the hand draw.
    assert_eq!(c.pile(PileKind::Hand).len(), 0);
    let pick = choice.options[1];
    assert_eq!(c.choose(&[pick]), Ok(PlayOutcome::Done));
    let hand = c.pile(PileKind::Hand);
    assert_eq!(hand.len(), 6);
    assert!(hand.cards().iter().any(|x| x.uid == pick));
    assert!(c.offered_cards().is_empty(), "the other two are gone");
}

#[test]
fn toolbox_needs_exactly_one_of_the_offered_cards() {
    let mut c = waiting(&["TOOLBOX"]);
    let options = pending(&c).options;
    assert_eq!(c.choose(&[]), Err(PlayError::InvalidChoice));
    assert_eq!(
        c.choose(&[options[0], options[1]]),
        Err(PlayError::InvalidChoice)
    );
    assert_eq!(c.choose(&[424242]), Err(PlayError::InvalidChoice));
    assert!(c.pending_choice().is_some());
}

#[test]
fn toolbox_asks_on_turn_one_only() {
    let mut c = waiting(&["TOOLBOX"]);
    let pick = pending(&c).options[0];
    c.choose(&[pick]).unwrap();
    assert_eq!(c.end_turn(), Ok(PlayOutcome::Done));
    assert!(c.pending_choice().is_none());
}

#[test]
fn toolbox_then_gambling_chip_ask_in_turn_start_order() {
    // `BeforeHandDraw` (Toolbox) comes before the draw; `AfterPlayerTurnStart` (Gambling Chip)
    // after it, so the chip sees the Toolbox card in the hand.
    let mut c = waiting(&["GAMBLING_CHIP", "TOOLBOX"]);
    assert_eq!(pending(&c).kind, ChoiceKind::ChooseGeneratedCard);
    let pick = pending(&c).options[0];
    let outcome = c.choose(&[pick]).unwrap();
    let PlayOutcome::NeedsChoice(next) = outcome else {
        panic!("the chip should ask next");
    };
    assert_eq!(next.kind, ChoiceKind::DiscardAndDrawFromHand);
    assert_eq!(next.options.len(), 6);
    assert!(next.options.contains(&pick));
}

#[test]
fn vexing_puzzlebox_adds_one_free_character_card_to_the_first_hand_only() {
    let mut c = waiting(&["VEXING_PUZZLEBOX"]);
    let hand = c.pile(PileKind::Hand).cards().to_vec();
    assert_eq!(hand.len(), 6);
    let extra = hand.last().unwrap();
    assert_eq!(
        c.db().def(extra.def).id,
        mirror_distinct("IRONCLAD_CARD_POOL", 1)[0]
    );
    assert_eq!(c.cost(extra), sts2_sim::card::Cost::Energy(0));
    next_turn(&mut c);
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
}
