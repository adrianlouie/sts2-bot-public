//! Behaviour tests of step 4.3d4c: the potions that make cards, pick cards or rewrite the hand.
//! Expected numbers are worked out by hand from the decompiled classes named in each test
//! (`MegaCrit.Sts2.Core.Models.Potions`, `CardSelectCmd`, `CardPileCmd`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind;
use sts2_sim::potion::{PotionDb, PotionEffectDb};
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight of `deck` against one enemy of `enemy_hp`, with the potions in the belt and `relics`
/// held, and turn 1 begun. The player has 80 HP; the run seed is 1.
fn fight_with(deck: &[(&str, u8)], belt: &[&str], relics: &[&str], enemy_hp: u32) -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let potions = PotionDb::load(&root().join("../data/v0.111.1/potions.json")).unwrap();
    let fx = PotionEffectDb::load(&root().join("effects/potions.toml"), &potions).unwrap();
    let relic_db = RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap();
    let mut setup = CombatSetup::with_dummy_enemy(deck);
    setup.enemies = vec![EnemySetup { hp: enemy_hp }];
    let slots = belt.iter().map(|p| Some(p.to_string())).collect();
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_potions(Arc::new(potions), Arc::new(fx), slots)
        .unwrap()
        .with_relics(Arc::new(relic_db), held)
        .unwrap();
    c.start_turn();
    c
}

/// Thirty Strikes, one 1000 HP enemy.
fn fight(belt: &[&str], relics: &[&str]) -> Combat {
    fight_with(&[("STRIKE_IRONCLAD", 0); 30], belt, relics, 1000)
}

fn hand(c: &Combat) -> usize {
    c.pile(PileKind::Hand).len()
}

// ---- Glowwater, Distilled Chaos, Orobic Acid: no new machinery ----

#[test]
fn glowwater_exhausts_the_hand_and_draws_ten() {
    // `GlowwaterPotion.OnUse`: every hand card is exhausted, then `Cards` (10) are drawn.
    let mut c = fight(&["GLOWWATER_POTION"], &[]);
    assert_eq!(hand(&c), 5);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.pile(PileKind::Exhaust).len(), 5);
    assert_eq!(hand(&c), 10);
    assert_eq!(c.pile(PileKind::Draw).len(), 15);
}

#[test]
fn distilled_chaos_plays_the_top_three_draw_cards_for_free() {
    // `DistilledChaos.OnUse`: `AutoPlayFromDrawPile(Repeat = 3, Top)`. Three Strikes, 6 each.
    let mut c = fight(&["DISTILLED_CHAOS"], &[]);
    let before = c.enemies()[0].hp;
    let energy = c.energy();
    c.use_potion(0, None).unwrap();
    assert_eq!(before - c.enemies()[0].hp, 18);
    assert_eq!(c.energy(), energy);
    assert_eq!(c.pile(PileKind::Draw).len(), 22);
    assert_eq!(c.pile(PileKind::Discard).len(), 3);
}

#[test]
fn distilled_chaos_checks_for_an_empty_hand_once_after_the_potion() {
    // `IsExecutingCardOrPotionEffect`: the auto-played cards end inside the potion, so only the
    // potion's own end checks the hand. Unceasing Top draws one card for the one check.
    let mut c = fight(&["DISTILLED_CHAOS"], &["UNCEASING_TOP"]);
    for _ in 0..5 {
        c.exhaust(0).unwrap();
    }
    assert_eq!(hand(&c), 0);
    c.use_potion(0, None).unwrap();
    assert_eq!(hand(&c), 1);
}

#[test]
fn orobic_acid_adds_a_free_attack_skill_and_power() {
    // `OrobicAcid.OnUse`: one of each type, rolled in that order, free this turn.
    let mut c = fight(&["OROBIC_ACID"], &[]);
    let hand_before = hand(&c);
    c.use_potion(0, None).unwrap();
    assert_eq!(hand(&c), hand_before + 3);
    let new: Vec<_> = c.pile(PileKind::Hand).cards()[hand_before..].to_vec();
    let db = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let types: Vec<_> = new.iter().map(|card| db.def(card.def).card_type).collect();
    use sts2_sim::card::CardType::{Attack, Power, Skill};
    assert_eq!(types, vec![Attack, Skill, Power]);
    for card in &new {
        assert_eq!(c.cost(card), sts2_sim::card::Cost::Energy(0));
    }
}

#[test]
fn a_potion_program_with_a_card_only_op_is_refused_at_load() {
    // A potion has no card, so `clone_self_to_discard` would hit `PlayCtx::card` at use time.
    let potions = PotionDb::load(&root().join("../data/v0.111.1/potions.json")).unwrap();
    let text = r#"
verified_against = "v0.111.1"
[potions.BLOCK_POTION]
source = "BlockPotion.OnUse"
effects = [ { op = "clone_self_to_discard" } ]
"#;
    assert!(PotionEffectDb::from_toml_str(text, &potions).is_err());
}

// ---- Attack, Skill, Power and Colorless Potion: a generated pick ----

use sts2_sim::card::{CardInstance, CardType, Cost};
use sts2_sim::combat::{ChoiceKind, PlayError, PlayOutcome};

fn cards() -> CardDb {
    CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap()
}

/// What the potion offers: its pool filtered to `card_type`, shuffled on a copy of the fight's
/// `combat_card_generation` stream, first three (`GetDistinctForCombat` and `TakeRandom`).
fn expected_offer(c: &Combat, pool: &str, card_type: Option<CardType>) -> Vec<String> {
    let db = cards();
    let mut list: Vec<_> = db
        .generation_pool(pool, &[])
        .unwrap()
        .into_iter()
        .filter(|i| card_type.is_none_or(|t| db.def(*i).card_type == t))
        .collect();
    c.card_generation_rng().clone().unstable_shuffle(&mut list);
    list.truncate(3);
    list.into_iter().map(|i| db.def(i).id.clone()).collect()
}

fn offered_ids(c: &Combat) -> Vec<String> {
    let db = cards();
    c.offered_cards()
        .iter()
        .map(|card| db.def(card.def).id.clone())
        .collect()
}

#[test]
fn attack_potion_offers_three_distinct_attacks_rolled_on_the_generation_stream() {
    // `AttackPotion.OnUse`: `GetDistinctForCombat(Attacks of the pool, 3, CombatCardGeneration)`.
    let mut c = fight(&["ATTACK_POTION"], &[]);
    let expected = expected_offer(&c, "IRONCLAD_CARD_POOL", Some(CardType::Attack));
    let outcome = c.use_potion(0, None).unwrap();
    let PlayOutcome::NeedsChoice(choice) = outcome else {
        panic!("the potion asks");
    };
    assert_eq!(choice.kind, ChoiceKind::ChooseFreeGeneratedCard);
    assert_eq!(choice.options.len(), 3);
    assert_eq!(offered_ids(&c), expected);
    let db = cards();
    for card in c.offered_cards() {
        assert_eq!(db.def(card.def).card_type, CardType::Attack);
    }
}

#[test]
fn skill_and_power_potions_offer_cards_of_their_type() {
    for (potion, ty) in [
        ("SKILL_POTION", CardType::Skill),
        ("POWER_POTION", CardType::Power),
    ] {
        let mut c = fight(&[potion], &[]);
        let expected = expected_offer(&c, "IRONCLAD_CARD_POOL", Some(ty));
        c.use_potion(0, None).unwrap();
        assert_eq!(offered_ids(&c), expected, "{potion}");
    }
}

#[test]
fn colorless_potion_offers_colorless_cards() {
    let mut c = fight(&["COLORLESS_POTION"], &[]);
    let expected = expected_offer(&c, "COLORLESS_CARD_POOL", None);
    c.use_potion(0, None).unwrap();
    assert_eq!(offered_ids(&c), expected);
    let db = cards();
    for card in c.offered_cards() {
        assert_eq!(db.def(card.def).pool, "COLORLESS_CARD_POOL");
    }
}

#[test]
fn the_picked_card_joins_the_hand_free_for_this_turn_only() {
    // `SetToFreeThisTurn` then `AddGeneratedCardToCombat(Hand)`; the cost comes back at turn end.
    let mut c = fight(&["ATTACK_POTION"], &[]);
    c.use_potion(0, None).unwrap();
    let pick: CardInstance = *c
        .offered_cards()
        .iter()
        .max_by_key(|card| match cards().stats(card).cost {
            Cost::Energy(n) => n,
            _ => 0,
        })
        .unwrap();
    let before = hand(&c);
    c.choose(&[pick.uid]).unwrap();
    assert_eq!(hand(&c), before + 1);
    assert!(c.offered_cards().is_empty());
    assert_eq!(c.cost(&pick), Cost::Energy(0));
    c.end_turn().unwrap();
    assert_eq!(c.cost(&pick), cards().stats(&pick).cost);
}

#[test]
fn skipping_the_pick_adds_nothing_and_drops_the_offer() {
    // `canSkip: true`: an empty answer is a pick of no card.
    let mut c = fight(&["POWER_POTION"], &[]);
    c.use_potion(0, None).unwrap();
    let before = hand(&c);
    assert!(matches!(c.choose(&[]).unwrap(), PlayOutcome::Done));
    assert_eq!(hand(&c), before);
    assert!(c.offered_cards().is_empty());
    assert!(c.pending_choice().is_none());
}

#[test]
fn two_picks_of_a_generated_offer_are_refused() {
    let mut c = fight(&["ATTACK_POTION"], &[]);
    c.use_potion(0, None).unwrap();
    let uids: Vec<u32> = c
        .offered_cards()
        .iter()
        .take(2)
        .map(|card| card.uid)
        .collect();
    assert_eq!(c.choose(&uids), Err(PlayError::InvalidChoice));
    assert!(c.pending_choice().is_some());
}

#[test]
fn a_generated_pick_goes_to_the_discard_pile_when_the_hand_is_full() {
    // `CardPileCmd.Add`: a full hand sends the card to the discard pile.
    let mut c = fight(&["SKILL_POTION"], &[]);
    c.draw(5);
    assert_eq!(hand(&c), 10);
    c.use_potion(0, None).unwrap();
    let pick = c.offered_cards()[0].uid;
    c.choose(&[pick]).unwrap();
    assert_eq!(hand(&c), 10);
    assert_eq!(c.pile(PileKind::Discard).len(), 1);
}

#[test]
fn a_potion_that_asks_finishes_after_the_answer() {
    // `OnUseWrapper` runs `AfterPotionUsed` once `OnUse` returns, so Reptile Trinket's Strength
    // arrives with the answer, not with the question, and a second potion waits for it.
    let mut c = fight(&["ATTACK_POTION", "BLOCK_POTION"], &["REPTILE_TRINKET"]);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.player().power("STRENGTH_POWER"), 0);
    assert_eq!(c.use_potion(1, None), Err(PlayError::ChoicePending));
    let pick = c.offered_cards()[0].uid;
    c.choose(&[pick]).unwrap();
    assert_eq!(c.player().power("STRENGTH_POWER"), 3);
}

// ---- Liquid Memories, Droplet of Precognition: a pile pick ----

#[test]
fn liquid_memories_with_an_empty_discard_pile_does_nothing() {
    // `FromCombatPile` returns no cards for an empty pile, so nothing is asked or moved.
    let mut c = fight(&["LIQUID_MEMORIES"], &[]);
    assert!(matches!(c.use_potion(0, None).unwrap(), PlayOutcome::Done));
    assert_eq!(hand(&c), 5);
    assert!(c.belt()[0].is_none());
}

#[test]
fn liquid_memories_takes_a_lone_discard_card_without_asking_and_makes_it_free() {
    // `num <= MinSelect` returns the pile as the pick; the card is free this turn.
    let mut c = fight(&["LIQUID_MEMORIES"], &[]);
    c.play(0, Some(0)).unwrap();
    let played = c.pile(PileKind::Discard).cards()[0];
    assert_eq!(hand(&c), 4);
    assert!(matches!(c.use_potion(0, None).unwrap(), PlayOutcome::Done));
    assert_eq!(hand(&c), 5);
    assert_eq!(c.pile(PileKind::Discard).len(), 0);
    assert_eq!(c.cost(&played), Cost::Energy(0));
    c.end_turn().unwrap();
    assert_eq!(c.cost(&played), Cost::Energy(1));
}

#[test]
fn liquid_memories_asks_which_of_several_discarded_cards() {
    let mut c = fight(&["LIQUID_MEMORIES"], &[]);
    c.play(0, Some(0)).unwrap();
    c.play(0, Some(0)).unwrap();
    let discard: Vec<u32> = c
        .pile(PileKind::Discard)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    let PlayOutcome::NeedsChoice(choice) = c.use_potion(0, None).unwrap() else {
        panic!("two candidates are asked");
    };
    assert_eq!(choice.kind, ChoiceKind::DiscardToHandFree);
    assert_eq!(choice.options, discard);
    c.choose(&[discard[1]]).unwrap();
    assert_eq!(hand(&c), 4);
    assert_eq!(c.pile(PileKind::Discard).cards()[0].uid, discard[0]);
}

#[test]
fn droplet_of_precognition_with_no_draw_pile_does_nothing() {
    let deck = [("STRIKE_IRONCLAD", 0); 5];
    let mut c = fight_with(&deck, &["DROPLET_OF_PRECOGNITION"], &[], 1000);
    assert!(matches!(c.use_potion(0, None).unwrap(), PlayOutcome::Done));
    assert_eq!(hand(&c), 5);
}

#[test]
fn droplet_of_precognition_offers_the_draw_pile_sorted_by_rarity_then_id() {
    // `FromCombatPile` sorts a draw pile `orderby c.Rarity, c.Id`; the pick keeps its cost.
    let deck = [
        ("STRIKE_IRONCLAD", 0),
        ("DEFEND_IRONCLAD", 0),
        ("BASH", 0),
        ("ANGER", 0),
        ("CLASH", 0),
        ("WHIRLWIND", 0),
        ("BLUDGEON", 0),
        ("POMMEL_STRIKE", 0),
        ("SHRUG_IT_OFF", 0),
        ("IRON_WAVE", 0),
        ("HEADBUTT", 0),
        ("BODY_SLAM", 0),
    ];
    let mut c = fight_with(&deck, &["DROPLET_OF_PRECOGNITION"], &[], 1000);
    let draw: Vec<CardInstance> = c.pile(PileKind::Draw).cards().to_vec();
    let PlayOutcome::NeedsChoice(choice) = c.use_potion(0, None).unwrap() else {
        panic!("several candidates are asked");
    };
    assert_eq!(choice.kind, ChoiceKind::DrawToHand);
    let db = cards();
    let key = |uid: &u32| {
        let card = draw
            .iter()
            .find(|x| x.uid == *uid)
            .expect("from the draw pile");
        let def = db.def(card.def);
        (def.rarity.order(), def.id.clone())
    };
    let keys: Vec<_> = choice.options.iter().map(key).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    let mut as_set = choice.options.clone();
    as_set.sort();
    let mut draw_uids: Vec<u32> = draw.iter().map(|x| x.uid).collect();
    draw_uids.sort();
    assert_eq!(as_set, draw_uids);
    // Pick the last one offered: it joins the hand and costs what it always did.
    let pick = *choice.options.last().unwrap();
    let card = *draw.iter().find(|x| x.uid == pick).unwrap();
    c.choose(&[pick]).unwrap();
    assert_eq!(hand(&c), 6);
    assert_eq!(c.cost(&card), db.stats(&card).cost);
}

// ---- Touch of Insanity ----

#[test]
fn touch_of_insanity_offers_only_cards_that_cost_energy_and_frees_the_pick_for_the_fight() {
    // `CostsEnergyOrStars`: Anger (0), Whirlwind (X) and Clumsy (no cost) are not offered.
    let deck = [
        ("STRIKE_IRONCLAD", 0),
        ("BASH", 0),
        ("ANGER", 0),
        ("WHIRLWIND", 0),
        ("CLUMSY", 0),
    ];
    let mut c = fight_with(&deck, &["TOUCH_OF_INSANITY"], &[], 1000);
    let db = cards();
    let PlayOutcome::NeedsChoice(choice) = c.use_potion(0, None).unwrap() else {
        panic!("two candidates are asked");
    };
    assert_eq!(choice.kind, ChoiceKind::FreeThisCombatFromHand);
    let ids: Vec<String> = choice
        .options
        .iter()
        .map(|uid| {
            let card = c
                .pile(PileKind::Hand)
                .cards()
                .iter()
                .find(|x| x.uid == *uid)
                .unwrap();
            db.def(card.def).id.clone()
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&"STRIKE_IRONCLAD".to_string()) && ids.contains(&"BASH".to_string()));
    let bash = *c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .find(|x| db.def(x.def).id == "BASH")
        .unwrap();
    c.choose(&[bash.uid]).unwrap();
    assert_eq!(c.cost(&bash), Cost::Energy(0));
    c.end_turn().unwrap();
    assert_eq!(
        c.cost(&bash),
        Cost::Energy(0),
        "free for the rest of the fight"
    );
}

#[test]
fn touch_of_insanity_takes_a_single_candidate_without_asking() {
    let deck = [("BASH", 0), ("ANGER", 0), ("CLUMSY", 0)];
    let mut c = fight_with(&deck, &["TOUCH_OF_INSANITY"], &[], 1000);
    assert!(matches!(c.use_potion(0, None).unwrap(), PlayOutcome::Done));
    let bash = *c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .find(|x| cards().def(x.def).id == "BASH")
        .unwrap();
    assert_eq!(c.cost(&bash), Cost::Energy(0));
}

// ---- Ashwater, Gambler's Brew: any number of hand cards ----

#[test]
fn ashwater_asks_even_for_a_one_card_hand() {
    // `min 0` makes `RequireManualConfirmation` true, so the single card is still a question.
    let mut c = fight_with(&[("STRIKE_IRONCLAD", 0)], &["ASHWATER"], &[], 1000);
    let PlayOutcome::NeedsChoice(choice) = c.use_potion(0, None).unwrap() else {
        panic!("a one-card hand is asked");
    };
    assert_eq!(choice.kind, ChoiceKind::ExhaustAnyFromHand);
    assert_eq!(choice.options.len(), 1);
}

#[test]
fn ashwater_with_an_empty_hand_asks_nothing() {
    let mut c = fight(&["ASHWATER"], &[]);
    for _ in 0..5 {
        c.exhaust(0).unwrap();
    }
    assert!(matches!(c.use_potion(0, None).unwrap(), PlayOutcome::Done));
}

#[test]
fn ashwater_exhausts_exactly_the_cards_picked_in_hand_order() {
    let mut c = fight(&["ASHWATER"], &[]);
    let hand_uids: Vec<u32> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    c.use_potion(0, None).unwrap();
    c.choose(&[hand_uids[3], hand_uids[1]]).unwrap();
    let exhausted: Vec<u32> = c
        .pile(PileKind::Exhaust)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    assert_eq!(exhausted, vec![hand_uids[1], hand_uids[3]]);
    assert_eq!(hand(&c), 3);
}

#[test]
fn ashwater_may_exhaust_nothing() {
    let mut c = fight(&["ASHWATER"], &[]);
    c.use_potion(0, None).unwrap();
    assert!(matches!(c.choose(&[]).unwrap(), PlayOutcome::Done));
    assert_eq!(hand(&c), 5);
    assert_eq!(c.pile(PileKind::Exhaust).len(), 0);
}

#[test]
fn gamblers_brew_discards_the_picks_and_draws_as_many() {
    // `CardCmd.DiscardAndDraw(list, list.Count)`.
    let mut c = fight(&["GAMBLERS_BREW"], &[]);
    let hand_uids: Vec<u32> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    let draw_before = c.pile(PileKind::Draw).len();
    c.use_potion(0, None).unwrap();
    c.choose(&hand_uids[..3]).unwrap();
    assert_eq!(hand(&c), 5);
    assert_eq!(c.pile(PileKind::Discard).len(), 3);
    assert_eq!(c.pile(PileKind::Draw).len(), draw_before - 3);
}

#[test]
fn gamblers_brew_may_discard_nothing() {
    let mut c = fight(&["GAMBLERS_BREW"], &[]);
    c.use_potion(0, None).unwrap();
    c.choose(&[]).unwrap();
    assert_eq!(hand(&c), 5);
    assert_eq!(c.pile(PileKind::Discard).len(), 0);
}

// ---- Bottled Potential, Snecko Oil, Soldier's Stew ----

use sts2_sim::rng::Rng;

fn uids(c: &Combat, kind: PileKind) -> Vec<u32> {
    c.pile(kind).cards().iter().map(|x| x.uid).collect()
}

#[test]
fn bottled_potential_reshuffles_the_hand_into_the_draw_pile_and_draws_five() {
    // `BottledPotential.OnUse`: `Add(hand, Draw)` at the bottom, `Shuffle` (the discard pile joins,
    // here empty, and the shuffle runs anyway), `Draw(Cards = 5)`.
    let mut c = fight(&["BOTTLED_POTENTIAL"], &[]);
    let mut all: Vec<CardInstance> = c.pile(PileKind::Draw).cards().to_vec();
    all.extend_from_slice(c.pile(PileKind::Hand).cards());
    let mut rng = c.shuffle_rng().clone();
    // Ties break as the game's `List.Sort` leaves them, not by uid (`CardModel.CompareTo`).
    rng.stable_shuffle_by(&mut all, |a, b| (a.def, a.upgrade).cmp(&(b.def, b.upgrade)));
    c.use_potion(0, None).unwrap();
    let expected: Vec<u32> = all.iter().map(|x| x.uid).collect();
    assert_eq!(uids(&c, PileKind::Hand), expected[..5]);
    assert_eq!(uids(&c, PileKind::Draw), expected[5..]);
}

#[test]
fn bottled_potential_mixes_the_discard_pile_in() {
    let mut c = fight(&["BOTTLED_POTENTIAL"], &[]);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.pile(PileKind::Discard).len(), 1);
    c.use_potion(0, None).unwrap();
    assert_eq!(c.pile(PileKind::Discard).len(), 0);
    assert_eq!(hand(&c), 5);
    assert_eq!(c.pile(PileKind::Draw).len(), 25);
}

#[test]
fn snecko_oil_draws_then_randomizes_each_costed_hand_card_in_hand_order() {
    // `SneckoOil.OnUse`: `Draw(7)`, then `CombatEnergyCosts.NextInt(4)` for each hand card that is
    // not X and has a cost, as `SetThisTurnOrUntilPlayed`.
    let mut deck = vec![("STRIKE_IRONCLAD", 0); 6];
    deck.extend([("BASH", 0), ("BASH", 0)]);
    deck.extend([("ANGER", 0), ("ANGER", 0)]);
    deck.extend([("WHIRLWIND", 0), ("WHIRLWIND", 0)]);
    deck.extend([("CLUMSY", 0), ("CLUMSY", 0)]);
    let mut c = fight_with(&deck, &["SNECKO_OIL"], &[], 1000);
    c.use_potion(0, None).unwrap();
    assert_eq!(hand(&c), 10);
    let db = cards();
    let mut rng: Rng = CombatRngs::from_run_seed(1).energy_costs;
    let hand_cards: Vec<CardInstance> = c.pile(PileKind::Hand).cards().to_vec();
    for card in &hand_cards {
        match db.stats(card).cost {
            Cost::Energy(_) => {
                let rolled = rng.next_int(4) as u32;
                assert_eq!(
                    c.cost(card),
                    Cost::Energy(rolled),
                    "{}",
                    db.def(card.def).id
                );
            }
            other => assert_eq!(c.cost(card), other, "{}", db.def(card.def).id),
        }
    }
    c.end_turn().unwrap();
    for card in &hand_cards {
        assert_eq!(
            c.cost(card),
            db.stats(card).cost,
            "the costs wear off at turn end"
        );
    }
}

#[test]
fn soldiers_stew_makes_every_strike_play_twice_in_every_pile() {
    // `SoldiersStew.OnUse`: `BaseReplayCount++` on every Strike of `AllCards`. Two passes of
    // Strike's 6 damage; the draw pile's Strikes have it too once they reach the hand.
    let mut c = fight(&["SOLDIERS_STEW"], &[]);
    c.use_potion(0, None).unwrap();
    let before = c.enemies()[0].hp;
    c.play(0, Some(0)).unwrap();
    assert_eq!(before - c.enemies()[0].hp, 12);
    c.end_turn().unwrap();
    let before = c.enemies()[0].hp;
    c.play(0, Some(0)).unwrap();
    assert_eq!(before - c.enemies()[0].hp, 12);
}

#[test]
fn a_second_soldiers_stew_makes_it_three_passes() {
    let mut c = fight(&["SOLDIERS_STEW", "SOLDIERS_STEW"], &[]);
    c.use_potion(0, None).unwrap();
    c.use_potion(1, None).unwrap();
    let before = c.enemies()[0].hp;
    c.play(0, Some(0)).unwrap();
    assert_eq!(before - c.enemies()[0].hp, 18);
}

#[test]
fn soldiers_stew_leaves_other_cards_alone() {
    let mut deck = vec![("STRIKE_IRONCLAD", 0); 15];
    deck.extend([("DEFEND_IRONCLAD", 0); 15]);
    let mut c = fight_with(&deck, &["SOLDIERS_STEW"], &[], 1000);
    c.use_potion(0, None).unwrap();
    let db = cards();
    let defend = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .position(|x| db.def(x.def).id == "DEFEND_IRONCLAD")
        .expect("seed 1 deals a Defend into the first hand");
    c.play(defend, None).unwrap();
    assert_eq!(c.player().block, 5);
}

#[test]
fn soldiers_stew_with_no_strike_in_the_fight_does_nothing() {
    let mut c = fight_with(&[("DEFEND_IRONCLAD", 0); 8], &["SOLDIERS_STEW"], &[], 1000);
    assert!(matches!(c.use_potion(0, None).unwrap(), PlayOutcome::Done));
    c.play(0, None).unwrap();
    assert_eq!(c.player().block, 5);
}
