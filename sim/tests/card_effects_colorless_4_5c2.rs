//! Step 4.5c2: the colorless cards a live Ironclad run met so far (a shop sold Ultimate Strike).
//! Expected numbers come from the decompiled classes named in each test. The rest of the colorless
//! pool is 4.7.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, TargetType};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState, PlayOutcome};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{Discard, Hand};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight against one 100 HP enemy with ten Strikes in the deck, turn 1 started, 10 energy, and
/// the Ironclad and colorless effect files loaded.
fn fight() -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load_all(
        &[
            &root().join("effects/ironclad.toml"),
            &root().join("effects/colorless.toml"),
        ],
        &cards,
    )
    .unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let setup = CombatSetup {
        deck: &deck,
        player_hp: 80,
        enemies: vec![EnemySetup { hp: 100 }],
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
    c
}

/// Puts a new card at the end of the hand and plays it at enemy 0.
fn play_new(c: &mut Combat, id: &str, upgrade: u8) {
    let card = c.make_card(id, upgrade).unwrap();
    c.add_to_hand(card);
    let index = c.pile(Hand).len() - 1;
    let target = (c.db().def(card.def).target == TargetType::AnyEnemy).then_some(0);
    c.play(index, target).unwrap();
}

#[test]
fn ultimate_strike_deals_14_and_20_upgraded() {
    // `UltimateStrike.OnPlay`: `DamageCmd.Attack(Damage)`; `OnUpgrade` adds 6.
    let mut c = fight();
    play_new(&mut c, "ULTIMATE_STRIKE", 0);
    assert_eq!(c.enemies()[0].hp, 86);
    let mut c = fight();
    play_new(&mut c, "ULTIMATE_STRIKE", 1);
    assert_eq!(c.enemies()[0].hp, 80);
}

#[test]
fn ultimate_strike_counts_as_a_strike_for_perfected_strike() {
    // The Strike tag: 10 Strikes, the Perfected Strike itself and an Ultimate Strike are 12 cards,
    // so the hit is 6 + 2 * 12.
    let mut c = fight();
    let extra = c.make_card("ULTIMATE_STRIKE", 0).unwrap();
    c.add_to_hand(extra);
    play_new(&mut c, "PERFECTED_STRIKE", 0);
    assert_eq!(c.enemies()[0].hp, 70);
}

#[test]
fn the_gambit_gives_block_and_kills_its_owner_when_an_attack_gets_through() {
    // `TheGambit.OnPlay`: 50 Block, then `TheGambitPower`; its `AfterDamageReceived` kills the
    // owner after a powered attack with unblocked damage (`result.UnblockedDamage > 0`).
    let mut c = fight();
    play_new(&mut c, "THE_GAMBIT", 0);
    assert_eq!(c.block(), 50);
    assert_eq!(c.player().power("THE_GAMBIT_POWER"), 1);
    c.enemy_attack(0, 20, 1);
    assert_eq!(c.player().power("THE_GAMBIT_POWER"), 1, "block took it all");
    assert_eq!(c.state(), FightState::Ongoing);
    c.enemy_attack(0, 40, 1);
    assert_eq!(c.state(), FightState::Lost, "10 got through the block");
}

#[test]
fn an_upgraded_gambit_gives_75_block() {
    let mut c = fight();
    play_new(&mut c, "THE_GAMBIT", 1);
    assert_eq!(c.block(), 75);
}

/// Fills the discard pile with the named cards, in that order.
fn discard(c: &mut Combat, ids: &[&str]) {
    let cards = ids.iter().map(|id| c.make_card(id, 0).unwrap()).collect();
    c.replace_pile(Discard, cards);
}

fn hand_ids(c: &Combat) -> Vec<String> {
    c.pile(Hand)
        .cards()
        .iter()
        .map(|card| c.db().def(card.def).id.clone())
        .collect()
}

#[test]
fn neows_fury_hits_for_10_and_takes_up_to_two_discarded_cards_into_the_hand() {
    // `NeowsFury.OnPlay`: `Attack(Damage)`, then `FromCombatPile(discard, min 0, max Cards)` and
    // `CardPileCmd.Add(Hand)`; Damage 10 and Cards 2 (14 and 3 upgraded).
    let mut c = fight();
    c.replace_pile(Hand, Vec::new());
    discard(&mut c, &["BASH", "ANGER", "CLASH"]);
    let fury = c.make_card("NEOWS_FURY", 0).unwrap();
    c.add_to_hand(fury);
    let PlayOutcome::NeedsChoice(choice) = c.play(0, Some(0)).unwrap() else {
        panic!("a discard pile with cards must ask");
    };
    assert_eq!(c.enemies()[0].hp, 90);
    assert_eq!(choice.options.len(), 3);
    assert!(!choice.single_pick());
    let (a, b, third) = (choice.options[2], choice.options[0], choice.options[1]);
    assert!(
        c.choose(&[a, b, third]).is_err(),
        "three is over the limit of two"
    );
    c.choose(&[a, b]).unwrap();
    assert_eq!(hand_ids(&c), ["CLASH", "BASH"], "in the order picked");
    assert_eq!(c.pile(Discard).len(), 1);
    assert_eq!(
        c.pile(sts2_sim::pile::PileKind::Exhaust).len(),
        1,
        "Neow's Fury exhausts"
    );
}

#[test]
fn neows_fury_may_take_nothing_and_asks_nothing_of_an_empty_discard_pile() {
    let mut c = fight();
    c.replace_pile(Hand, Vec::new());
    discard(&mut c, &["BASH"]);
    let fury = c.make_card("NEOWS_FURY", 0).unwrap();
    c.add_to_hand(fury);
    assert!(
        matches!(c.play(0, Some(0)).unwrap(), PlayOutcome::NeedsChoice(_)),
        "min 0 asks for one card too"
    );
    c.choose(&[]).unwrap();
    assert_eq!(c.pile(Discard).len(), 1);
    let mut c = fight();
    c.replace_pile(Hand, Vec::new());
    discard(&mut c, &[]);
    let fury = c.make_card("NEOWS_FURY", 0).unwrap();
    c.add_to_hand(fury);
    assert_eq!(c.play(0, Some(0)).unwrap(), PlayOutcome::Done);
}

#[test]
fn neows_fury_takes_only_as_many_cards_as_the_hand_has_room_for() {
    // `Math.Min(Cards, MaxCardsInHand - hand size)`: with 9 cards in hand after the play, one fits.
    let mut c = fight();
    c.replace_pile(Hand, Vec::new());
    for _ in 0..9 {
        let strike = c.make_card("STRIKE_IRONCLAD", 0).unwrap();
        c.add_to_hand(strike);
    }
    discard(&mut c, &["BASH", "ANGER"]);
    let fury = c.make_card("NEOWS_FURY", 1).unwrap();
    c.add_to_hand(fury);
    let PlayOutcome::NeedsChoice(choice) = c.play(9, Some(0)).unwrap() else {
        panic!("asks");
    };
    assert!(
        choice.single_pick(),
        "an upgraded Fury (3) is held to the 1 free slot"
    );
    assert_eq!(c.enemies()[0].hp, 86, "14 damage upgraded");
}
