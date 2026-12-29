//! Behaviour tests of step 4.3e: enchantments in combat. Expected numbers are worked out by hand
//! from the decompiled classes named in each test (`Models/Enchantments`, `EnchantmentModel`,
//! `Hook.ModifyDamage`, `Hook.ModifyBlock`, `CardModel.OnPlayWrapper`).

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, CardInstance, Cost};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, FightState};
use sts2_sim::effect::EffectDb;
use sts2_sim::enchantment::{Enchanted, EnchantmentDb, EnchantmentDbError};
use sts2_sim::pile::PileKind;
use sts2_sim::power::PowerDb;
use sts2_sim::relic::{RelicDb, RelicInstance};
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn enchantment_db() -> Arc<EnchantmentDb> {
    Arc::new(EnchantmentDb::load(&root().join("../data/v0.111.1/enchantments.json")).unwrap())
}

fn enchanted(uid: u32, id: &str, amount: i32) -> Enchanted {
    Enchanted {
        uid,
        id: id.to_string(),
        amount,
    }
}

/// Where each kind of card sits in the test deck (a card's uid is its deck index).
const STRIKE: u32 = 0;
const DEFEND: u32 = 10;
const IMPERVIOUS: u32 = 20;
const THUNDERCLAP: u32 = 30;
const ANGER: u32 = 32;
const PRIMAL_FORCE: u32 = 34;

/// The test deck: ten Strikes, ten Defends, ten Impervious (an Exhaust card), two Thunderclaps (which
/// hit every enemy), two Anger (which clones itself) and two Primal Force (which transforms Attacks).
fn deck() -> Vec<(&'static str, u8)> {
    let mut deck = vec![("STRIKE_IRONCLAD", 0); 10];
    deck.extend([("DEFEND_IRONCLAD", 0); 10]);
    deck.extend([("IMPERVIOUS", 0); 10]);
    deck.extend([("THUNDERCLAP", 0); 2]);
    deck.extend([("ANGER", 0); 2]);
    deck.extend([("PRIMAL_FORCE", 0); 2]);
    deck
}

/// A fight of the test deck against one 1000 HP dummy, with the given cards enchanted and relics
/// held, before the first turn.
fn build_with(enchanted: &[Enchanted], relics: &[&str]) -> Result<Combat, EnchantmentDbError> {
    build_full(enchanted, relics, 1)
}

/// As [`build_with`], against `enemies` dummies of 1000 HP.
fn build_full(
    enchanted: &[Enchanted],
    relics: &[&str],
    enemies: usize,
) -> Result<Combat, EnchantmentDbError> {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let powers = PowerDb::load(&root().join("../data/v0.111.1/powers.json")).unwrap();
    let relic_db = RelicDb::load(&root().join("../data/v0.111.1/relics.json")).unwrap();
    let deck = deck();
    let mut setup = CombatSetup::with_dummy_enemy(&deck);
    setup.enemies = vec![EnemySetup { hp: 1000 }; enemies];
    let held = relics.iter().map(|id| RelicInstance::new(id)).collect();
    Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(1))
        .unwrap()
        .with_effects(Arc::new(effects))
        .with_powers(Arc::new(powers))
        .unwrap()
        .with_relics(Arc::new(relic_db), held)
        .unwrap()
        .with_enchantments(enchantment_db(), enchanted)
}

fn build(enchanted: &[Enchanted]) -> Result<Combat, EnchantmentDbError> {
    build_with(enchanted, &[])
}

/// A fight on turn 1 whose hand is exactly the card with this uid, the rest of the hand and the
/// draw pile left in the draw pile in their order. Energy is the turn's 3.
fn fight_with_in_hand(enchanted: &[Enchanted], relics: &[&str], uid: u32) -> Combat {
    let mut c = build_with(enchanted, relics).unwrap();
    c.start_turn();
    isolate(&mut c, uid);
    c
}

/// Moves the card with this uid to be the only card of the hand.
fn isolate(c: &mut Combat, uid: u32) {
    let all: Vec<CardInstance> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .chain(c.pile(PileKind::Draw).cards())
        .copied()
        .collect();
    let card = *all
        .iter()
        .find(|x| x.uid == uid)
        .expect("card is in the fight");
    let rest = all.into_iter().filter(|x| x.uid != uid).collect();
    c.replace_pile(PileKind::Hand, vec![card]);
    c.replace_pile(PileKind::Draw, rest);
}

fn enemy_hp(c: &Combat) -> u32 {
    c.enemies()[0].hp
}

/// Plays the only card of the hand at the dummy and returns the damage it took.
fn damage_of_the_play(c: &mut Combat) -> u32 {
    let before = enemy_hp(c);
    c.play(0, Some(0)).unwrap();
    before - enemy_hp(c)
}

// ---- setting the deck up ----

#[test]
fn an_enchanted_card_starts_the_fight_with_fresh_state() {
    // `CardModel.DeepCloneFields`: the fight's cards are clones of the deck's, and Status and
    // Momentum's ExtraDamage are only ever set during a fight.
    let c = build(&[enchanted(3, "SHARP", 4)]).unwrap();
    let e = c.enchantment(3).unwrap();
    assert_eq!(
        (e.id.as_str(), e.amount, e.disabled, e.extra),
        ("SHARP", 4, false, 0)
    );
    assert!(c.enchantment(4).is_none());
}

#[test]
fn an_unknown_enchantment_id_is_an_error() {
    let err = build(&[enchanted(0, "NOT_AN_ENCHANTMENT", 1)])
        .err()
        .unwrap();
    assert!(
        matches!(err, EnchantmentDbError::UnknownEnchantment(id) if id == "NOT_AN_ENCHANTMENT")
    );
}

#[test]
fn an_enchanted_card_outside_the_deck_is_an_error() {
    let err = build(&[enchanted(36, "SHARP", 1)]).err().unwrap();
    assert!(matches!(err, EnchantmentDbError::NotInDeck(36)));
}

#[test]
fn two_enchantments_on_one_card_are_an_error() {
    // `CardModel.EnchantInternal` holds one `Enchantment`.
    let err = build(&[enchanted(2, "SHARP", 1), enchanted(2, "NIMBLE", 1)])
        .err()
        .unwrap();
    assert!(matches!(err, EnchantmentDbError::Duplicate(2)));
}

#[test]
fn a_fight_without_enchantments_has_none() {
    let c = build(&[]).unwrap();
    assert!((0..36).all(|uid| c.enchantment(uid).is_none()));
}

// ---- damage: Hook.ModifyDamage, enchantment first ----

#[test]
fn sharp_adds_its_amount_to_a_powered_attack() {
    // `Sharp.EnchantDamageAdditive`: Strike 6 + 3.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "SHARP", 3)], &[], STRIKE);
    assert_eq!(damage_of_the_play(&mut c), 9);
}

#[test]
fn instinct_doubles_and_corrupted_multiplies_by_one_and_a_half() {
    // `Instinct.EnchantDamageMultiplicative` 2, `Corrupted.EnchantDamageMultiplicative` 1.5.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "INSTINCT", 1)], &[], STRIKE);
    assert_eq!(damage_of_the_play(&mut c), 12);
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "CORRUPTED", 1)], &[], STRIKE);
    assert_eq!(damage_of_the_play(&mut c), 9);
}

#[test]
fn tezcataras_ember_adds_its_damage_var_and_makes_the_card_free() {
    // `TezcatarasEmber`: `DamageVar(3m)` added to a powered attack; `OnEnchant` sets the cost to 0.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "TEZCATARAS_EMBER", 1)], &[], STRIKE);
    let card = c.pile(PileKind::Hand).cards()[0];
    assert_eq!(c.cost(&card), Cost::Energy(0));
    assert_eq!(damage_of_the_play(&mut c), 9);
    assert_eq!(c.energy(), 3);
}

#[test]
fn an_unenchanted_card_in_the_same_fight_is_untouched() {
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "SHARP", 3)], &[], STRIKE + 1);
    assert_eq!(damage_of_the_play(&mut c), 6);
}

#[test]
fn the_enchantment_runs_before_strength() {
    // Enchantments come first (`Hook.ModifyDamage`): Instinct doubles the 6, then Strength 2 adds,
    // so 14, not (6 + 2) * 2 = 16.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "INSTINCT", 1)], &[], STRIKE);
    c.apply_player_power("STRENGTH_POWER", 2);
    assert_eq!(damage_of_the_play(&mut c), 14);
}

#[test]
fn sharp_and_strength_both_add_before_vulnerable_multiplies() {
    // (6 + 3 + 2) * 1.5 = 16.5, which the hit truncates when it lands in HP.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "SHARP", 3)], &[], STRIKE);
    c.apply_player_power("STRENGTH_POWER", 2);
    c.apply_enemy_power(0, "VULNERABLE_POWER", 1);
    assert_eq!(damage_of_the_play(&mut c), 16);
}

#[test]
fn mystic_lighter_adds_nine_to_an_enchanted_attack_whatever_the_enchantment() {
    // `MysticLighter.ModifyDamageAdditive`: any enchantment counts. Steady changes no damage.
    let mut c = fight_with_in_hand(
        &[enchanted(STRIKE, "STEADY", 1)],
        &["MYSTIC_LIGHTER"],
        STRIKE,
    );
    assert_eq!(damage_of_the_play(&mut c), 15);
}

#[test]
fn mystic_lighter_leaves_an_unenchanted_attack_alone() {
    let mut c = fight_with_in_hand(
        &[enchanted(STRIKE, "STEADY", 1)],
        &["MYSTIC_LIGHTER"],
        STRIKE + 1,
    );
    assert_eq!(damage_of_the_play(&mut c), 6);
}

#[test]
fn mystic_lighter_stacks_with_sharp_in_the_same_additive_pass() {
    // Sharp is the enchantment's own additive step (6 + 3), the relic adds in the listener pass.
    let mut c = fight_with_in_hand(
        &[enchanted(STRIKE, "SHARP", 3)],
        &["MYSTIC_LIGHTER"],
        STRIKE,
    );
    assert_eq!(damage_of_the_play(&mut c), 18);
}

// ---- block: Hook.ModifyBlock, enchantment first ----

fn block_of_the_play(c: &mut Combat) -> u32 {
    c.play(0, None).unwrap();
    c.player().block
}

#[test]
fn nimble_adds_its_amount_to_the_block_of_the_card() {
    // `Nimble.EnchantBlockAdditive`: Defend 5 + 2.
    let mut c = fight_with_in_hand(&[enchanted(DEFEND, "NIMBLE", 2)], &[], DEFEND);
    assert_eq!(block_of_the_play(&mut c), 7);
}

#[test]
fn goopy_adds_one_less_than_its_amount() {
    // `Goopy.EnchantBlockAdditive`: Amount - 1, so a fresh Goopy (Amount 1) adds nothing.
    let mut c = fight_with_in_hand(&[enchanted(DEFEND, "GOOPY", 1)], &[], DEFEND);
    assert_eq!(block_of_the_play(&mut c), 5);
    let mut c = fight_with_in_hand(&[enchanted(DEFEND, "GOOPY", 4)], &[], DEFEND);
    assert_eq!(block_of_the_play(&mut c), 8);
}

#[test]
fn nimble_block_is_then_changed_by_dexterity_and_frail() {
    // The enchantment is first: (5 + 2 + Dexterity 1) * 0.75 = 6.
    let mut c = fight_with_in_hand(&[enchanted(DEFEND, "NIMBLE", 2)], &[], DEFEND);
    c.apply_player_power("DEXTERITY_POWER", 1);
    c.apply_player_power("FRAIL_POWER", 1);
    assert_eq!(block_of_the_play(&mut c), 6);
}

// ---- extra plays: GeneratePlayCount ----

#[test]
fn spiral_plays_the_card_twice_for_one_energy() {
    // `Spiral.EnchantPlayCount`: + its `Times` var (1).
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "SPIRAL", 1)], &[], STRIKE);
    assert_eq!(damage_of_the_play(&mut c), 12);
    assert_eq!(c.energy(), 2);
}

#[test]
fn glam_plays_the_card_twice() {
    // `Glam.EnchantPlayCount`: + `Times` while it has not been used this combat.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "GLAM", 1)], &[], STRIKE);
    assert_eq!(damage_of_the_play(&mut c), 12);
}

// ---- keywords: OnEnchant ----

#[test]
fn steady_keeps_the_card_in_hand_at_the_end_of_the_turn() {
    // `Steady.OnEnchant` adds Retain.
    let mut c = build(&[enchanted(DEFEND, "STEADY", 1)]).unwrap();
    c.start_turn();
    isolate(&mut c, DEFEND);
    c.end_turn().unwrap();
    assert!(
        c.pile(PileKind::Hand)
            .cards()
            .iter()
            .any(|x| x.uid == DEFEND)
    );
}

#[test]
fn an_unenchanted_card_is_discarded_at_the_end_of_the_turn() {
    let mut c = build(&[enchanted(DEFEND, "STEADY", 1)]).unwrap();
    c.start_turn();
    isolate(&mut c, DEFEND + 1);
    c.end_turn().unwrap();
    assert!(
        !c.pile(PileKind::Hand)
            .cards()
            .iter()
            .any(|x| x.uid == DEFEND + 1)
    );
}

#[test]
fn royally_approved_makes_the_card_innate_and_retained() {
    // `RoyallyApproved.OnEnchant`: Innate and Retain. Innate puts it in the opening hand, whatever
    // the shuffle did (`CombatManager.cs:908-923`).
    for uid in [0, 11, 29] {
        let mut c = build(&[enchanted(uid, "ROYALLY_APPROVED", 1)]).unwrap();
        c.start_turn();
        assert!(
            c.pile(PileKind::Hand).cards().iter().any(|x| x.uid == uid),
            "card {uid} should open in the hand"
        );
        c.end_turn().unwrap();
        assert!(
            c.pile(PileKind::Hand).cards().iter().any(|x| x.uid == uid),
            "card {uid} should be retained"
        );
    }
}

#[test]
fn goopy_makes_a_defend_exhaust() {
    // `Goopy.OnEnchant` adds Exhaust.
    let mut c = fight_with_in_hand(&[enchanted(DEFEND, "GOOPY", 1)], &[], DEFEND);
    c.play(0, None).unwrap();
    assert_eq!(c.pile_ids(PileKind::Exhaust), ["DEFEND_IRONCLAD"]);
}

#[test]
fn souls_power_takes_exhaust_off_the_card() {
    // `SoulsPower.OnEnchant` removes the card's own Exhaust: Impervious is discarded.
    let mut c = fight_with_in_hand(&[enchanted(IMPERVIOUS, "SOULS_POWER", 1)], &[], IMPERVIOUS);
    c.play(0, None).unwrap();
    assert_eq!(c.pile_ids(PileKind::Discard), ["IMPERVIOUS"]);
    assert!(c.pile_ids(PileKind::Exhaust).is_empty());
}

#[test]
fn impervious_without_the_enchantment_still_exhausts() {
    let mut c = fight_with_in_hand(
        &[enchanted(IMPERVIOUS, "SOULS_POWER", 1)],
        &[],
        IMPERVIOUS + 1,
    );
    c.play(0, None).unwrap();
    assert_eq!(c.pile_ids(PileKind::Exhaust), ["IMPERVIOUS"]);
}

// ---- OnPlay: after the card's own, on every pass ----

#[test]
fn adroit_gains_block_after_the_attack_and_dexterity_applies() {
    // `Adroit.OnPlay`: `GainBlock(Block var = Amount, cardPlay)`, a card's `Move` block.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "ADROIT", 4)], &[], STRIKE);
    c.apply_player_power("DEXTERITY_POWER", 1);
    assert_eq!(damage_of_the_play(&mut c), 6);
    assert_eq!(c.player().block, 5);
}

#[test]
fn corrupted_costs_two_hp_for_an_unblockable_hit() {
    // `Corrupted.OnPlay`: 2 damage to its owner, Unblockable | Unpowered | Move.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "CORRUPTED", 1)], &[], STRIKE);
    c.player_mut().block = 10;
    assert_eq!(damage_of_the_play(&mut c), 9);
    assert_eq!((c.player().hp, c.player().block), (78, 10));
}

#[test]
fn corrupted_that_kills_the_player_stops_the_replay() {
    // `OnPlayWrapper` returns once the owner is dead: the second pass of Duplication never runs.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "CORRUPTED", 1)], &[], STRIKE);
    c.apply_player_power("DUPLICATION_POWER", 1);
    c.player_mut().hp = 2;
    assert_eq!(damage_of_the_play(&mut c), 9);
    assert_eq!(c.state(), FightState::Lost);
}

#[test]
fn inky_weakens_the_chosen_enemy() {
    // `Inky.OnPlay`: its `WeakPower` var (1) on the card's target.
    let mut c = build_full(&[enchanted(STRIKE, "INKY", 1)], &[], 2).unwrap();
    c.start_turn();
    isolate(&mut c, STRIKE);
    c.play(0, Some(1)).unwrap();
    assert_eq!(c.enemies()[1].power("WEAK_POWER"), 1);
    assert_eq!(c.enemies()[0].power("WEAK_POWER"), 0);
}

#[test]
fn inky_on_an_all_enemies_card_weakens_every_enemy() {
    // `Inky.OnPlay`: a card that does not target one enemy puts Weak on `HittableEnemies`.
    let mut c = build_full(&[enchanted(THUNDERCLAP, "INKY", 1)], &[], 2).unwrap();
    c.start_turn();
    isolate(&mut c, THUNDERCLAP);
    c.play(0, None).unwrap();
    assert_eq!(c.enemies()[0].power("WEAK_POWER"), 1);
    assert_eq!(c.enemies()[1].power("WEAK_POWER"), 1);
}

#[test]
fn inky_needs_the_weak_power_in_the_data() {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let deck = deck();
    let err = Combat::new(
        Arc::new(cards),
        CombatSetup::with_dummy_enemy(&deck),
        CombatRngs::from_run_seed(1),
    )
    .unwrap()
    .with_enchantments(enchantment_db(), &[enchanted(0, "INKY", 1)])
    .err()
    .unwrap();
    assert!(matches!(err, EnchantmentDbError::Power(_)));
}

#[test]
fn momentum_adds_its_amount_to_every_later_pass() {
    // `Momentum.OnPlay`: ExtraDamage += Amount after each pass; `EnchantDamageAdditive` returns it.
    // Duplication gives two passes: 6, then 6 + 2.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "MOMENTUM", 2)], &[], STRIKE);
    c.apply_player_power("DUPLICATION_POWER", 1);
    assert_eq!(damage_of_the_play(&mut c), 14);
    assert_eq!(c.enchantment(STRIKE).unwrap().extra, 4);
}

#[test]
fn sown_gives_its_energy_once() {
    // `Sown.OnPlay`: Status Normal -> Disabled and `GainEnergy(Amount)`. Two passes, one gain:
    // 3 - 1 + 2.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "SOWN", 2)], &[], STRIKE);
    c.apply_player_power("DUPLICATION_POWER", 1);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.energy(), 4);
    assert!(c.enchantment(STRIKE).unwrap().disabled);
}

#[test]
fn swift_draws_its_amount_once() {
    // `Swift.OnPlay`: Status Normal -> Disabled and `Draw(Amount)`.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "SWIFT", 2)], &[], STRIKE);
    c.apply_player_power("DUPLICATION_POWER", 1);
    c.play(0, Some(0)).unwrap();
    assert_eq!(c.pile(PileKind::Hand).len(), 2);
}

// ---- AfterCardPlayed ----

#[test]
fn vigorous_is_spent_by_the_first_pass() {
    // `Vigorous.EnchantDamageAdditive` only while Status is Normal; `AfterCardPlayed` disables it.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "VIGOROUS", 4)], &[], STRIKE);
    c.apply_player_power("DUPLICATION_POWER", 1);
    assert_eq!(damage_of_the_play(&mut c), 10 + 6);
    assert!(c.enchantment(STRIKE).unwrap().disabled);
}

#[test]
fn a_spent_vigorous_still_counts_as_an_enchantment_for_mystic_lighter() {
    // `MysticLighter` tests `Enchantment == null` only.
    let mut c = fight_with_in_hand(
        &[enchanted(STRIKE, "VIGOROUS", 4)],
        &["MYSTIC_LIGHTER"],
        STRIKE,
    );
    assert_eq!(damage_of_the_play(&mut c), 4 + 6 + 9);
    let card = CardInstance {
        ..*first_in_pile(&c, PileKind::Discard)
    };
    c.replace_pile(PileKind::Hand, vec![card]);
    assert_eq!(damage_of_the_play(&mut c), 6 + 9);
}

fn first_in_pile(c: &Combat, kind: PileKind) -> &CardInstance {
    &c.pile(kind).cards()[0]
}

#[test]
fn glam_adds_its_play_once_per_fight() {
    // `Glam.EnchantPlayCount` until `AfterCardPlayed` marks it used: the first play is two passes,
    // the second play of the same card one.
    let mut c = fight_with_in_hand(&[enchanted(STRIKE, "GLAM", 1)], &[], STRIKE);
    assert_eq!(damage_of_the_play(&mut c), 12);
    let card = *first_in_pile(&c, PileKind::Discard);
    c.replace_pile(PileKind::Hand, vec![card]);
    assert_eq!(damage_of_the_play(&mut c), 6);
}

#[test]
fn goopy_grows_with_every_play_and_so_does_its_block() {
    // `Goopy.AfterCardPlayed`: Amount + 1; `EnchantBlockAdditive` is Amount - 1. The first Defend
    // gives 5, the second 5 + 1, the third 5 + 2. Goopy also makes the card exhaust, so each play
    // puts it back by hand.
    let mut c = fight_with_in_hand(&[enchanted(DEFEND, "GOOPY", 1)], &[], DEFEND);
    let card = c.pile(PileKind::Hand).cards()[0];
    let mut gained = Vec::new();
    for _ in 0..3 {
        let before = c.player().block;
        c.play(0, None).unwrap();
        gained.push(c.player().block - before);
        c.replace_pile(PileKind::Hand, vec![card]);
    }
    assert_eq!(gained, [5, 6, 7]);
    assert_eq!(c.enchantment(DEFEND).unwrap().amount, 4);
}

// ---- turn 1: Imbued ----

#[test]
fn imbued_plays_for_free_at_the_start_of_the_first_turn() {
    // `Imbued.AfterAutoPrePlayPhaseEntered`: `CardCmd.AutoPlay` on turn 1, from the bottom of the
    // draw pile. A Defend gives 5 block, costs no energy and is discarded; the hand is still 5.
    let mut c = build(&[enchanted(DEFEND, "IMBUED", 1)]).unwrap();
    c.start_turn();
    assert_eq!(c.player().block, 5);
    assert_eq!(c.energy(), 3);
    assert_eq!(c.pile(PileKind::Hand).len(), 5);
    assert_eq!(c.pile_ids(PileKind::Discard), ["DEFEND_IRONCLAD"]);
}

#[test]
fn imbued_exhaust_card_is_exhausted_by_its_auto_play() {
    let mut c = build(&[enchanted(IMPERVIOUS, "IMBUED", 1)]).unwrap();
    c.start_turn();
    assert_eq!(c.player().block, 30);
    assert_eq!(c.pile_ids(PileKind::Exhaust), ["IMPERVIOUS"]);
}

#[test]
fn two_imbued_cards_both_play() {
    let mut c = build(&[
        enchanted(DEFEND, "IMBUED", 1),
        enchanted(DEFEND + 1, "IMBUED", 1),
    ])
    .unwrap();
    c.start_turn();
    assert_eq!(c.player().block, 10);
    assert_eq!(c.pile(PileKind::Discard).len(), 2);
}

#[test]
fn imbued_plays_on_the_first_turn_only() {
    // `TurnNumber <= 1`: an Imbued card that is drawn on turn 2 is an ordinary card.
    let mut c = build(&[enchanted(IMPERVIOUS, "IMBUED", 1)]).unwrap();
    c.start_turn();
    c.end_turn().unwrap();
    assert_eq!(c.turn(), 2);
    assert_eq!(c.player().block, 0);
    assert_eq!(c.pile(PileKind::Exhaust).len(), 1);
}

#[test]
fn imbued_card_starts_at_the_bottom_of_the_draw_pile() {
    // `ShouldStartAtBottomOfDrawPile`: it is not in the opening hand, whatever the shuffle did. The
    // cards above it are the opening hand and then the rest of the deck, in shuffle order.
    let plain = build(&[]).unwrap();
    let mut c = build(&[enchanted(DEFEND, "IMBUED", 1)]).unwrap();
    let before: Vec<u32> = plain
        .pile(PileKind::Draw)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    c.start_turn();
    let hand: Vec<u32> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    let expected: Vec<u32> = before
        .into_iter()
        .filter(|u| *u != DEFEND)
        .take(5)
        .collect();
    assert_eq!(hand, expected);
}

// ---- Slither ----

/// A fight whose draw pile starts with these uids, in this order, so the opening hand draws them.
fn fight_drawing(enchanted: &[Enchanted], first: &[u32]) -> Combat {
    let mut c = build(enchanted).unwrap();
    let all: Vec<CardInstance> = c.pile(PileKind::Draw).cards().to_vec();
    let mut top: Vec<CardInstance> = first
        .iter()
        .map(|u| *all.iter().find(|x| x.uid == *u).unwrap())
        .collect();
    top.extend(all.iter().filter(|x| !first.contains(&x.uid)));
    c.replace_pile(PileKind::Draw, top);
    c.start_turn();
    c
}

#[test]
fn slither_sets_a_random_cost_when_the_card_is_drawn() {
    // `Slither.AfterCardDrawn`: `SetThisCombat(CombatEnergyCosts.NextInt(4))`.
    let mut mirror = CombatRngs::from_run_seed(1).energy_costs;
    let expected = mirror.next_int(4) as u32;
    let c = fight_drawing(&[enchanted(STRIKE, "SLITHER", 1)], &[STRIKE]);
    let card = *c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .find(|x| x.uid == STRIKE)
        .unwrap();
    assert_eq!(c.cost(&card), Cost::Energy(expected));
}

#[test]
fn two_slither_cards_roll_in_the_order_they_are_drawn() {
    let mut mirror = CombatRngs::from_run_seed(1).energy_costs;
    let (first, second) = (mirror.next_int(4) as u32, mirror.next_int(4) as u32);
    let c = fight_drawing(
        &[
            enchanted(STRIKE, "SLITHER", 1),
            enchanted(STRIKE + 1, "SLITHER", 1),
        ],
        &[STRIKE + 1, STRIKE],
    );
    let cost_of = |uid: u32| {
        let card = *c
            .pile(PileKind::Hand)
            .cards()
            .iter()
            .find(|x| x.uid == uid)
            .unwrap();
        c.cost(&card)
    };
    assert_eq!(cost_of(STRIKE + 1), Cost::Energy(first));
    assert_eq!(cost_of(STRIKE), Cost::Energy(second));
}

#[test]
fn a_slither_card_that_is_not_drawn_keeps_its_printed_cost() {
    // Nothing has drawn it yet: the cost is rolled by the draw, not by the enchantment.
    let c = build(&[enchanted(STRIKE, "SLITHER", 1)]).unwrap();
    let card = *c
        .pile(PileKind::Draw)
        .cards()
        .iter()
        .find(|x| x.uid == STRIKE)
        .unwrap();
    assert_eq!(c.cost(&card), Cost::Energy(1));
}

// ---- Slumbering Essence ----

#[test]
fn slumbering_essence_makes_a_card_left_in_hand_cheaper_until_played() {
    // `SlumberingEssence.BeforeFlush`: `AddUntilPlayed(-1)` for a card still in the hand, and it
    // stacks. Impervious costs 2: 1 after one turn end, 0 after two; once played it is back to 2.
    let mut c = fight_with_in_hand(
        &[enchanted(IMPERVIOUS, "SLUMBERING_ESSENCE", 1)],
        &[],
        IMPERVIOUS,
    );
    let card = c.pile(PileKind::Hand).cards()[0];
    assert_eq!(c.cost(&card), Cost::Energy(2));
    c.end_turn().unwrap();
    assert_eq!(c.cost(&card), Cost::Energy(1));
    c.replace_pile(PileKind::Hand, vec![card]);
    c.end_turn().unwrap();
    assert_eq!(c.cost(&card), Cost::Energy(0));
    c.replace_pile(PileKind::Hand, vec![card]);
    c.play(0, None).unwrap();
    assert_eq!(c.cost(&card), Cost::Energy(2));
}

#[test]
fn slumbering_essence_leaves_a_card_that_was_not_in_hand_alone() {
    // `Pile.Type != Hand` returns: a card in the draw pile at the turn end does not get cheaper.
    let mut c = fight_with_in_hand(
        &[enchanted(IMPERVIOUS, "SLUMBERING_ESSENCE", 1)],
        &[],
        STRIKE,
    );
    let card = *c
        .pile(PileKind::Draw)
        .cards()
        .iter()
        .find(|x| x.uid == IMPERVIOUS)
        .unwrap();
    c.end_turn().unwrap();
    assert_eq!(c.cost(&card), Cost::Energy(2));
}

// ---- Perfect Fit ----

/// A fight on turn 1 whose draw pile and hand are empty and whose discard pile holds the whole deck
/// in uid order, so the next draw shuffles.
fn fight_about_to_reshuffle(enchanted: &[Enchanted]) -> Combat {
    let mut c = build(enchanted).unwrap();
    c.start_turn();
    let mut all: Vec<CardInstance> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .chain(c.pile(PileKind::Draw).cards())
        .copied()
        .collect();
    all.sort_by_key(|x| x.uid);
    c.replace_pile(PileKind::Hand, vec![]);
    c.replace_pile(PileKind::Draw, vec![]);
    c.replace_pile(PileKind::Discard, all);
    c
}

#[test]
fn perfect_fit_goes_on_top_of_the_draw_pile_after_a_reshuffle() {
    // `PerfectFit.ModifyShuffleOrder`: removed and inserted at index 0 of the shuffled list.
    let mut c = fight_about_to_reshuffle(&[enchanted(14, "PERFECT_FIT", 1)]);
    c.end_turn().unwrap();
    assert_eq!(c.pile(PileKind::Hand).cards()[0].uid, 14);
}

#[test]
fn the_last_perfect_fit_in_listener_order_ends_on_top() {
    // Each listener moves its card to index 0 in turn, so with two, discard order 3 then 7, the
    // 7 ends first and the 3 second.
    let mut c = fight_about_to_reshuffle(&[
        enchanted(3, "PERFECT_FIT", 1),
        enchanted(7, "PERFECT_FIT", 1),
    ]);
    c.end_turn().unwrap();
    let hand: Vec<u32> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .map(|x| x.uid)
        .collect();
    assert_eq!(&hand[..2], [7, 3]);
}

#[test]
fn perfect_fit_does_not_act_on_the_first_shuffle_of_the_fight() {
    // `isInitialShuffle`: the opening shuffle is the same with or without the enchantment.
    let plain = build(&[]).unwrap();
    let c = build(&[enchanted(14, "PERFECT_FIT", 1)]).unwrap();
    assert_eq!(plain.pile(PileKind::Draw), c.pile(PileKind::Draw));
}

// ---- copies and transforms ----

fn play_from_hand(c: &mut Combat, uids: &[u32], index: usize, target: Option<usize>) {
    let all: Vec<CardInstance> = c
        .pile(PileKind::Hand)
        .cards()
        .iter()
        .chain(c.pile(PileKind::Draw).cards())
        .copied()
        .collect();
    let hand = uids
        .iter()
        .map(|u| *all.iter().find(|x| x.uid == *u).unwrap())
        .collect();
    c.replace_pile(PileKind::Hand, hand);
    c.play(index, target).unwrap();
}

#[test]
fn a_clone_of_an_enchanted_card_keeps_the_enchantment_and_its_state() {
    // `CardModel.DeepCloneFields` clones the enchantment with `ClonePreservingMutability`. Anger
    // copies itself in its own `OnPlay`, before Momentum's `OnPlay` runs, so the copy has Momentum
    // but not the damage this play added to the original.
    let mut c = build(&[enchanted(ANGER, "MOMENTUM", 2)]).unwrap();
    c.start_turn();
    play_from_hand(&mut c, &[ANGER], 0, Some(0));
    let copy = *c
        .pile(PileKind::Discard)
        .cards()
        .iter()
        .find(|x| x.uid != ANGER)
        .expect("Anger's copy is in the discard pile");
    let e = c.enchantment(copy.uid).expect("the copy is enchanted");
    assert_eq!((e.id.as_str(), e.amount, e.extra), ("MOMENTUM", 2, 0));
    assert_eq!(c.enchantment(ANGER).unwrap().extra, 2);
}

#[test]
fn transforming_an_enchanted_card_drops_the_enchantment() {
    // Primal Force makes new Giant Rocks: a transformed card is a fresh card, not a clone.
    let mut c = build(&[enchanted(STRIKE, "SHARP", 3)]).unwrap();
    c.start_turn();
    play_from_hand(&mut c, &[PRIMAL_FORCE, STRIKE], 0, None);
    assert_eq!(c.pile_ids(PileKind::Hand), ["GIANT_ROCK"]);
    let rock = c.pile(PileKind::Hand).cards()[0];
    assert!(c.enchantment(rock.uid).is_none());
    assert!(c.enchantment(STRIKE).is_none());
}
