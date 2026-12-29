//! Behaviour tests of step 4.3d3c: the turn start, draw and block relics. Expected numbers are
//! read from `relics.json` and worked out by hand from the decompiled relic classes named in each
//! test (`MegaCrit.Sts2.Core.Models.Relics`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, RoomKind};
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

/// What a relic's var is in the data, e.g. `("RING_OF_THE_DRAKE", "Turns")`.
fn var(relic: &str, name: &str) -> i32 {
    relic_db().var(relic, name).unwrap() as i32
}

/// A fight of `deck` against enemies of the given HP, holding `held`, with turn 1 not yet begun.
fn build(deck: &[(&str, u8)], held: Vec<RelicInstance>, room: RoomKind) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(deck);
    setup.player_hp = 80;
    setup.enemies = vec![EnemySetup { hp: 1000 }];
    Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db()), held)
        .unwrap()
        .with_room(room)
}

fn fresh(relics: &[&str]) -> Vec<RelicInstance> {
    relics.iter().map(|id| RelicInstance::new(id)).collect()
}

/// Thirty Strikes, so that no hand draw reaches the end of the draw pile.
const DECK: [(&str, u8); 30] = [("STRIKE_IRONCLAD", 0); 30];

/// A fight holding `relics` in a monster room, with turn 1 begun.
fn fight_of(relics: &[&str]) -> Combat {
    fight_in(relics, RoomKind::Monster)
}

fn fight_in(relics: &[&str], room: RoomKind) -> Combat {
    let mut c = build(&DECK, fresh(relics), room);
    c.start_turn();
    c
}

fn hand(c: &Combat) -> usize {
    c.pile(PileKind::Hand).len()
}

/// Ends the turn, which starts the next one.
fn next_turn(c: &mut Combat) {
    c.end_turn().unwrap();
}

#[test]
fn paels_blood_draws_its_cards_every_turn() {
    // `PaelsBlood.ModifyHandDraw`: +`Cards`.
    let mut c = fight_of(&["PAELS_BLOOD"]);
    let extra = var("PAELS_BLOOD", "Cards") as usize;
    assert_eq!(hand(&c), 5 + extra);
    next_turn(&mut c);
    assert_eq!(hand(&c), 5 + extra);
}

#[test]
fn ring_of_the_drake_draws_for_its_first_turns_only() {
    // `RingOfTheDrake.ModifyHandDraw`: +`Cards` while the turn number is at most `Turns`.
    let mut c = fight_of(&["RING_OF_THE_DRAKE"]);
    let extra = var("RING_OF_THE_DRAKE", "Cards") as usize;
    for _ in 0..var("RING_OF_THE_DRAKE", "Turns") {
        assert_eq!(hand(&c), 5 + extra);
        next_turn(&mut c);
    }
    assert_eq!(hand(&c), 5, "the turn after `Turns` draws the base hand");
}

#[test]
fn big_mushroom_draws_fewer_cards_on_turn_one_only() {
    // `BigMushroom.ModifyHandDraw`: -`Cards` when the turn number is 1.
    let mut c = fight_of(&["BIG_MUSHROOM"]);
    assert_eq!(hand(&c), 5 - var("BIG_MUSHROOM", "Cards") as usize);
    next_turn(&mut c);
    assert_eq!(hand(&c), 5);
}

#[test]
fn booming_conch_gives_cards_and_energy_in_an_elite_room_only() {
    // `BoomingConch.ModifyHandDraw` and `AfterSideTurnStart`: turn 1 of an Elite room.
    let elite = fight_in(&["BOOMING_CONCH"], RoomKind::Elite);
    let monster = fight_of(&["BOOMING_CONCH"]);
    let plain = fight_of(&[]);
    assert_eq!(hand(&elite), 5 + var("BOOMING_CONCH", "Cards") as usize);
    assert_eq!(
        elite.energy(),
        plain.energy() + var("BOOMING_CONCH", "Energy") as u32
    );
    assert_eq!(hand(&monster), 5);
    assert_eq!(monster.energy(), plain.energy());
}

#[test]
fn pollinous_core_adds_cards_every_fourth_hand_draw_and_starts_over() {
    // `PollinousCore.BeforeHandDraw` counts, `ModifyHandDraw` adds at `Turns`, and
    // `AfterModifyingHandDraw` resets the count.
    let turns = var("POLLINOUS_CORE", "Turns");
    let mut c = fight_of(&["POLLINOUS_CORE"]);
    for turn in 1..=turns * 2 {
        let expected = if turn % turns == 0 {
            5 + var("POLLINOUS_CORE", "Cards") as usize
        } else {
            5
        };
        assert_eq!(hand(&c), expected, "turn {turn}");
        next_turn(&mut c);
    }
}

#[test]
fn pollinous_core_counter_carries_into_the_next_fight() {
    // `[SavedProperty] TurnsSeen`: the run's relic keeps its count between fights.
    let mut core = RelicInstance::new("POLLINOUS_CORE");
    core.counter = var("POLLINOUS_CORE", "Turns") - 1;
    let mut c = build(&DECK, vec![core], RoomKind::Monster);
    c.start_turn();
    assert_eq!(hand(&c), 5 + var("POLLINOUS_CORE", "Cards") as usize);
}

#[test]
fn fiddle_draws_extra_in_the_hand_draw_but_stops_every_other_draw() {
    // `Fiddle.ModifyHandDraw`: +`Cards`; `Fiddle.ShouldDraw`: only the hand draw passes on the
    // player's own turn.
    let mut c = fight_of(&["FIDDLE"]);
    assert_eq!(hand(&c), 5 + var("FIDDLE", "Cards") as usize);
    let pommel = c.make_card("POMMEL_STRIKE", 0).unwrap();
    c.add_to_hand(pommel);
    let before = hand(&c);
    let last = before - 1;
    c.play(last, Some(0)).unwrap();
    assert_eq!(hand(&c), before - 1, "Pommel Strike's draw is refused");
}

#[test]
fn without_fiddle_pommel_strike_still_draws() {
    let mut c = fight_of(&[]);
    let pommel = c.make_card("POMMEL_STRIKE", 0).unwrap();
    c.add_to_hand(pommel);
    let before = hand(&c);
    c.play(before - 1, Some(0)).unwrap();
    assert_eq!(hand(&c), before, "one card played, one drawn");
}

use sts2_sim::card::Cost;

/// The `combat_energy_costs` stream a fight of run seed 1 starts with.
fn energy_cost_stream() -> sts2_sim::rng::Rng {
    CombatRngs::from_run_seed(1).energy_costs
}

fn hand_costs(c: &Combat) -> Vec<Cost> {
    c.pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|card| c.cost(card))
        .collect()
}

#[test]
fn snecko_eye_draws_extra_and_confuses_every_drawn_card() {
    // `SneckoEye.BeforeCombatStart` applies Confused; `ConfusedPower.AfterCardDrawn` sets each
    // drawn card's cost to `CombatEnergyCosts.NextInt(4)`, in draw order.
    let c = fight_of(&["SNECKO_EYE"]);
    assert_eq!(hand(&c), 5 + var("SNECKO_EYE", "Cards") as usize);
    assert_eq!(c.player().power("CONFUSED_POWER"), 1);
    let mut stream = energy_cost_stream();
    let expected: Vec<Cost> = (0..hand(&c))
        .map(|_| Cost::Energy(stream.next_int(4) as u32))
        .collect();
    assert_eq!(hand_costs(&c), expected);
}

#[test]
fn fake_snecko_eye_confuses_without_drawing_extra() {
    let c = fight_of(&["FAKE_SNECKO_EYE"]);
    assert_eq!(hand(&c), 5);
    assert_eq!(c.player().power("CONFUSED_POWER"), 1);
}

#[test]
fn confused_leaves_cards_with_no_cost_alone_and_rolls_nothing_for_them() {
    // `ConfusedPower.AfterCardDrawn` returns for a canonical cost below 0 (Dazed is a Status).
    let mut deck = vec![("DAZED", 0); 5];
    deck.extend([("STRIKE_IRONCLAD", 0); 25]);
    let mut c = build(&deck, fresh(&["FAKE_SNECKO_EYE"]), RoomKind::Monster);
    c.start_turn();
    let mut stream = energy_cost_stream();
    for card in c.pile(PileKind::Hand).cards() {
        match c.cost(card) {
            Cost::None => {}
            cost => assert_eq!(cost, Cost::Energy(stream.next_int(4) as u32)),
        }
    }
}

#[test]
fn a_card_added_to_the_hand_is_not_confused() {
    // Only `AfterCardDrawn` rolls; `CardPileCmd.Add` does not.
    let mut c = fight_of(&["FAKE_SNECKO_EYE"]);
    let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
    c.add_to_hand(strike);
    assert_eq!(c.cost(&strike), Cost::Energy(1));
}

#[test]
fn a_confused_cost_lasts_after_the_turn_ends() {
    // `SetThisCombat` is an `EndOfCombat` modifier, so neither the turn end nor the discard clears it.
    let mut c = fight_of(&["FAKE_SNECKO_EYE"]);
    let seen: Vec<_> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|card| (*card, c.cost(card)))
        .collect();
    next_turn(&mut c);
    for (card, cost) in seen {
        assert_eq!(c.cost(&card), cost);
    }
}

#[test]
fn confused_leaves_an_x_cost_card_at_x() {
    // The roll is made, but `CardEnergyCost.GetWithModifiers` returns an X card's base.
    let deck = [("WHIRLWIND", 0); 30];
    let mut c = build(&deck, fresh(&["FAKE_SNECKO_EYE"]), RoomKind::Monster);
    c.start_turn();
    assert!(hand_costs(&c).iter().all(|cost| *cost == Cost::X));
}

const BARRICADE: &str = "BARRICADE_POWER";
const STRENGTH: &str = "STRENGTH_POWER";
const DEXTERITY: &str = "DEXTERITY_POWER";

/// The energy at the start of each of the next `n` turns, ending every turn without playing.
fn energy_at_turn_starts(relics: &[&str], n: usize) -> Vec<u32> {
    let mut c = fight_of(relics);
    let mut seen = vec![c.energy()];
    for _ in 1..n {
        next_turn(&mut c);
        seen.push(c.energy());
    }
    seen
}

#[test]
fn sai_gives_unpowered_block_at_the_start_of_every_turn() {
    // `Sai.AfterSideTurnStart`: `BlockVar(7m, ValueProp.Unpowered)`.
    let block = var("SAI", "Block") as u32;
    let mut c = fight_of(&["SAI"]);
    assert_eq!(c.block(), block);
    next_turn(&mut c);
    assert_eq!(
        c.block(),
        block,
        "the old block is cleared first, not added to"
    );
}

#[test]
fn fake_orichalcum_gives_block_when_the_turn_ends_with_none() {
    // `FakeOrichalcum.BeforeSideTurnEndVeryEarly` arms on 0 block, `BeforeSideTurnEnd` pays.
    let block = var("FAKE_ORICHALCUM", "Block") as u32;
    let mut c = fight_of(&["FAKE_ORICHALCUM"]);
    c.apply_player_power(BARRICADE, 1);
    next_turn(&mut c);
    assert_eq!(c.block(), block);
}

#[test]
fn fake_orichalcum_gives_nothing_when_the_player_has_block_at_the_turn_end() {
    let defends = [("DEFEND_IRONCLAD", 0); 30];
    let mut c = build(&defends, fresh(&["FAKE_ORICHALCUM"]), RoomKind::Monster);
    c.start_turn();
    c.apply_player_power(BARRICADE, 1);
    c.play(0, None).unwrap();
    let blocked = c.block();
    assert!(blocked > 0);
    next_turn(&mut c);
    assert_eq!(c.block(), blocked);
}

#[test]
fn both_orichalcums_arm_separately() {
    let mut c = fight_of(&["ORICHALCUM", "FAKE_ORICHALCUM"]);
    c.apply_player_power(BARRICADE, 1);
    next_turn(&mut c);
    assert_eq!(
        c.block(),
        (var("ORICHALCUM", "Block") + var("FAKE_ORICHALCUM", "Block")) as u32
    );
}

#[test]
fn fake_happy_flower_gives_energy_every_fifth_turn() {
    // `FakeHappyFlower.AfterSideTurnStart`: `TurnsSeen = (TurnsSeen + 1) % Turns`, energy at 0.
    let extra = var("FAKE_HAPPY_FLOWER", "Energy") as u32;
    assert_eq!(
        energy_at_turn_starts(&["FAKE_HAPPY_FLOWER"], 5),
        [3, 3, 3, 3, 3 + extra]
    );
}

#[test]
fn paels_tears_gives_energy_after_a_turn_that_ended_with_some_left() {
    // `PaelsTears.BeforeSideTurnEnd` notes leftover energy, `AfterSideTurnStart` pays for it.
    let extra = var("PAELS_TEARS", "Energy") as u32;
    let mut c = fight_of(&["PAELS_TEARS"]);
    assert_eq!(c.energy(), 3, "nothing is remembered on turn 1");
    next_turn(&mut c);
    assert_eq!(c.energy(), 3 + extra);
    for _ in 0..3 + extra {
        c.play(0, Some(0)).unwrap();
    }
    assert_eq!(c.energy(), 0);
    next_turn(&mut c);
    assert_eq!(c.energy(), 3, "all energy was spent, so no gift");
}

#[test]
fn sparkling_rouge_gives_strength_and_dexterity_on_turn_three_only() {
    // `SparklingRouge.AfterBlockCleared`: turn 3.
    let mut c = fight_of(&["SPARKLING_ROUGE"]);
    next_turn(&mut c);
    assert_eq!(c.player().power(STRENGTH), 0);
    next_turn(&mut c);
    assert_eq!(
        c.player().power(STRENGTH),
        var("SPARKLING_ROUGE", "StrengthPower")
    );
    assert_eq!(
        c.player().power(DEXTERITY),
        var("SPARKLING_ROUGE", "DexterityPower")
    );
    next_turn(&mut c);
    assert_eq!(
        c.player().power(STRENGTH),
        var("SPARKLING_ROUGE", "StrengthPower")
    );
}

#[test]
fn runic_pyramid_keeps_the_hand_but_ethereal_cards_still_exhaust() {
    // `RunicPyramid.ShouldFlush` is false; Ethereal is handled before the flush.
    let mut deck = vec![("DAZED", 0); 8];
    deck.extend([("STRIKE_IRONCLAD", 0); 22]);
    let mut c = build(&deck, fresh(&["RUNIC_PYRAMID"]), RoomKind::Monster);
    c.start_turn();
    let ids = |c: &Combat, k| c.pile_ids(k).iter().filter(|i| **i == "DAZED").count();
    let dazed = ids(&c, PileKind::Hand);
    let kept = hand(&c) - dazed;
    next_turn(&mut c);
    assert_eq!(ids(&c, PileKind::Exhaust), dazed);
    assert!(
        hand(&c) >= kept,
        "the non-Ethereal cards stayed in the hand"
    );
    assert_eq!(c.pile(PileKind::Discard).len(), 0, "nothing was flushed");
}

fn card_db() -> CardDb {
    CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap()
}

fn count_in(c: &Combat, kind: PileKind, id: &str) -> usize {
    c.pile_ids(kind).iter().filter(|i| **i == id).count()
}

#[test]
fn radiant_pearl_adds_luminesce_to_the_first_hand_and_it_is_retained() {
    // `RadiantPearl.BeforeHandDraw` on turn 1; Luminesce has Retain, so it stays in the hand.
    let mut c = fight_of(&["RADIANT_PEARL"]);
    let cards = var("RADIANT_PEARL", "Cards") as usize;
    assert_eq!(hand(&c), 5 + cards);
    assert_eq!(count_in(&c, PileKind::Hand, "LUMINESCE"), cards);
    next_turn(&mut c);
    assert_eq!(
        count_in(&c, PileKind::Hand, "LUMINESCE"),
        cards,
        "kept, none added"
    );
    assert_eq!(hand(&c), 5 + cards);
}

#[test]
fn jeweled_mask_moves_one_power_to_the_hand_for_free_this_turn_only() {
    // `JeweledMask.BeforeHandDraw` on turn 1: `SetToFreeThisTurn`, then into the hand.
    let mut deck = vec![("INFLAME", 0); 5];
    deck.extend([("STRIKE_IRONCLAD", 0); 25]);
    let mut c = build(&deck, fresh(&["JEWELED_MASK"]), RoomKind::Monster);
    c.start_turn();
    assert_eq!(hand(&c), 6);
    let free: Vec<_> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .filter(|card| c.cost(card) == Cost::Energy(0))
        .copied()
        .collect();
    assert_eq!(free.len(), 1);
    assert_eq!(
        c.pile_ids(PileKind::Hand)[0],
        "INFLAME",
        "it is put in before the draw"
    );
    next_turn(&mut c);
    assert_eq!(c.cost(&free[0]), Cost::Energy(1), "free this turn only");
    assert_eq!(hand(&c), 5, "turn 2 gets no Power");
}

#[test]
fn jeweled_mask_does_nothing_without_a_power_in_the_draw_pile() {
    let c = fight_of(&["JEWELED_MASK"]);
    assert_eq!(hand(&c), 5);
}

#[test]
fn crossbow_adds_a_free_attack_to_the_hand_every_turn() {
    // `Crossbow.AfterSideTurnStart`: one distinct Attack of the pool, free this turn.
    let db = card_db();
    let mut c = fight_of(&["CROSSBOW"]);
    for _ in 0..2 {
        assert_eq!(hand(&c), 6);
        let last = *c.pile(PileKind::Hand).cards().last().unwrap();
        assert_eq!(db.def(last.def).card_type, sts2_sim::card::CardType::Attack);
        assert_eq!(c.cost(&last), Cost::Energy(0));
        next_turn(&mut c);
    }
}

#[test]
fn crossbow_rolls_the_same_attacks_for_the_same_seed() {
    let first = fight_of(&["CROSSBOW"])
        .pile_ids(PileKind::Hand)
        .last()
        .map(|s| s.to_string());
    let second = fight_of(&["CROSSBOW"])
        .pile_ids(PileKind::Hand)
        .last()
        .map(|s| s.to_string());
    assert_eq!(first, second);
}

use sts2_sim::combat::{ChoiceKind, PlayOutcome};

#[test]
fn mr_struggles_hurts_every_enemy_for_the_turn_number() {
    // `MrStruggles.AfterPlayerTurnStart`: `TurnNumber` unpowered damage, every turn.
    let mut c = fight_of(&["MR_STRUGGLES"]);
    assert_eq!(c.enemies()[0].hp, 1000 - 1);
    next_turn(&mut c);
    assert_eq!(c.enemies()[0].hp, 1000 - 1 - 2);
}

#[test]
fn choices_paradox_offers_retained_cards_and_the_pick_stays_in_the_hand() {
    // `ChoicesParadox.AfterPlayerTurnStart` on turn 1: `Cards` distinct cards, each Retained.
    let mut c = build(&DECK, fresh(&["CHOICES_PARADOX"]), RoomKind::Monster);
    c.start_turn();
    let choice = c.pending_choice().expect("the relic asks").clone();
    assert_eq!(choice.kind, ChoiceKind::ChooseGeneratedCard);
    assert_eq!(
        choice.options.len(),
        var("CHOICES_PARADOX", "Cards") as usize
    );
    let offered_ids: std::collections::BTreeSet<_> =
        c.offered_cards().iter().map(|card| card.def).collect();
    assert_eq!(
        offered_ids.len(),
        choice.options.len(),
        "the cards are distinct"
    );
    let pick = choice.options[0];
    let picked = *c
        .offered_cards()
        .iter()
        .find(|card| card.uid == pick)
        .unwrap();
    c.choose(&[pick]).unwrap();
    assert_eq!(hand(&c), 6);
    assert!(c.pile(PileKind::Hand).cards().contains(&picked));
    next_turn(&mut c);
    assert!(
        c.pile(PileKind::Hand).cards().contains(&picked),
        "Retain, added by the relic, keeps it through the turn end"
    );
}

#[test]
fn toasty_mittens_asks_which_card_to_exhaust_then_gives_strength() {
    // `ToastyMittens.AfterPlayerTurnStart`: `FromHand` exhaust, then Strength.
    let mut c = build(&DECK, fresh(&["TOASTY_MITTENS"]), RoomKind::Monster);
    c.start_turn();
    let choice = c.pending_choice().expect("asks").clone();
    assert_eq!(choice.kind, ChoiceKind::ExhaustFromHand);
    assert_eq!(
        c.player().power(STRENGTH),
        0,
        "Strength comes after the pick"
    );
    c.choose(&[choice.options[0]]).unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 1);
    assert_eq!(hand(&c), 4);
    assert_eq!(
        c.player().power(STRENGTH),
        var("TOASTY_MITTENS", "StrengthPower")
    );
}

#[test]
fn toasty_mittens_asks_again_on_turn_two_through_end_turn() {
    // The `end_turn` route into a turn-start choice: the frame loop runs the turn start.
    let mut c = build(&DECK, fresh(&["TOASTY_MITTENS"]), RoomKind::Monster);
    c.start_turn();
    let first = c.pending_choice().unwrap().options[0];
    c.choose(&[first]).unwrap();
    let outcome = c.end_turn().unwrap();
    let PlayOutcome::NeedsChoice(choice) = outcome else {
        panic!("turn 2 asks too");
    };
    assert_eq!(choice.kind, ChoiceKind::ExhaustFromHand);
    assert_eq!(c.player().power(STRENGTH), 1);
    c.choose(&[choice.options[0]]).unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 2);
    assert_eq!(c.player().power(STRENGTH), 2);
    assert!(c.pending_choice().is_none());
    // The turn is playable now.
    c.play(0, Some(0)).unwrap();
}

#[test]
fn toasty_mittens_takes_a_lone_hand_card_without_asking() {
    // `CardSelectCmd.FromHand` returns the only candidate when `list.Count <= MinSelect`.
    let mut c = build(
        &[("STRIKE_IRONCLAD", 0)],
        fresh(&["TOASTY_MITTENS"]),
        RoomKind::Monster,
    );
    c.start_turn();
    assert!(c.pending_choice().is_none());
    assert_eq!(c.pile(PileKind::Exhaust).len(), 1);
    assert_eq!(c.player().power(STRENGTH), 1);
}
