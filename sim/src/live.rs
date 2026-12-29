//! Builds a sim fight from one live bridge state (plan step 4.6b): the play entry of the
//! simulator, as [`replay::setup`](crate::replay::setup) is the offline one.
//!
//! Sits at the start of the online data flow (game -> bridge state -> **this module** -> sim ->
//! search, plan step 5.3). The state gives the cards of every pile, the creatures' numbers, the
//! energy, the round, the relics, the potions and each monster's announced move; the fight's
//! combat snapshot (`GET /combat_snapshot`) gives what is fixed for the whole fight and public:
//! the encounter, the room, the monsters' encounter flags and the potion slot count.
//!
//! **Hidden information never enters.** The state's `debug.draw_order` and the snapshot's `rngs`
//! and deck order are not read: the draw pile is the multiset of its cards shuffled with the
//! caller's seed, and every RNG stream is seeded from that seed, so a search cannot exploit what a
//! player does not know. What the state does not show starts at its default (the gaps are listed
//! on [`from_live_state`]).

use serde_json::Value;

use crate::combat::{Combat, CombatSetup, CreatureState, EnemySetup, MidFight, MonsterSpawn};
use crate::enchantment::Enchanted;
use crate::pile::PileKind;
use crate::relic::RelicInstance;
use crate::replay::{
    Dbs, ReplayError, SlotMap, Snapshot, VERSION, build, pools_of, room_of, spawn_of,
};
use crate::rng::CombatRngs;

/// The cards of `state.player.debug[key]` as `(id, upgrade)`.
fn pile_of(state: &Value, key: &str) -> Result<Vec<(String, u8)>, ReplayError> {
    let missing = || ReplayError::Build(format!("the state has no player.debug.{key}"));
    state["player"]["debug"][key]
        .as_array()
        .ok_or_else(missing)?
        .iter()
        .map(|c| Some((c["id"].as_str()?.to_string(), c["upgrade"].as_u64()? as u8)))
        .collect::<Option<_>>()
        .ok_or_else(missing)
}

/// One creature's numbers and powers from the state's JSON.
fn creature_of(
    hp: &Value,
    max_hp: &Value,
    block: &Value,
    powers: &Value,
    who: &str,
) -> Result<CreatureState, ReplayError> {
    let bad = || ReplayError::Build(format!("the state's {who} is incomplete"));
    Ok(CreatureState {
        hp: hp.as_u64().ok_or_else(bad)? as u32,
        max_hp: max_hp.as_u64().ok_or_else(bad)? as u32,
        block: block.as_u64().ok_or_else(bad)? as u32,
        powers: unsorted_powers(powers).ok_or_else(bad)?,
    })
}

/// The powers of a `debug.powers` list in the game's order (the sim runs hooks in that order).
fn unsorted_powers(list: &Value) -> Option<Vec<(String, i32)>> {
    list.as_array()?
        .iter()
        .map(|p| Some((p["id"].as_str()?.to_string(), p["amount"].as_i64()? as i32)))
        .collect()
}

/// Builds the fight a bridge state in the player's play phase shows, with the draw pile shuffled
/// and every RNG stream seeded from `seed`.
///
/// The state is the bridge's `monster` state with the mod's `debug` blocks (or a recorded
/// fixture's compact form of it); `snap` is the fight's combat snapshot. Returns the fight and the
/// map from the game's combat ids to its enemy indices.
///
/// The card and potion pools are the snapshot's character's, read from the data (`pools_of`).
///
/// **Gaps**, because a state does not show them: each relic's per-fight memory (`relic_used`,
/// `relic_counters`), each power's `counter`, `skip_next_tick` and `applier`, the cards' local
/// state (cost changes, grown damage, added keywords), a monster's move history (its log holds
/// only the announced move; `performed_first` is taken as `round > 1`), what a stunned monster was
/// about to do (it resumes into a fresh roll), and which copy of identical cards holds an
/// enchantment (the first copy does; `TODO(5.3)` once the mod's `DebugCard` shows it).
///
/// A state outside the player's play phase, another game version, an unknown card, power, relic,
/// potion or monster, or a monster the state shows twice, is an error naming it.
pub fn from_live_state(
    state: &Value,
    snap: &Snapshot,
    seed: u64,
    dbs: &Dbs,
) -> Result<(Combat, SlotMap), ReplayError> {
    if snap.game_version != VERSION {
        return Err(ReplayError::Version {
            found: snap.game_version.clone(),
        });
    }
    let battle = &state["battle"];
    if battle["turn"].as_str() != Some("player") || battle["is_play_phase"].as_bool() != Some(true)
    {
        return Err(ReplayError::Build(
            "the state is not in the player's play phase".into(),
        ));
    }
    let round = battle["round"]
        .as_u64()
        .ok_or_else(|| ReplayError::Build("the state has no battle.round".into()))?
        as u32;
    let player = &state["player"];
    let bad_player = || ReplayError::Build("the state's player is incomplete".into());

    let hand = pile_of(state, "hand")?;
    let draw = pile_of(state, "draw_order")?;
    let discard = pile_of(state, "discard")?;
    let exhaust = pile_of(state, "exhaust")?;
    let all_cards: Vec<(&str, u8)> = [&hand, &draw, &discard, &exhaust]
        .into_iter()
        .flatten()
        .map(|(id, up)| (id.as_str(), *up))
        .collect();

    let relics: Vec<RelicInstance> = player["relics"]
        .as_array()
        .ok_or_else(bad_player)?
        .iter()
        .map(|r| {
            let mut held = RelicInstance::new(r["id"].as_str().unwrap_or_default());
            held.counter = r["counter"].as_i64().unwrap_or(0) as i32;
            held
        })
        .collect();
    let mut belt: Vec<Option<String>> = vec![None; snap.player.max_potion_slots];
    for p in player["potions"].as_array().ok_or_else(bad_player)? {
        let slot = p["slot"].as_u64().ok_or_else(bad_player)? as usize;
        if slot >= belt.len() {
            belt.resize(slot + 1, None);
        }
        belt[slot] = Some(p["id"].as_str().ok_or_else(bad_player)?.to_string());
    }

    // One spawn per creature in the room, in the state's order. A monster of the snapshot keeps
    // its encounter flags; one that joined later (a summon) has the defaults.
    let logged = battle["enemies"]
        .as_array()
        .ok_or_else(|| ReplayError::Build("the state has no battle.enemies".into()))?;
    let mut spawns = Vec::new();
    let mut keys = Vec::new();
    let mut enemies = Vec::new();
    for e in logged {
        let combat_id = e["combat_id"]
            .as_u64()
            .ok_or_else(|| ReplayError::Build("an enemy has no combat_id".into()))?
            as u32;
        if keys.contains(&combat_id) {
            return Err(ReplayError::Build(format!(
                "the state shows combat id {combat_id} twice"
            )));
        }
        let debug = &e["debug"];
        let creature = creature_of(
            &e["hp"],
            &e["max_hp"],
            &e["block"],
            &debug["powers"],
            "enemy",
        )?;
        let mut spawn = match snap.monsters.iter().find(|m| m.combat_id == combat_id) {
            Some(m) => spawn_of(m, dbs),
            None => {
                let id = debug["monster_id"].as_str().ok_or_else(|| {
                    ReplayError::Build(format!("enemy {combat_id} has no debug.monster_id"))
                })?;
                let mut spawn = MonsterSpawn::new(id);
                spawn.slot = debug["slot_name"].as_str().map(str::to_string);
                spawn
            }
        };
        spawn.hp = Some(creature.max_hp);
        spawns.push(spawn);
        keys.push(combat_id);
        enemies.push(creature);
    }

    let slot_names: Vec<&str> = dbs
        .encounter_slots
        .get(&snap.encounter_id)
        .map(|v| v.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let ascension = state["run"]["ascension"]
        .as_u64()
        .map_or(snap.ascension, |a| a as u8);
    let pools = pools_of(&snap.player.character, dbs)?;
    let setup = CombatSetup {
        deck: &all_cards,
        player_hp: 1,
        enemies: vec![EnemySetup { hp: 1 }],
        card_pool: &pools.cards,
        locked_cards: &[],
    };
    let mut combat = Combat::new(dbs.cards.clone(), setup, CombatRngs::from_run_seed(seed))
        .map_err(build("cards"))?
        .with_effects(dbs.effects.clone())
        .with_powers(dbs.powers.clone())
        .map_err(build("powers"))?
        .with_potion_pool(&pools.potions, &[])
        .with_potions(dbs.potions.clone(), dbs.potion_fx.clone(), belt)
        .map_err(build("potions"))?
        .with_relics(dbs.relics.clone(), relics)
        .map_err(build("relics"))?
        .with_room(room_of(&snap.room_type)?)
        .with_gold(player["gold"].as_u64().unwrap_or(0) as u32)
        .with_encounter_slots(&slot_names)
        .with_monsters(&dbs.monsters, dbs.monster_fx.clone(), &spawns, ascension)
        .map_err(build("monsters"))?;

    // `with_monsters` rolled each first move; the state announces the real ones.
    for (i, e) in logged.iter().enumerate() {
        if let Some(id) = e["debug"]["move_id"].as_str() {
            combat
                .resume_monster_move(i, id, round > 1)
                .map_err(build("monster move"))?;
        }
    }
    let mid = MidFight {
        round,
        energy: player["energy"].as_u64().ok_or_else(bad_player)? as u32,
        max_energy: player["max_energy"].as_u64().ok_or_else(bad_player)? as u32,
        player: creature_of(
            &player["hp"],
            &player["max_hp"],
            &player["block"],
            &player["debug"]["powers"],
            "player",
        )?,
        enemies,
        hand_costs: player["hand"]
            .as_array()
            .map(|cards| {
                cards
                    .iter()
                    .map(|c| c["cost"].as_str().and_then(|t| t.parse().ok()))
                    .collect()
            })
            .unwrap_or_default(),
        hand,
        draw,
        discard,
        exhaust,
    };
    combat.resume_mid_fight(&mid).map_err(build("state"))?;

    // The enchantments of the snapshot's deck go to the first free copy of the same card.
    let mut enchanted: Vec<Enchanted> = Vec::new();
    for card in snap.deck.iter().filter(|c| c.enchantment.is_some()) {
        let found = [
            PileKind::Hand,
            PileKind::Draw,
            PileKind::Discard,
            PileKind::Exhaust,
        ]
        .into_iter()
        .flat_map(|k| combat.pile(k).cards().iter())
        .find(|c| {
            combat.db().def(c.def).id == card.id
                && c.upgrade == card.upgrade
                && !enchanted.iter().any(|e| e.uid == c.uid)
        })
        .map(|c| c.uid);
        if let (Some(uid), Some(id)) = (found, &card.enchantment) {
            enchanted.push(Enchanted {
                uid,
                id: id.clone(),
                amount: card.enchantment_amount.unwrap_or(0),
            });
        }
    }
    let combat = combat
        .with_enchantments(dbs.enchantments.clone(), &enchanted)
        .map_err(build("enchantments"))?;
    Ok((combat, SlotMap::from_keys(keys)))
}
