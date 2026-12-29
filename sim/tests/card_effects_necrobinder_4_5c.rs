//! Step 4.5c: the Necrobinder cards a live Ironclad run met so far. Expected numbers are worked out
//! by hand from the decompiled classes named in each test. The rest of the Necrobinder is 4.7.

use std::path::Path;
use std::sync::Arc;

use sts2_sim::card::CardDb;
use sts2_sim::combat::{Combat, CombatSetup, EnemySetup, PlayOutcome};
use sts2_sim::effect::EffectDb;
use sts2_sim::pile::PileKind::{Discard, Draw, Exhaust, Hand, Play};
use sts2_sim::power::PowerDb;
use sts2_sim::rng::CombatRngs;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// A fight against one enemy, turn 1 started, 10 energy and empty piles, with the Ironclad,
/// status and Necrobinder effect files loaded.
fn fight() -> Combat {
    let cards = CardDb::load(&root().join("../data/v0.111.1/cards.json")).unwrap();
    let effects = EffectDb::load_all(
        &[
            &root().join("effects/ironclad.toml"),
            &root().join("effects/status_curse.toml"),
            &root().join("effects/necrobinder.toml"),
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
    for kind in [Draw, Hand, Discard, Exhaust, Play] {
        c.replace_pile(kind, Vec::new());
    }
    c
}

fn give(c: &mut Combat, id: &str, upgrade: u8) -> usize {
    let card = c.make_card(id, upgrade).unwrap();
    c.add_to_hand(card);
    c.pile(Hand).len() - 1
}

#[test]
fn friendship_costs_two_strength_and_gives_one_more_energy_each_turn() {
    // `Friendship.OnPlay`: `Apply<StrengthPower>(-StrengthPower)` (2), then
    // `Apply<FriendshipPower>(Energy)` (1); `FriendshipPower.ModifyMaxEnergy` adds its amount.
    let mut c = fight();
    let before = c.max_energy();
    let i = give(&mut c, "FRIENDSHIP", 0);
    assert_eq!(c.play(i, None).unwrap(), PlayOutcome::Done);
    assert_eq!(c.energy(), 9, "Friendship costs 1");
    assert_eq!(c.player().power("STRENGTH_POWER"), -2);
    assert_eq!(c.player().power("FRIENDSHIP_POWER"), 1);
    assert_eq!(c.max_energy(), before + 1);
    c.end_turn().unwrap();
    assert_eq!(c.energy(), before + 1, "the next turn starts with one more");
}

#[test]
fn an_upgraded_friendship_costs_one_strength() {
    // `Friendship.OnUpgrade`: `StrengthPower` goes from 2 to 1.
    let mut c = fight();
    let i = give(&mut c, "FRIENDSHIP", 1);
    c.play(i, None).unwrap();
    assert_eq!(c.player().power("STRENGTH_POWER"), -1);
    assert_eq!(c.player().power("FRIENDSHIP_POWER"), 1);
}

#[test]
fn two_friendships_stack_their_energy() {
    let mut c = fight();
    let before = c.max_energy();
    for _ in 0..2 {
        let i = give(&mut c, "FRIENDSHIP", 0);
        c.play(i, None).unwrap();
    }
    assert_eq!(c.player().power("FRIENDSHIP_POWER"), 2);
    assert_eq!(c.max_energy(), before + 2);
}
