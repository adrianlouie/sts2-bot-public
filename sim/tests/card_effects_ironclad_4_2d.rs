//! Behaviour tests of step 4.2d: the Ironclad cards that make or transform cards (Anger, Outrage,
//! Infernal Blade, Stoke, Primal Force) and the free-this-turn cost.
//!
//! Expected numbers come from `data/v0.111.1/cards.json` and the decompiled `OnPlay` of each card
//! (cited in `sim/effects/ironclad.toml`). Which cards generation draws is worked out here from a
//! fresh `combat_card_generation` stream over `CardDb::generation_pool`, not read back from the
//! combat, so a sim that drew in the wrong order or from the wrong list fails.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::{CardDb, CardType, Cost};
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, PlayOutcome};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{self, Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::rng::{CombatRngs, Rng};

const POOL: &str = "IRONCLAD_CARD_POOL";
const SEED: u64 = 1;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn db() -> CardDb {
    CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap()
}

/// A fight against enemies of the given HP, turn 1 started, 10 energy and empty piles, in which
/// every card of the Ironclad pool is unlocked except those in `locked`.
fn fight_locking(enemy_hp: &[u32], locked: &[&str]) -> Combat {
    let cards = db();
    let effects = EffectDb::load(&root().join("effects/ironclad.toml"), &cards).unwrap();
    let deck = [("STRIKE_IRONCLAD", 0); 10];
    let setup = CombatSetup {
        deck: &deck,
        player_hp: 80,
        enemies: enemy_hp.iter().map(|&hp| EnemySetup { hp }).collect(),
        card_pool: POOL,
        locked_cards: locked,
    };
    let mut c = Combat::new(Arc::new(cards), setup, CombatRngs::from_run_seed(SEED))
        .unwrap()
        .with_effects(Arc::new(effects));
    c.start_turn();
    c.set_energy(10);
    for kind in [Draw, Hand, Discard, Exhaust, Play] {
        c.replace_pile(kind, Vec::new());
    }
    c
}

fn fight(enemy_hp: &[u32]) -> Combat {
    fight_locking(enemy_hp, &[])
}

/// A fight where generation can only ever make `only` (everything else generatable is locked).
fn fight_generating_only(enemy_hp: &[u32], only: &str) -> Combat {
    let cards = db();
    let locked: Vec<String> = cards
        .generation_pool(POOL, &[])
        .unwrap()
        .into_iter()
        .map(|i| cards.def(i).id.clone())
        .filter(|id| id != only)
        .collect();
    let locked: Vec<&str> = locked.iter().map(String::as_str).collect();
    fight_locking(enemy_hp, &locked)
}

/// Puts a new card at the end of the hand and returns its index.
fn add(c: &mut Combat, id: &str, upgrade: u8) -> usize {
    let card = c.make_card(id, upgrade).unwrap();
    c.add_to_hand(card);
    c.pile(Hand).len() - 1
}

/// Plays the card at `index`, aimed at enemy 0 when it takes one target.
fn play(c: &mut Combat, index: usize) {
    let card = c.pile(Hand).cards()[index];
    let target = (c.db().def(card.def).target == sts2_sim::card::TargetType::AnyEnemy).then_some(0);
    assert_eq!(c.play(index, target), Ok(PlayOutcome::Done));
}

fn ids(c: &Combat, kind: PileKind) -> Vec<String> {
    c.pile(kind)
        .cards()
        .iter()
        .map(|x| c.db().def(x.def).id.clone())
        .collect()
}

/// What `count` independent generation picks give from a fresh stream (Stoke's `GetForCombat`).
fn expected_independent_picks(count: usize) -> Vec<String> {
    let cards = db();
    let pool = cards.generation_pool(POOL, &[]).unwrap();
    let mut rng = Rng::new(SEED, "combat_card_generation");
    (0..count)
        .map(|_| {
            cards
                .def(pool[rng.next_item_index(pool.len()).unwrap()])
                .id
                .clone()
        })
        .collect()
}

#[test]
fn anger_hits_and_adds_an_exact_clone_to_the_bottom_of_the_discard_pile() {
    let mut c = fight(&[100]);
    let defend = c.make_card("DEFEND_IRONCLAD", 0).unwrap();
    c.replace_pile(Discard, vec![defend]);
    let i = add(&mut c, "ANGER", 1);
    let original = c.pile(Hand).cards()[i].uid;
    play(&mut c, i);
    assert_eq!(c.enemies()[0].hp, 92, "upgraded Anger hits for 8");
    assert_eq!(ids(&c, Discard), ["DEFEND_IRONCLAD", "ANGER", "ANGER"]);
    let discard = c.pile(Discard).cards();
    assert_eq!(
        discard[2].uid, original,
        "the played card is discarded last"
    );
    assert_ne!(discard[1].uid, original, "the clone is a new card");
    assert_eq!(discard[1].upgrade, 1, "the clone keeps the upgrade");
}

#[test]
fn anger_that_kills_the_last_enemy_adds_no_clone() {
    let mut c = fight(&[5]);
    let i = add(&mut c, "ANGER", 0);
    play(&mut c, i);
    assert_eq!(c.enemies()[0].hp, 0);
    assert_eq!(
        ids(&c, Discard),
        ["ANGER"],
        "nothing is generated once the fight is won"
    );
}

#[test]
fn outrage_adds_one_clone_in_a_one_player_fight() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "OUTRAGE", 0);
    play(&mut c, i);
    assert_eq!(c.enemies()[0].hp, 91, "Outrage hits for 9");
    assert_eq!(ids(&c, Discard), ["OUTRAGE", "OUTRAGE"]);
}

#[test]
fn stoke_exhausts_the_hand_then_adds_as_many_cards_from_the_pool() {
    let mut c = fight(&[100]);
    for id in [
        "STRIKE_IRONCLAD",
        "STRIKE_IRONCLAD",
        "DEFEND_IRONCLAD",
        "BASH",
    ] {
        add(&mut c, id, 0);
    }
    let i = add(&mut c, "STOKE", 0);
    play(&mut c, i);
    assert_eq!(
        ids(&c, Exhaust),
        [
            "STRIKE_IRONCLAD",
            "STRIKE_IRONCLAD",
            "DEFEND_IRONCLAD",
            "BASH"
        ],
        "the whole hand is exhausted, the played Stoke is not"
    );
    assert_eq!(ids(&c, Hand), expected_independent_picks(4));
    assert_eq!(ids(&c, Discard), ["STOKE"]);
    assert_eq!(c.card_generation_rng().counter(), 4, "one draw per card");
}

#[test]
fn stoke_generation_is_pinned_for_seed_1() {
    // A regression pin of the sim's own result, worked out with the game's pool order; confirming
    // it against a live log is TODO(4.7b1a).
    let mut c = fight(&[100]);
    for _ in 0..3 {
        add(&mut c, "STRIKE_IRONCLAD", 0);
    }
    let i = add(&mut c, "STOKE", 0);
    play(&mut c, i);
    assert_eq!(ids(&c, Hand), PINNED_STOKE_3);
}

const PINNED_STOKE_3: [&str; 3] = ["JUGGERNAUT", "EXPECT_A_FIGHT", "STAMPEDE"];

#[test]
fn stoke_upgraded_adds_upgraded_cards() {
    let mut c = fight(&[100]);
    for _ in 0..6 {
        add(&mut c, "STRIKE_IRONCLAD", 0);
    }
    let i = add(&mut c, "STOKE", 1);
    play(&mut c, i);
    assert_eq!(c.pile(Hand).len(), 6);
    for card in c.pile(Hand).cards() {
        let can_upgrade = c.db().def(card.def).upgraded.is_some();
        assert_eq!(
            card.upgrade,
            u8::from(can_upgrade),
            "{}",
            c.db().def(card.def).id
        );
    }
}

#[test]
fn stoke_with_an_empty_hand_adds_nothing_and_draws_no_rng() {
    let mut c = fight(&[100]);
    let i = add(&mut c, "STOKE", 0);
    play(&mut c, i);
    assert!(c.pile(Hand).is_empty());
    assert!(c.pile(Exhaust).is_empty());
    assert_eq!(c.card_generation_rng().counter(), 0);
}

#[test]
fn infernal_blade_adds_one_free_attack() {
    let cards = db();
    let mut attacks: Vec<_> = cards
        .generation_pool(POOL, &[])
        .unwrap()
        .into_iter()
        .filter(|i| cards.def(*i).card_type == CardType::Attack)
        .collect();
    assert_eq!(attacks.len(), 33);
    Rng::new(SEED, "combat_card_generation").unstable_shuffle(&mut attacks);
    let expected = cards.def(attacks[0]).id.clone();

    let mut c = fight(&[1000]);
    let i = add(&mut c, "INFERNAL_BLADE", 0);
    play(&mut c, i);
    assert_eq!(
        ids(&c, Hand),
        [expected],
        "the first of the shuffled Attacks"
    );
    assert_eq!(
        c.card_generation_rng().counter(),
        32,
        "n - 1 draws for the shuffle"
    );
    assert_eq!(
        ids(&c, Exhaust),
        ["INFERNAL_BLADE"],
        "Infernal Blade exhausts itself"
    );
}

#[test]
fn a_free_card_plays_at_zero_energy_and_costs_again_once_played() {
    let mut c = fight_generating_only(&[1000], "BLUDGEON");
    let i = add(&mut c, "INFERNAL_BLADE", 0);
    play(&mut c, i);
    let card = c.pile(Hand).cards()[0];
    assert_eq!(
        c.cost(&card),
        Cost::Energy(0),
        "Bludgeon costs 3 but is free this turn"
    );
    c.set_energy(0);
    play(&mut c, 0);
    assert_eq!(c.energy(), 0);
    assert_eq!(c.enemies()[0].hp, 1000 - 32);
    assert_eq!(
        c.cost(&card),
        Cost::Energy(3),
        "the free cost wore off when it was played"
    );
}

#[test]
fn a_free_cost_ends_with_the_turn() {
    let mut c = fight_generating_only(&[1000], "BLUDGEON");
    let i = add(&mut c, "INFERNAL_BLADE", 0);
    play(&mut c, i);
    let card = c.pile(Hand).cards()[0];
    c.end_turn().unwrap();
    assert_eq!(c.cost(&card), Cost::Energy(3));
}

#[test]
fn a_free_x_cost_card_still_spends_all_the_energy() {
    let mut c = fight_generating_only(&[1000], "WHIRLWIND");
    let i = add(&mut c, "INFERNAL_BLADE", 0);
    play(&mut c, i);
    let card = c.pile(Hand).cards()[0];
    assert_eq!(
        c.cost(&card),
        Cost::X,
        "free this turn does nothing to an X cost"
    );
    c.set_energy(2);
    play(&mut c, 0);
    assert_eq!(c.energy(), 0);
    assert_eq!(c.enemies()[0].hp, 1000 - 2 * 5, "X = 2 hits of 5");
}

#[test]
fn primal_force_turns_each_hand_attack_into_giant_rock_in_place() {
    let mut c = fight(&[100]);
    add(&mut c, "STRIKE_IRONCLAD", 0);
    add(&mut c, "DEFEND_IRONCLAD", 0);
    add(&mut c, "BASH", 0);
    let before: Vec<u32> = c.pile(Hand).cards().iter().map(|x| x.uid).collect();
    let i = add(&mut c, "PRIMAL_FORCE", 0);
    play(&mut c, i);
    assert_eq!(
        ids(&c, Hand),
        ["GIANT_ROCK", "DEFEND_IRONCLAD", "GIANT_ROCK"]
    );
    let after: Vec<u32> = c.pile(Hand).cards().iter().map(|x| x.uid).collect();
    assert_eq!(after[1], before[1], "the Defend is untouched");
    assert_ne!(after[0], before[0], "a rock is a new card");
    assert_ne!(after[2], before[2]);
    assert_eq!(
        c.card_generation_rng().counter(),
        0,
        "a transform draws no RNG"
    );
    assert_eq!(ids(&c, Discard), ["PRIMAL_FORCE"]);
}

#[test]
fn upgraded_primal_force_makes_upgraded_rocks() {
    let mut c = fight(&[100]);
    add(&mut c, "STRIKE_IRONCLAD", 0);
    let i = add(&mut c, "PRIMAL_FORCE", 1);
    play(&mut c, i);
    assert_eq!(c.pile(Hand).cards()[0].upgrade, 1);
}

#[test]
fn primal_force_with_no_attack_in_hand_does_nothing() {
    let mut c = fight(&[100]);
    add(&mut c, "DEFEND_IRONCLAD", 0);
    let i = add(&mut c, "PRIMAL_FORCE", 0);
    play(&mut c, i);
    assert_eq!(ids(&c, Hand), ["DEFEND_IRONCLAD"]);
}

#[test]
fn giant_rock_deals_20_or_24() {
    for (upgrade, hp) in [(0, 80), (1, 76)] {
        let mut c = fight(&[100]);
        let i = add(&mut c, "GIANT_ROCK", upgrade);
        play(&mut c, i);
        assert_eq!(c.enemies()[0].hp, hp);
        assert_eq!(c.energy(), 9, "a rock costs 1");
    }
}

#[test]
fn locked_cards_are_never_generated() {
    let mut c = fight_generating_only(&[100], "BLUDGEON");
    for _ in 0..4 {
        add(&mut c, "STRIKE_IRONCLAD", 0);
    }
    let i = add(&mut c, "STOKE", 0);
    play(&mut c, i);
    assert_eq!(ids(&c, Hand), ["BLUDGEON"; 4]);
}

#[test]
fn an_unknown_locked_card_or_pool_is_an_error() {
    let cards = Arc::new(db());
    let deck = [("STRIKE_IRONCLAD", 0)];
    let mut setup = CombatSetup::with_dummy_enemy(&deck);
    setup.locked_cards = &["NOT_A_CARD"];
    let err = Combat::new(Arc::clone(&cards), setup, CombatRngs::from_run_seed(1)).unwrap_err();
    assert!(err.to_string().contains("NOT_A_CARD"));
    let mut setup = CombatSetup::with_dummy_enemy(&deck);
    setup.card_pool = "NOT_A_POOL";
    let err = Combat::new(cards, setup, CombatRngs::from_run_seed(1)).unwrap_err();
    assert!(err.to_string().contains("NOT_A_POOL"));
}
