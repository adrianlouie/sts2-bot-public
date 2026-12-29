//! Replay of recorded live fights: builds a sim fight from the mod's combat snapshot and projects
//! both the sim and the logged game state onto the same fields so they can be compared.
//!
//! Sits at the end of the offline data flow (game -> mod snapshot -> `bot.tools.record_fights` ->
//! `tests/fixtures/<version>/fights/*.json` -> this module, plan step 4.5). 4.5a builds the fight
//! and checks its opening state; 4.5b steps it through the logged actions, compares the sim with
//! each next logged state and renders every divergence for
//! `results/<version>/differential.txt`; 4.5c fixes what that report lists.
//!
//! The snapshot is taken in `CombatManager.SetUpCombat` before `PopulateCombatState` shuffles the
//! deck, so the sim's own `Combat::new` shuffle, run on the recorded `shuffle` stream, reproduces
//! the game's draw order; the monsters' HP was already rolled on `niche`, so it is given, not drawn.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;

use crate::card::{CardDb, CardInstance};
use crate::combat::{
    Choice, Combat, CombatSetup, EnemySetup, FightState, MonsterSpawn, PlayError, RoomKind,
};
use crate::effect::EffectDb;
use crate::enchantment::{Enchanted, EnchantmentDb};
use crate::monster::{MonsterDb, MonsterEffectDb};
use crate::pile::PileKind;
use crate::potion::{PotionDb, PotionEffectDb};
use crate::power::PowerDb;
use crate::relic::{RelicDb, RelicInstance};
use crate::rng::{CombatRngs, SerializedRng};

/// The game version the fixtures and the data this module loads are for.
pub const VERSION: &str = "v0.111.1";

/// One recorded fight: the snapshot taken as it was set up, then every step the agent took.
#[derive(Debug, Clone, Deserialize)]
pub struct Fight {
    /// Fixture format version.
    pub schema: u32,
    /// The game version it was recorded on (`release_info.json`).
    pub game_version: String,
    /// The character, e.g. `IRONCLAD`.
    pub character: String,
    /// The act the fight was in (1 to 3). A schema 2 file has no such field and is Act 1: the 4.5c
    /// exporter let no other act through. [`load`] fills it in and refuses a schema 3 file without.
    #[serde(default)]
    pub act: u8,
    /// The run log it came from.
    pub source: String,
    /// The mod's fight counter within the run.
    pub combat_seq: u32,
    /// The encounter, e.g. `NIBBITS_WEAK`.
    pub encounter_id: String,
    /// What the mod captured at `SetUpCombat`.
    pub snapshot: Snapshot,
    /// The combat steps in order: the state the agent saw and the action it took.
    pub steps: Vec<Step>,
    /// How the fight ended: `won`, `lost` or `unknown`.
    pub outcome: String,
}

/// What the mod's `CombatSnapshotPatch` captured (`McpMod.CombatSnapshot.cs`).
#[derive(Debug, Clone, Deserialize)]
pub struct Snapshot {
    /// The mod's fight counter.
    pub combat_seq: u32,
    /// The game version, from `release_info.json`.
    pub game_version: String,
    /// The run's seed string.
    pub run_seed: String,
    /// `RunState.AscensionLevel`.
    pub ascension: u8,
    /// The encounter id.
    pub encounter_id: String,
    /// `RoomType` of the encounter: `Monster`, `Elite` or `Boss`.
    pub room_type: String,
    /// The run's RNG streams by snake_case name, as they stood before the deck was shuffled.
    pub rngs: BTreeMap<String, SerializedRng>,
    /// The player.
    pub player: PlayerSnapshot,
    /// The deck in deck order.
    pub deck: Vec<DeckCard>,
    /// The relics in the order obtained.
    pub relics: Vec<RelicSnapshot>,
    /// The monsters in the game's `Enemies` order, with the HP already rolled.
    pub monsters: Vec<MonsterSnapshot>,
}

/// The player at the start of the fight.
#[derive(Debug, Clone, Deserialize)]
pub struct PlayerSnapshot {
    /// The character, as the bridge names it (`IRONCLAD`); picks the card and potion pools.
    pub character: String,
    /// Current HP.
    pub hp: u32,
    /// Maximum HP.
    pub max_hp: u32,
    /// Gold held.
    pub gold: u32,
    /// How many potion slots the player has.
    pub max_potion_slots: usize,
    /// The potions held, in slot order with empty slots dropped.
    pub potions: Vec<String>,
}

/// One card of the deck.
#[derive(Debug, Clone, Deserialize)]
pub struct DeckCard {
    /// The card id.
    pub id: String,
    /// Upgrade level.
    pub upgrade: u8,
    /// The enchantment on it, if any.
    pub enchantment: Option<String>,
    /// `EnchantmentModel.Amount`.
    pub enchantment_amount: Option<i32>,
}

/// A relic the player holds.
#[derive(Debug, Clone, Deserialize)]
pub struct RelicSnapshot {
    /// The relic id.
    pub id: String,
    /// `DisplayAmount` when the relic shows a counter.
    pub counter: Option<i32>,
}

/// A monster as the game fielded it.
#[derive(Debug, Clone, Deserialize)]
pub struct MonsterSnapshot {
    /// The monster id.
    pub id: String,
    /// `Creature.CombatId`: unique and stable for the fight.
    pub combat_id: u32,
    /// `Creature.SlotName`; `None` for a monster with no named slot (a lone Nibbit).
    pub slot_name: Option<String>,
    /// HP rolled at creation.
    pub hp: u32,
    /// Maximum HP.
    pub max_hp: u32,
    /// The monster model's public bool and int properties by name; the replay keeps those its
    /// program declares as flags (and `IsFront`, `IsAlone`).
    pub properties: BTreeMap<String, Value>,
}

/// One logged step.
#[derive(Debug, Clone, Deserialize)]
pub struct Step {
    /// The run's step number.
    pub step: u32,
    /// The compact state the agent saw (`bot.tools.record_fights.compact_state`).
    pub state: Value,
    /// The action payload it took.
    pub action: Value,
    /// Whether the bridge saw the state change.
    pub changed: bool,
    /// The bridge's error text, if the action was rejected.
    pub error: Option<String>,
}

/// Why a fight could not be loaded or built.
#[derive(Debug)]
pub enum ReplayError {
    /// The fixture file could not be read or parsed.
    Load(String),
    /// The fixture is from another game version than the data this module loads.
    Version {
        /// The fixture's version.
        found: String,
    },
    /// The sim lacks something the fight needs (a card, relic, monster, potion or power), named.
    Build(String),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplayError::Load(m) => write!(f, "cannot load the fight: {m}"),
            ReplayError::Version { found } => {
                write!(f, "fixture is from {found}, the data is {VERSION}")
            }
            ReplayError::Build(m) => write!(f, "cannot build the fight: {m}"),
        }
    }
}

impl std::error::Error for ReplayError {}

pub(crate) fn build<E: fmt::Display>(what: &str) -> impl FnOnce(E) -> ReplayError + '_ {
    move |e| ReplayError::Build(format!("{what}: {e}"))
}

/// The fixture format `bot.tools.record_fights` writes. Schema 3 (step 4.7a) adds `act`; schema 2
/// (step 4.5c) logs every state with the game's action queue idle (`actions_running` false);
/// schema 1 fixtures may hold half-finished states.
pub const FIXTURE_SCHEMA: u32 = 3;

/// The schemas [`load`] reads: schema 2 files are Act 1 Ironclad fights and are not rewritten.
pub const READABLE_SCHEMAS: &[u32] = &[2, 3];

/// A set of fixtures the differential test judges together: one character in one act.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Group {
    /// The character, as the bridge names it (`IRONCLAD`).
    pub character: String,
    /// The act, 1 to 3.
    pub act: u8,
}

impl Fight {
    /// The (character, act) group the fight belongs to.
    pub fn group(&self) -> Group {
        Group {
            character: self.snapshot.player.character.clone(),
            act: self.act,
        }
    }
}

/// Reads one fixture and refuses one recorded on another game version or in another format.
pub fn load(path: &Path) -> Result<Fight, ReplayError> {
    let text =
        std::fs::read_to_string(path).map_err(|e| ReplayError::Load(format!("{path:?}: {e}")))?;
    let mut fight: Fight =
        serde_json::from_str(&text).map_err(|e| ReplayError::Load(format!("{path:?}: {e}")))?;
    if fight.game_version != VERSION || fight.snapshot.game_version != VERSION {
        return Err(ReplayError::Version {
            found: fight.game_version,
        });
    }
    if !READABLE_SCHEMAS.contains(&fight.schema) {
        return Err(ReplayError::Load(format!(
            "{path:?}: fixture schema {}, this module reads {READABLE_SCHEMAS:?}",
            fight.schema
        )));
    }
    if fight.schema == 2 {
        fight.act = 1;
    } else if fight.act == 0 {
        return Err(ReplayError::Load(format!(
            "{path:?}: a schema {} fixture needs an act of 1 or more",
            fight.schema
        )));
    }
    Ok(fight)
}

/// Every database a fight needs, loaded once and shared by all the fights of a test run.
pub struct Dbs {
    pub(crate) cards: Arc<CardDb>,
    pub(crate) effects: Arc<EffectDb>,
    pub(crate) powers: Arc<PowerDb>,
    pub(crate) monsters: MonsterDb,
    pub(crate) monster_fx: Arc<MonsterEffectDb>,
    pub(crate) relics: Arc<RelicDb>,
    pub(crate) potions: Arc<PotionDb>,
    pub(crate) potion_fx: Arc<PotionEffectDb>,
    pub(crate) enchantments: Arc<EnchantmentDb>,
    /// Each encounter's slot names in `EncounterModel.Slots` order (`encounters.json`).
    pub(crate) encounter_slots: HashMap<String, Vec<String>>,
}

/// The card effect programs `Dbs::load` reads, in `sim/effects/`. A character's file is empty until
/// the sub-step of step 4.7 that models that character (`silent.toml` 4.7d, `defect.toml` 4.7e,
/// `regent.toml` 4.7f, `necrobinder.toml` 4.7g), so the loader never changes again.
pub(crate) const CARD_EFFECT_FILES: &[&str] = &[
    "ironclad.toml",
    "silent.toml",
    "defect.toml",
    "regent.toml",
    "necrobinder.toml",
    "colorless.toml",
    "status_curse.toml",
];

/// A character's card and potion pools, which random generation in a fight draws from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterPools {
    /// The card pool, e.g. `SILENT_CARD_POOL` (`CharacterModel.CardPool`).
    pub cards: String,
    /// The potion pool, e.g. `SILENT_POTION_POOL` (`CharacterModel.PotionPool`).
    pub potions: String,
}

/// The pools of a character, read from the data rather than a table, so a patch that adds a
/// character needs no edit here.
///
/// # Errors
/// `Build` naming the character when the card or potion data has none of that name.
pub fn pools_of(character: &str, dbs: &Dbs) -> Result<CharacterPools, ReplayError> {
    Ok(CharacterPools {
        cards: dbs
            .cards
            .character_pool(character)
            .map_err(build("card pool"))?
            .to_string(),
        potions: dbs
            .potions
            .character_pool(character)
            .map_err(build("potion pool"))?
            .to_string(),
    })
}

impl Dbs {
    /// Loads the v0.111.1 data from `<sim_root>/../data/v0.111.1/` and the effect programs from
    /// `<sim_root>/effects/`; `sim_root` is the `sim/` directory (`CARGO_MANIFEST_DIR`).
    pub fn load(sim_root: &Path) -> Result<Self, ReplayError> {
        let data = sim_root.join("..").join("data").join(VERSION);
        let fx = sim_root.join("effects");
        let cards = CardDb::load(&data.join("cards.json")).map_err(build("cards"))?;
        let effect_files: Vec<PathBuf> = CARD_EFFECT_FILES.iter().map(|f| fx.join(f)).collect();
        let effect_refs: Vec<&Path> = effect_files.iter().map(PathBuf::as_path).collect();
        let effects = EffectDb::load_all(&effect_refs, &cards).map_err(build("card effects"))?;
        let powers = PowerDb::load(&data.join("powers.json")).map_err(build("powers"))?;
        let monsters = MonsterDb::load(&data.join("monsters.json")).map_err(build("monsters"))?;
        let monster_fx =
            MonsterEffectDb::load(&fx.join("monsters.toml"), &monsters, &cards, &powers)
                .map_err(build("monster effects"))?;
        let potions = PotionDb::load(&data.join("potions.json")).map_err(build("potions"))?;
        let potion_fx = PotionEffectDb::load(&fx.join("potions.toml"), &potions)
            .map_err(build("potion effects"))?;
        Ok(Dbs {
            encounter_slots: load_encounter_slots(&data.join("encounters.json"))?,
            relics: Arc::new(RelicDb::load(&data.join("relics.json")).map_err(build("relics"))?),
            enchantments: Arc::new(
                EnchantmentDb::load(&data.join("enchantments.json"))
                    .map_err(build("enchantments"))?,
            ),
            cards: Arc::new(cards),
            effects: Arc::new(effects),
            powers: Arc::new(powers),
            monsters,
            monster_fx: Arc::new(monster_fx),
            potions: Arc::new(potions),
            potion_fx: Arc::new(potion_fx),
        })
    }
}

pub(crate) fn room_of(name: &str) -> Result<RoomKind, ReplayError> {
    match name {
        "Monster" => Ok(RoomKind::Monster),
        "Elite" => Ok(RoomKind::Elite),
        "Boss" => Ok(RoomKind::Boss),
        other => Err(ReplayError::Build(format!("room type {other:?}"))),
    }
}

/// The potion belt at the start of the fight. The snapshot lists held potions without their
/// slots, so the first logged state's `player.potions` (which carries each `slot`) decides the
/// layout; without it they fill from slot 0.
fn belt_of(fight: &Fight) -> Vec<Option<String>> {
    let mut belt = vec![None; fight.snapshot.player.max_potion_slots];
    let from_state = fight
        .steps
        .first()
        .and_then(|s| s.state["player"]["potions"].as_array())
        .filter(|held| held.len() == fight.snapshot.player.potions.len());
    match from_state {
        Some(held) => {
            for p in held {
                if let (Some(id), Some(slot)) = (p["id"].as_str(), p["slot"].as_u64())
                    && let Some(cell) = belt.get_mut(slot as usize)
                {
                    *cell = Some(id.to_string());
                }
            }
        }
        None => {
            for (cell, id) in belt.iter_mut().zip(&fight.snapshot.player.potions) {
                *cell = Some(id.clone());
            }
        }
    }
    belt
}

/// The encounter's properties the monster's program reads, plus `IsFront` and `IsAlone`.
pub(crate) fn spawn_of(m: &MonsterSnapshot, dbs: &Dbs) -> MonsterSpawn {
    let mut spawn = MonsterSpawn::new(&m.id);
    let flag = |name: &str| {
        m.properties
            .get(name)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    spawn.front = flag("IsFront");
    spawn.alone = flag("IsAlone");
    spawn.slot = m.slot_name.clone();
    spawn.hp = Some(m.hp);
    if let Some(program) = dbs.monster_fx.program(&m.id) {
        for name in &program.flags {
            match m.properties.get(name) {
                Some(Value::Bool(b)) => {
                    spawn.flags.insert(name.clone(), i32::from(*b));
                }
                Some(Value::Number(n)) => {
                    spawn
                        .flags
                        .insert(name.clone(), n.as_i64().unwrap_or(0) as i32);
                }
                _ => {}
            }
        }
    }
    spawn
}

/// Builds the sim fight a snapshot describes, before turn 1 starts: the deck shuffled by the
/// recorded `shuffle` stream, the relics with their counters, the potion belt, gold, the room, the
/// enchantments and the monsters (in the game's order, with the recorded HP). Nothing is locked,
/// because the bot's profile ran `unlock all` (settled by step 4.5c2: 41 fights with generated
/// cards agree).
///
/// A card, relic, potion, power or monster the sim lacks is an error naming it.
pub fn setup(fight: &Fight, dbs: &Dbs) -> Result<Combat, ReplayError> {
    let snap = &fight.snapshot;
    let pools = pools_of(&snap.player.character, dbs)?;
    let deck: Vec<(&str, u8)> = snap
        .deck
        .iter()
        .map(|c| (c.id.as_str(), c.upgrade))
        .collect();
    let combat_setup = CombatSetup {
        deck: &deck,
        player_hp: snap.player.max_hp,
        enemies: vec![EnemySetup { hp: 1 }],
        card_pool: &pools.cards,
        locked_cards: &[],
    };
    let rngs = CombatRngs::from_game(&snap.rngs).map_err(build("rng"))?;
    let enchanted: Vec<Enchanted> = snap
        .deck
        .iter()
        .enumerate()
        .filter_map(|(uid, c)| {
            c.enchantment.as_ref().map(|id| Enchanted {
                uid: uid as u32,
                id: id.clone(),
                amount: c.enchantment_amount.unwrap_or(0),
            })
        })
        .collect();
    let relics: Vec<RelicInstance> = snap
        .relics
        .iter()
        .map(|r| {
            let mut held = RelicInstance::new(&r.id);
            held.counter = r.counter.unwrap_or(0);
            held
        })
        .collect();
    let spawns: Vec<MonsterSpawn> = snap.monsters.iter().map(|m| spawn_of(m, dbs)).collect();
    let slot_names: Vec<&str> = dbs
        .encounter_slots
        .get(&fight.encounter_id)
        .map(|v| v.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let mut combat = Combat::new(dbs.cards.clone(), combat_setup, rngs)
        .map_err(build("deck"))?
        .with_effects(dbs.effects.clone())
        .with_powers(dbs.powers.clone())
        .map_err(build("powers"))?
        .with_potion_pool(&pools.potions, &[])
        .with_potions(dbs.potions.clone(), dbs.potion_fx.clone(), belt_of(fight))
        .map_err(build("potions"))?
        .with_relics(dbs.relics.clone(), relics)
        .map_err(build("relics"))?
        .with_enchantments(dbs.enchantments.clone(), &enchanted)
        .map_err(build("enchantments"))?
        .with_room(room_of(&snap.room_type)?)
        .with_gold(snap.player.gold)
        .with_encounter_slots(&slot_names)
        .with_monsters(
            &dbs.monsters,
            dbs.monster_fx.clone(),
            &spawns,
            snap.ascension,
        )
        .map_err(build("monsters"))?;
    combat.player_mut().hp = snap.player.hp;
    Ok(combat)
}

/// Reads each encounter's `slots` from `encounters.json`: the order `Enemies` keeps
/// (`CombatState.SortEnemiesBySlotName`) and the places a monster may summon into.
fn load_encounter_slots(path: &Path) -> Result<HashMap<String, Vec<String>>, ReplayError> {
    let text = std::fs::read_to_string(path).map_err(build("encounters"))?;
    let json: Value = serde_json::from_str(&text).map_err(build("encounters"))?;
    let list = json["encounters"].as_array().or(json.as_array());
    let list = list.ok_or_else(|| ReplayError::Build("encounters: no list".into()))?;
    Ok(list
        .iter()
        .filter_map(|e| {
            let slots = e["slots"].as_array()?;
            let names = slots.iter().filter_map(|n| n.as_str()).map(String::from);
            Some((e["id"].as_str()?.to_string(), names.collect()))
        })
        .collect())
}

/// What a state shows of one enemy, keyed by `Creature.CombatId`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnemyView {
    /// Current HP.
    pub hp: u32,
    /// Block.
    pub block: u32,
    /// The move it will make (`MonsterModel.NextMove.StateId`); `None` if the sim has none.
    pub move_id: Option<String>,
    /// Its powers as `(id, amount)`, sorted by id.
    pub powers: Vec<(String, i32)>,
}

/// The fields of a combat state the differential test compares, in one shape for the sim and for
/// a logged state, so a mismatch is a plain `assert_eq!` of two of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// The player's HP.
    pub hp: u32,
    /// The player's maximum HP.
    pub max_hp: u32,
    /// The player's block.
    pub block: u32,
    /// The player's energy.
    pub energy: u32,
    /// The hand as `(id, upgrade)`, in order.
    pub hand: Vec<(String, u8)>,
    /// The draw pile as `(id, upgrade)`, top first.
    pub draw: Vec<(String, u8)>,
    /// The discard pile, in order.
    pub discard: Vec<(String, u8)>,
    /// The exhaust pile, in order.
    pub exhaust: Vec<(String, u8)>,
    /// The player's powers as `(id, amount)`, sorted by id.
    pub powers: Vec<(String, i32)>,
    /// The potion belt: slot to potion id.
    pub potions: BTreeMap<usize, String>,
    /// The cards a pending choice offers as `(id, upgrade)`, sorted; `None` when none is open.
    pub choice: Option<Vec<(String, u8)>>,
    /// The enemies in the room that are alive, by combat id.
    pub enemies: BTreeMap<u32, EnemyView>,
}

impl View {
    /// Only the fields step 4.5a compared (HP, energy, hand, draw order and each enemy's HP,
    /// block and move), the rest blanked, so the opening test keeps its meaning.
    pub fn core(&self) -> View {
        View {
            hp: self.hp,
            max_hp: 0,
            block: 0,
            energy: self.energy,
            hand: self.hand.clone(),
            draw: self.draw.clone(),
            discard: Vec::new(),
            exhaust: Vec::new(),
            powers: Vec::new(),
            potions: BTreeMap::new(),
            choice: None,
            enemies: self
                .enemies
                .iter()
                .map(|(&id, e)| {
                    (
                        id,
                        EnemyView {
                            powers: Vec::new(),
                            ..e.clone()
                        },
                    )
                })
                .collect(),
        }
    }
}

/// A sim key for an enemy the logged game has no creature for (a sim-only spawn), so it shows as
/// an extra enemy in the comparison.
const SIM_ONLY: u32 = 1_000_000;

/// Maps the sim's enemy indices to the game's `CombatId`s. The sim's `enemies` never reorders or
/// drops a creature, so an index is stable, while the bridge drops dead ones and shifts the rest:
/// matching is by id, never by list position. The snapshot's monsters come first; a monster that
/// joins later (a summon, a split) is paired with its logged creature by [`SlotMap::learn`].
#[derive(Debug, Clone)]
pub struct SlotMap {
    keys: Vec<u32>,
}

impl SlotMap {
    /// The map of a fight at its start: sim enemy `i` is the snapshot's `i`th monster.
    pub fn of(fight: &Fight) -> Self {
        SlotMap {
            keys: fight
                .snapshot
                .monsters
                .iter()
                .map(|m| m.combat_id)
                .collect(),
        }
    }

    /// The map of a fight rebuilt from a live state: sim enemy `i` is the state's `i`th creature,
    /// whose combat ids are `keys`.
    pub fn from_keys(keys: Vec<u32>) -> Self {
        SlotMap { keys }
    }

    /// The sim index of a game creature, if the fight has it.
    pub fn index(&self, combat_id: u32) -> Option<usize> {
        self.keys.iter().position(|&c| c == combat_id)
    }

    /// The key a sim enemy is compared under: its combat id, or a [`SIM_ONLY`] key when the game
    /// has no creature for it.
    pub fn key(&self, index: usize) -> u32 {
        self.keys
            .get(index)
            .copied()
            .unwrap_or(SIM_ONLY + index as u32)
    }

    /// Every key in sim index order, for a report.
    pub fn keys(&self) -> &[u32] {
        &self.keys
    }

    /// Pairs each sim enemy the map does not know yet (a summon) with a logged creature it does
    /// not know either, in index order against ascending combat id, by monster id and slot name.
    /// A sim enemy with no such partner gets a sim-only key, so the comparison reports it.
    pub fn learn(&mut self, combat: &Combat, state: &Value) {
        let logged: Vec<(u32, Option<&str>, Option<&str>)> = state["battle"]["enemies"]
            .as_array()
            .map(|list| {
                let mut seen: Vec<_> = list
                    .iter()
                    .filter_map(|e| {
                        Some((
                            e["combat_id"].as_u64()? as u32,
                            e["debug"]["monster_id"].as_str(),
                            e["debug"]["slot_name"].as_str(),
                        ))
                    })
                    .filter(|(id, ..)| !self.keys.contains(id))
                    .collect();
                seen.sort_unstable_by_key(|(id, ..)| *id);
                seen
            })
            .unwrap_or_default();
        let mut taken: Vec<u32> = Vec::new();
        while self.keys.len() < combat.enemies().len() {
            let i = self.keys.len();
            let partner = logged.iter().find(|(id, monster, slot)| {
                !taken.contains(id)
                    && *monster == combat.monster_id(i)
                    && *slot == combat.slot_name(i)
            });
            match partner {
                Some((id, ..)) => {
                    taken.push(*id);
                    self.keys.push(*id);
                }
                None => self.keys.push(SIM_ONLY + i as u32),
            }
        }
    }
}

/// Finds a card of the fight by uid in any pile or among the cards a choice offers.
fn find_card(combat: &Combat, uid: u32) -> Option<CardInstance> {
    [
        PileKind::Hand,
        PileKind::Draw,
        PileKind::Discard,
        PileKind::Exhaust,
        PileKind::Play,
    ]
    .into_iter()
    .flat_map(|k| combat.pile(k).cards().iter())
    .chain(combat.offered_cards())
    .find(|c| c.uid == uid)
    .copied()
}

/// The cards the sim's pending choice offers, in the order it lists them: `(uid, id, upgrade)`.
pub fn sim_choice_cards(combat: &Combat) -> Vec<(u32, String, u8)> {
    combat
        .pending_choice()
        .map(|choice| {
            choice
                .options
                .iter()
                .filter_map(|&uid| {
                    let card = find_card(combat, uid)?;
                    Some((uid, combat.db().def(card.def).id.clone(), card.upgrade))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The sim's view of its own state.
pub fn view_of_sim(combat: &Combat, map: &SlotMap) -> View {
    let cards = |kind| -> Vec<(String, u8)> {
        combat
            .pile(kind)
            .cards()
            .iter()
            .map(|c| (combat.db().def(c.def).id.clone(), c.upgrade))
            .collect()
    };
    let powers = |creature: &crate::creature::Creature| -> Vec<(String, i32)> {
        let mut list: Vec<_> = creature
            .powers
            .iter()
            .map(|p| (p.id.clone(), p.amount))
            .collect();
        list.sort();
        list
    };
    let mut enemies = BTreeMap::new();
    for (i, creature) in combat.enemies().iter().enumerate() {
        if !combat.targetable(i) {
            continue;
        }
        enemies.insert(
            map.key(i),
            EnemyView {
                hp: creature.hp,
                block: creature.block,
                move_id: combat.next_move(i).map(str::to_string),
                powers: powers(creature),
            },
        );
    }
    let choice = combat.pending_choice().map(|_| {
        let mut offered: Vec<(String, u8)> = sim_choice_cards(combat)
            .into_iter()
            .map(|(_, id, up)| (id, up))
            .collect();
        offered.sort();
        offered
    });
    View {
        hp: combat.player().hp,
        max_hp: combat.player().max_hp,
        block: combat.player().block,
        energy: combat.energy(),
        hand: cards(PileKind::Hand),
        draw: cards(PileKind::Draw),
        discard: cards(PileKind::Discard),
        exhaust: cards(PileKind::Exhaust),
        powers: powers(combat.player()),
        potions: combat
            .belt()
            .iter()
            .enumerate()
            .filter_map(|(slot, p)| p.clone().map(|id| (slot, id)))
            .collect(),
        choice,
        enemies,
    }
}

/// The cards a logged state's open choice offers, as `(index, id, upgrade)` in the order the
/// game lists them: the `card_select` screen (a card's pick from a pile, a generated offer) or
/// the `hand_select` screen. `None` when no choice is open.
fn logged_choice(state: &Value) -> Option<Vec<(u64, String, u8)>> {
    let screen = ["card_select", "hand_select"]
        .into_iter()
        .map(|k| &state[k])
        .find(|s| s.is_object())?;
    screen["cards"]
        .as_array()?
        .iter()
        .enumerate()
        .map(|(pos, c)| {
            Some((
                c["index"].as_u64().unwrap_or(pos as u64),
                c["id"].as_str()?.to_string(),
                u8::from(c["is_upgraded"].as_bool().unwrap_or(false)),
            ))
        })
        .collect()
}

/// The logged choice as the sorted `(id, upgrade)` list a [`View`] holds.
fn choice_of_logged(state: &Value) -> Option<Vec<(String, u8)>> {
    let mut cards: Vec<(String, u8)> = logged_choice(state)?
        .into_iter()
        .map(|(_, id, up)| (id, up))
        .collect();
    cards.sort();
    Some(cards)
}

fn logged_powers(list: &Value) -> Option<Vec<(String, i32)>> {
    let mut powers: Vec<(String, i32)> = list
        .as_array()?
        .iter()
        .map(|p| Some((p["id"].as_str()?.to_string(), p["amount"].as_i64()? as i32)))
        .collect::<Option<_>>()?;
    powers.sort();
    Some(powers)
}

/// The same view of a logged compact state, from its `player` and `battle` blocks and the mod's
/// `debug` fields. `None` if the state has no combat view (no `battle`, no debug block: the
/// bridge's `card_select` screen has neither).
pub fn view_of_logged(state: &Value) -> Option<View> {
    let player = &state["player"];
    let debug = player.get("debug").filter(|d| d.is_object())?;
    let cards = |key: &str| -> Option<Vec<(String, u8)>> {
        debug[key]
            .as_array()?
            .iter()
            .map(|c| Some((c["id"].as_str()?.to_string(), c["upgrade"].as_u64()? as u8)))
            .collect()
    };
    let mut enemies = BTreeMap::new();
    for e in state["battle"]["enemies"].as_array()? {
        enemies.insert(
            e["combat_id"].as_u64()? as u32,
            EnemyView {
                hp: e["hp"].as_u64()? as u32,
                block: e["block"].as_u64()? as u32,
                move_id: e["debug"]["move_id"].as_str().map(str::to_string),
                powers: logged_powers(&e["debug"]["powers"])?,
            },
        );
    }
    let mut potions = BTreeMap::new();
    for p in player["potions"].as_array()? {
        potions.insert(p["slot"].as_u64()? as usize, p["id"].as_str()?.to_string());
    }
    Some(View {
        hp: player["hp"].as_u64()? as u32,
        max_hp: player["max_hp"].as_u64()? as u32,
        block: player["block"].as_u64()? as u32,
        energy: player["energy"].as_u64()? as u32,
        hand: cards("hand")?,
        draw: cards("draw_order")?,
        discard: cards("discard")?,
        exhaust: cards("exhaust")?,
        powers: logged_powers(&debug["powers"])?,
        potions,
        choice: choice_of_logged(state),
        enemies,
    })
}

/// Names every field in which the sim differs from the game, one line each, empty when they
/// agree. The game's value is the expected one.
pub fn diff(sim: &View, game: &View) -> Vec<String> {
    let mut lines = Vec::new();
    macro_rules! field {
        ($name:literal, $f:ident) => {
            if sim.$f != game.$f {
                lines.push(format!("{}: sim {:?}, game {:?}", $name, sim.$f, game.$f));
            }
        };
    }
    field!("player.hp", hp);
    field!("player.max_hp", max_hp);
    field!("player.block", block);
    field!("player.energy", energy);
    field!("player.hand", hand);
    field!("player.draw_order", draw);
    field!("player.discard", discard);
    field!("player.exhaust", exhaust);
    field!("player.powers", powers);
    field!("player.potions", potions);
    field!("choice", choice);
    let ids: std::collections::BTreeSet<u32> = sim
        .enemies
        .keys()
        .chain(game.enemies.keys())
        .copied()
        .collect();
    for id in ids {
        match (sim.enemies.get(&id), game.enemies.get(&id)) {
            (Some(s), Some(g)) => {
                if s.hp != g.hp {
                    lines.push(format!("enemy {id}.hp: sim {}, game {}", s.hp, g.hp));
                }
                if s.block != g.block {
                    lines.push(format!(
                        "enemy {id}.block: sim {}, game {}",
                        s.block, g.block
                    ));
                }
                if s.move_id != g.move_id {
                    lines.push(format!(
                        "enemy {id}.move: sim {:?}, game {:?}",
                        s.move_id, g.move_id
                    ));
                }
                if s.powers != g.powers {
                    lines.push(format!(
                        "enemy {id}.powers: sim {:?}, game {:?}",
                        s.powers, g.powers
                    ));
                }
            }
            (Some(s), None) => lines.push(format!("enemy {id}: only in the sim, {s:?}")),
            (None, Some(g)) => lines.push(format!("enemy {id}: only in the game, {g:?}")),
            (None, None) => {}
        }
    }
    lines
}

/// The combat id of the creature a logged action named by its entity id (`NIBBIT_0`), read from
/// the state the agent saw when it acted.
fn combat_id_of(state: &Value, entity_id: &str) -> Option<u32> {
    state["battle"]["enemies"]
        .as_array()?
        .iter()
        .find(|e| e["entity_id"].as_str() == Some(entity_id))?["combat_id"]
        .as_u64()
        .map(|id| id as u32)
}

/// One logged action, parsed from the payload the agent sent to the bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayAction {
    /// `play_card`: a hand index and, for a targeted card, the target's entity id.
    PlayCard {
        /// Index into the hand.
        card_index: usize,
        /// The target's entity id (`NIBBIT_0`).
        target: Option<String>,
    },
    /// `use_potion`: a belt slot and, for a targeted potion, the target's entity id.
    UsePotion {
        /// The belt slot.
        slot: usize,
        /// The target's entity id.
        target: Option<String>,
    },
    /// `end_turn`.
    EndTurn,
    /// `select_card`: answers a `card_select` screen with one of its cards.
    SelectCard {
        /// The card's `index` on the screen.
        index: u64,
    },
    /// `confirm_selection`: answers a `card_select` screen that takes several cards (Neow's Fury's
    /// "up to 2") with the cards `select_card` marked.
    ConfirmSelection,
    /// `combat_select_card`: marks one card on a `hand_select` screen; it counts once confirmed.
    CombatSelectCard {
        /// The card's `index` on the screen.
        card_index: u64,
    },
    /// `combat_confirm_selection`: answers the `hand_select` screen with the marked cards.
    CombatConfirm,
}

impl ReplayAction {
    /// Parses a logged action payload; an action the replay does not know is an error naming it.
    pub fn parse(action: &Value) -> Result<Self, String> {
        let number = |key: &str| {
            action[key]
                .as_u64()
                .ok_or_else(|| format!("action {action} has no {key}"))
        };
        let target = || action["target"].as_str().map(str::to_string);
        match action["action"].as_str() {
            Some("play_card") => Ok(ReplayAction::PlayCard {
                card_index: number("card_index")? as usize,
                target: target(),
            }),
            Some("use_potion") => Ok(ReplayAction::UsePotion {
                slot: number("slot")? as usize,
                target: target(),
            }),
            Some("end_turn") => Ok(ReplayAction::EndTurn),
            Some("select_card") => Ok(ReplayAction::SelectCard {
                index: number("index")?,
            }),
            Some("confirm_selection") => Ok(ReplayAction::ConfirmSelection),
            Some("combat_select_card") => Ok(ReplayAction::CombatSelectCard {
                card_index: number("card_index")?,
            }),
            Some("combat_confirm_selection") => Ok(ReplayAction::CombatConfirm),
            other => Err(format!("unknown action {other:?}")),
        }
    }
}

/// Where one step of a replay stopped agreeing with the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Divergence {
    /// Index into `Fight::steps` of the logged state compared: 0 is the opening, `k + 1` the state
    /// after step `k`'s action, and the fight's length is the outcome after the last action.
    pub state: usize,
    /// The run's step number of that state's step.
    pub run_step: u32,
    /// The action applied to reach it (`opening` for the first state).
    pub action: String,
    /// One line per field that differs, or the sim's refusal or panic text.
    pub diffs: Vec<String>,
}

/// How one fight replayed.
#[derive(Debug, Clone)]
pub struct FightReport {
    /// The fixture's file name.
    pub name: String,
    /// The (character, act) group the fight counts toward.
    pub group: Group,
    /// The encounter id.
    pub encounter: String,
    /// Comparisons the fight holds: the opening and one per action, less the last when the outcome
    /// is `unknown`.
    pub planned: usize,
    /// Comparisons made before the replay stopped, the divergent one included.
    pub compared: usize,
    /// Comparisons where the sim matched the game.
    pub agreed: usize,
    /// The first divergence; the replay stops there, because every later state would differ for
    /// the same reason.
    pub divergence: Option<Divergence>,
    /// What the sim could not model, as it reported at the end.
    pub unmodelled: Vec<String>,
    /// The sim enemy index to game combat id map at the end ([`SlotMap::keys`]).
    pub slot_keys: Vec<u32>,
}

impl FightReport {
    /// Comparisons never made because the replay had already diverged.
    pub fn not_reached(&self) -> usize {
        self.planned - self.compared
    }
}

/// Every fixture of the version, sorted by name; `sim_root` is `CARGO_MANIFEST_DIR`.
pub fn fixture_files(sim_root: &Path) -> Vec<PathBuf> {
    let dir = sim_root.join("tests/fixtures").join(VERSION).join("fights");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{dir:?}: {e}"))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
}

/// Runs `f`, turning a sim panic into an error text, so one unmodelled card cannot stop the
/// replay of the other fights.
fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => {
            let text = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            Err(format!("the sim panicked: {text}"))
        }
    }
}

/// The sim uid a logged pick stands for: the `n`th sim option with the card's id and upgrade,
/// where `n` is the card's rank among the logged cards of the same id and upgrade.
fn resolve_pick(combat: &Combat, state: &Value, index: u64) -> Result<u32, String> {
    let logged = logged_choice(state).ok_or("the logged state has no choice screen")?;
    let pos = logged
        .iter()
        .position(|(i, ..)| *i == index)
        .ok_or_else(|| format!("no card {index} on the choice screen"))?;
    let (_, id, upgrade) = &logged[pos];
    let rank = logged[..pos]
        .iter()
        .filter(|(_, i, u)| i == id && u == upgrade)
        .count();
    sim_choice_cards(combat)
        .into_iter()
        .filter(|(_, i, u)| i == id && u == upgrade)
        .nth(rank)
        .map(|(uid, ..)| uid)
        .ok_or_else(|| format!("the sim's choice does not offer {id} (upgrade {upgrade})"))
}

/// Applies one logged action to the sim. `state` is the state the agent saw; `marked` holds the
/// uids picked by `combat_select_card` until the confirm.
fn apply(
    combat: &mut Combat,
    map: &SlotMap,
    action: &ReplayAction,
    state: &Value,
    marked: &mut Vec<u32>,
) -> Result<(), String> {
    let target_of = |entity: &Option<String>| -> Result<Option<usize>, String> {
        let Some(entity) = entity else {
            return Ok(None);
        };
        let id = combat_id_of(state, entity).ok_or_else(|| format!("no enemy {entity}"))?;
        map.index(id)
            .map(Some)
            .ok_or_else(|| format!("{entity} (combat id {id}) is not in the sim"))
    };
    let refused = |e: PlayError| format!("the sim refused it: {e}");
    match action {
        ReplayAction::PlayCard { card_index, target } => {
            let target = target_of(target)?;
            combat.play(*card_index, target).map(drop).map_err(refused)
        }
        ReplayAction::UsePotion { slot, target } => {
            let target = target_of(target)?;
            combat.use_potion(*slot, target).map(drop).map_err(refused)
        }
        ReplayAction::EndTurn => combat.end_turn().map(drop).map_err(refused),
        ReplayAction::SelectCard { index } => {
            let uid = resolve_pick(combat, state, *index)?;
            if combat.pending_choice().is_some_and(|c| !c.single_pick()) {
                // A screen for several cards: the click toggles a mark, `confirm_selection` answers.
                match marked.iter().position(|&m| m == uid) {
                    Some(at) => drop(marked.remove(at)),
                    None => marked.push(uid),
                }
                return Ok(());
            }
            combat.choose(&[uid]).map(drop).map_err(refused)
        }
        ReplayAction::ConfirmSelection => {
            let picks = std::mem::take(marked);
            combat.choose(&picks).map(drop).map_err(refused)
        }
        ReplayAction::CombatSelectCard { card_index } => {
            // The screen lists the cards still unmarked, so a click on an index it no longer has
            // reaches nothing: the game ignores it (`changed: false`; found by 4.5c2 in 3 fights).
            let on_screen = logged_choice(state)
                .is_some_and(|cards| cards.iter().any(|(i, ..)| i == card_index));
            if !on_screen {
                return Ok(());
            }
            let uid = resolve_pick(combat, state, *card_index)?;
            // On a one-pick screen a second click moves the mark to the new card. Cards that look
            // alike show no change, so the bridge logs the click as `changed: false` (found by 4.5c2
            // in Burning Pact's exhaust screens).
            if combat.pending_choice().is_some_and(Choice::single_pick) {
                marked.clear();
            }
            marked.push(uid);
            Ok(())
        }
        ReplayAction::CombatConfirm => {
            let picks = std::mem::take(marked);
            combat.choose(&picks).map(drop).map_err(refused)
        }
    }
}

/// Compares the sim with one logged state: every field when the state has a combat view, only the
/// open choice when it has none (the bridge's `card_select` screen).
///
///
/// There is no allowance for a state read mid-action: the recorder only logs a state once the game's
/// action queue is idle (`actions_running`, step 4.5c), so every field must match.
fn compare(combat: &Combat, map: &mut SlotMap, state: &Value) -> Vec<String> {
    map.learn(combat, state);
    let sim = view_of_sim(combat, map);
    let Some(game) = view_of_logged(state) else {
        return match choice_of_logged(state) {
            Some(offered) if Some(&offered) == sim.choice.as_ref() => Vec::new(),
            Some(offered) => vec![format!("choice: sim {:?}, game {offered:?}", sim.choice)],
            None => vec!["the logged state has no combat view and no choice".to_string()],
        };
    };
    let mut lines = diff(&sim, &game);
    lines.extend(unmodelled_resources(state));
    lines
}

/// The character resources a logged state shows that the sim does not model yet: Defect orbs and
/// their slots, Regent stars, Necrobinder pets (`McpMod.StateBuilder.cs`: the mod writes each only
/// for a character that has it, so an Ironclad state never shows one). Without this line a fight
/// of those characters could agree while the sim ignores the resource. Each character's sub-step of
/// step 4.7 (4.7e orbs, 4.7f stars, 4.7g pets) models its resource and drops its key from here.
fn unmodelled_resources(state: &Value) -> Vec<String> {
    let player = &state["player"];
    [
        ("orbs", "orbs"),
        ("orb_slots", "orb slots"),
        ("stars", "stars"),
        ("pets", "pets"),
    ]
    .iter()
    .filter(|(key, _)| !player[*key].is_null())
    .map(|(key, what)| {
        format!(
            "player.{key}: the sim models no {what}, game {}",
            player[*key]
        )
    })
    .collect()
}

/// Steps one fight through its logged actions in the sim and compares the sim with the game after
/// each. The opening is compared first (the sim after `start_turn` against step 0's state); then
/// each step's action is applied and the sim is compared with the next step's state, or, after
/// the last action, with the fight's outcome (skipped when it is `unknown`). A
/// `combat_select_card` only marks a card on the screen, whose next state shows the confirm
/// screen, so it is checked for being accepted and its state is not compared. The replay stops at
/// the first divergence.
///
/// Errors only when the fight cannot be built; a sim refusal or panic is a divergence.
pub fn replay_fight(name: &str, fight: &Fight, dbs: &Dbs) -> Result<FightReport, ReplayError> {
    if fight.steps.is_empty() {
        return Err(ReplayError::Build(format!("{name} has no steps")));
    }
    let mut combat = setup(fight, dbs)?;
    let mut map = SlotMap::of(fight);
    let n = fight.steps.len();
    let unknown = fight.outcome == "unknown";
    let mut report = FightReport {
        name: name.to_string(),
        group: fight.group(),
        encounter: fight.encounter_id.clone(),
        planned: 1 + n - usize::from(unknown),
        compared: 0,
        agreed: 0,
        divergence: None,
        unmodelled: Vec::new(),
        slot_keys: Vec::new(),
    };
    let mut marked: Vec<u32> = Vec::new();

    for k in 0..=n {
        if report.divergence.is_some() || (k == n && unknown) {
            break;
        }
        let (action_text, diffs) = if k == 0 {
            let opening = guard(|| {
                combat.start_turn();
                Ok(compare(&combat, &mut map, &fight.steps[0].state))
            });
            ("opening".to_string(), opening)
        } else {
            let step = &fight.steps[k - 1];
            let result = guard(|| {
                let action = ReplayAction::parse(&step.action)?;
                // A click the game ignored on a one-pick screen is not an action: the sim keeps its
                // choice open. On a screen for several cards a click marks, and the screen looks
                // the same afterwards, so it is never skipped.
                let one_pick = combat.pending_choice().is_some_and(Choice::single_pick);
                if !(one_pick
                    && fight
                        .steps
                        .get(k)
                        .is_some_and(|next| stuck_click(step, next)))
                {
                    apply(&mut combat, &map, &action, &step.state, &mut marked)?;
                }
                Ok(if matches!(action, ReplayAction::CombatSelectCard { .. }) {
                    Vec::new()
                } else if k == n {
                    outcome_diff(&combat, &fight.outcome)
                } else {
                    compare(&combat, &mut map, &fight.steps[k].state)
                })
            });
            (step.action.to_string(), result)
        };
        report.compared += 1;
        let diffs = diffs.unwrap_or_else(|e| vec![e]);
        if diffs.is_empty() {
            report.agreed += 1;
        } else {
            report.divergence = Some(Divergence {
                state: k,
                run_step: fight.steps[k.min(n - 1)].step,
                action: action_text,
                diffs,
            });
        }
    }
    report.unmodelled = combat.unmodelled().to_vec();
    report.slot_keys = map.keys().to_vec();
    Ok(report)
}

/// Whether `step`'s `select_card` was ignored by the game: the bridge saw no change and the next
/// state shows the very same card screen. The recorder logs such a click and the agent clicks
/// again, so a replay that applied both would answer the choice twice (found by step 4.5c2 in the
/// Skill Potion and Power Potion screens of two fights). It needs both signs: an `end_turn` can log
/// `changed: false` after a real change (`bot/bridge/client.py`, `_advanced`).
fn stuck_click(step: &Step, next: &Step) -> bool {
    !step.changed
        && step.action["action"] == "select_card"
        && logged_choice(&step.state).is_some()
        && logged_choice(&step.state) == logged_choice(&next.state)
}

/// The diff of the sim's fight state against the logged outcome (`won` or `lost`).
fn outcome_diff(combat: &Combat, outcome: &str) -> Vec<String> {
    let sim = match combat.state() {
        FightState::Won => "won",
        FightState::Lost => "lost",
        FightState::Ongoing => "ongoing",
    };
    if sim == outcome {
        Vec::new()
    } else {
        vec![format!("outcome: sim {sim}, game {outcome}")]
    }
}

/// The 95% Wilson score interval of `k` successes in `n` trials, as `(low, high)`.
fn wilson(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (k, n, z) = (k as f64, n as f64, 1.96_f64);
    let p = k / n;
    let denom = 1.0 + z * z / n;
    let centre = (p + z * z / (2.0 * n)) / denom;
    let half = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt() / denom;
    (centre - half, centre + half)
}

/// A fixture the sim could not build a fight for (an unmodelled monster, card or relic, or a
/// character the data lacks). It counts toward no group's agreement; it is an error only when its
/// group is asserted ([`floor_failures`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotBuilt {
    /// The fixture's file name.
    pub name: String,
    /// The encounter id.
    pub encounter: String,
    /// The group the fixture belongs to.
    pub group: Group,
    /// Why the sim refused, naming what it lacks.
    pub reason: String,
}

/// What [`replay_fights`] made of a set of fixtures.
#[derive(Debug, Clone, Default)]
pub struct Replayed {
    /// The fights that were built and replayed, in the order given.
    pub reports: Vec<FightReport>,
    /// The fights the sim could not build, in the order given.
    pub not_built: Vec<NotBuilt>,
}

/// Replays each fight; one the sim cannot build is listed in [`Replayed::not_built`] instead of
/// stopping the others.
pub fn replay_fights(fights: &[(String, Fight)], dbs: &Dbs) -> Replayed {
    let mut out = Replayed::default();
    for (name, fight) in fights {
        match replay_fight(name, fight, dbs) {
            Ok(report) => out.reports.push(report),
            Err(e) => out.not_built.push(NotBuilt {
                name: name.clone(),
                encounter: fight.encounter_id.clone(),
                group: fight.group(),
                reason: e.to_string(),
            }),
        }
    }
    out
}

/// What one (character, act) group holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupTotals {
    /// Fixtures in the group, built or not.
    pub fights: usize,
    /// Fixtures the sim could build.
    pub built: usize,
    /// Comparisons planned over the built fights.
    pub planned: usize,
    /// Comparisons where the sim matched the game.
    pub agreed: usize,
}

/// The totals of every group that has a fixture.
pub fn group_totals(replayed: &Replayed) -> BTreeMap<Group, GroupTotals> {
    let mut totals: BTreeMap<Group, GroupTotals> = BTreeMap::new();
    for r in &replayed.reports {
        let t = totals.entry(r.group.clone()).or_default();
        t.fights += 1;
        t.built += 1;
        t.planned += r.planned;
        t.agreed += r.agreed;
    }
    for n in &replayed.not_built {
        totals.entry(n.group.clone()).or_default().fights += 1;
    }
    totals
}

/// Which groups must reach the 99% floor (`sim/tests/fixtures/<version>/asserted_groups.json`).
/// A group is added in the PR that first reaches the floor, and never removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertedGroups {
    /// The fewest fixtures an asserted group may have, so a floor never rests on a handful of fights.
    pub min_fights: usize,
    /// The groups, each with the sub-step that added it (kept in the file, not here).
    pub groups: std::collections::BTreeSet<Group>,
}

#[derive(Deserialize)]
struct RawAsserted {
    game_version: String,
    min_fights: usize,
    asserted: Vec<RawAssertedGroup>,
}

#[derive(Deserialize)]
struct RawAssertedGroup {
    character: String,
    act: u8,
}

/// Reads `tests/fixtures/<version>/asserted_groups.json`; `sim_root` is `CARGO_MANIFEST_DIR`.
///
/// # Errors
/// `Load` when the file is missing or malformed, `Version` when it is for another game version.
pub fn asserted_groups(sim_root: &Path) -> Result<AssertedGroups, ReplayError> {
    let path = sim_root
        .join("tests/fixtures")
        .join(VERSION)
        .join("asserted_groups.json");
    let text =
        std::fs::read_to_string(&path).map_err(|e| ReplayError::Load(format!("{path:?}: {e}")))?;
    let raw: RawAsserted =
        serde_json::from_str(&text).map_err(|e| ReplayError::Load(format!("{path:?}: {e}")))?;
    if raw.game_version != VERSION {
        return Err(ReplayError::Version {
            found: raw.game_version,
        });
    }
    Ok(AssertedGroups {
        min_fights: raw.min_fights,
        groups: raw
            .asserted
            .into_iter()
            .map(|g| Group {
                character: g.character,
                act: g.act,
            })
            .collect(),
    })
}

/// Why an asserted group fails its floor, one line each; empty when every asserted group has at
/// least `min_fights` fixtures, builds all of them, and agrees on at least 99% of its comparisons.
pub fn floor_failures(
    totals: &BTreeMap<Group, GroupTotals>,
    asserted: &AssertedGroups,
) -> Vec<String> {
    let mut failures = Vec::new();
    for group in &asserted.groups {
        let label = format!("({}, act {})", group.character, group.act);
        let t = totals.get(group).copied().unwrap_or_default();
        if t.fights < asserted.min_fights {
            failures.push(format!(
                "{label}: {} fixtures, at least {} needed: record fights for it",
                t.fights, asserted.min_fights
            ));
        }
        if t.built < t.fights {
            failures.push(format!(
                "{label}: {} of {} fixtures could not be built",
                t.fights - t.built,
                t.fights
            ));
        }
        if t.agreed * 100 < t.planned * 99 {
            failures.push(format!(
                "{label}: agreement fell below 99%: {} of {}",
                t.agreed, t.planned
            ));
        }
    }
    failures
}

/// The text of `results/<version>/differential.txt`: one row per (character, act) group with its
/// agreement and Wilson interval and whether its floor is asserted, the fights the sim could not
/// build, one row per fight, then each divergence with its fight, step, action and fields.
/// Deterministic: the same input gives the same text.
pub fn render_report(replayed: &Replayed, asserted: &AssertedGroups) -> String {
    let reports = &replayed.reports;
    let planned: usize = reports.iter().map(|r| r.planned).sum();
    let compared: usize = reports.iter().map(|r| r.compared).sum();
    let agreed: usize = reports.iter().map(|r| r.agreed).sum();
    let mut out = String::new();
    out.push_str(&format!("Differential test, game {VERSION}\n"));
    out.push_str(&format!(
        "{} fights replayed, {} not built, {planned} planned comparisons, {compared} made, {agreed} agreed, {} not reached\n",
        reports.len(),
        replayed.not_built.len(),
        planned - compared
    ));
    out.push_str(&format!(
        "Fights with no divergence: {} of {}\n\n",
        reports.iter().filter(|r| r.divergence.is_none()).count(),
        reports.len()
    ));
    out.push_str(
        "group | fights | built | planned | agreed | agreement (95% Wilson; steps of one fight are not independent) | floor\n",
    );
    for (group, t) in group_totals(replayed) {
        let (low, high) = wilson(t.agreed, t.planned);
        let floor = if asserted.groups.contains(&group) {
            "asserted 99%"
        } else {
            "reported"
        };
        out.push_str(&format!(
            "{} act {} | {} | {} | {} | {} | {:.1}% ({:.1}% to {:.1}%) | {floor}\n",
            group.character,
            group.act,
            t.fights,
            t.built,
            t.planned,
            t.agreed,
            100.0 * t.agreed as f64 / t.planned.max(1) as f64,
            100.0 * low,
            100.0 * high
        ));
    }
    if !replayed.not_built.is_empty() {
        out.push_str("\nNot built\n");
        for n in &replayed.not_built {
            out.push_str(&format!(
                "{} ({}, {} act {}): {}\n",
                n.name, n.encounter, n.group.character, n.group.act, n.reason
            ));
        }
    }
    out.push_str("\nfight | planned | agreed | not reached | first divergent state\n");
    let mut sorted: Vec<&FightReport> = reports.iter().collect();
    sorted.sort_by(|a, b| (&a.group, &a.name).cmp(&(&b.group, &b.name)));
    for r in &sorted {
        let first = r
            .divergence
            .as_ref()
            .map_or("none".to_string(), |d| d.state.to_string());
        out.push_str(&format!(
            "{} ({}) | {} | {} | {} | {first}\n",
            r.name,
            r.encounter,
            r.planned,
            r.agreed,
            r.not_reached()
        ));
    }
    out.push_str("\nDivergences\n");
    for r in &sorted {
        let Some(d) = &r.divergence else { continue };
        out.push_str(&format!(
            "\n{} ({})\n  state {} (run step {}), after {}\n",
            r.name, r.encounter, d.state, d.run_step, d.action
        ));
        for line in &d.diffs {
            out.push_str(&format!("    {line}\n"));
        }
        for note in &r.unmodelled {
            out.push_str(&format!("    sim note: {note}\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn step(action: Value, changed: bool, screen: Value) -> Step {
        Step {
            step: 1,
            state: json!({ "card_select": { "cards": screen } }),
            action,
            changed,
            error: None,
        }
    }

    fn cards(ids: &[&str]) -> Value {
        ids.iter()
            .enumerate()
            .map(|(i, id)| json!({ "index": i, "id": id, "is_upgraded": false }))
            .collect()
    }

    #[test]
    fn a_select_card_the_game_ignored_is_a_stuck_click() {
        let click = json!({ "action": "select_card", "index": 0 });
        let a = step(click.clone(), false, cards(&["BASH", "ANGER"]));
        let same = step(click.clone(), true, cards(&["BASH", "ANGER"]));
        let other = step(click.clone(), true, cards(&["BASH", "CLASH"]));
        assert!(stuck_click(&a, &same));
        assert!(
            !stuck_click(&a, &other),
            "a different screen is a real answer"
        );
        let worked = step(click, true, cards(&["BASH", "ANGER"]));
        assert!(
            !stuck_click(&worked, &same),
            "a click that changed is applied"
        );
    }

    #[test]
    fn only_select_card_can_be_a_stuck_click() {
        let end = json!({ "action": "end_turn" });
        let a = step(end.clone(), false, cards(&["BASH"]));
        let b = step(end, true, cards(&["BASH"]));
        assert!(!stuck_click(&a, &b));
    }

    fn totals_of(fights: usize, built: usize, planned: usize, agreed: usize) -> GroupTotals {
        GroupTotals {
            fights,
            built,
            planned,
            agreed,
        }
    }

    #[test]
    fn an_asserted_group_fails_on_an_unbuilt_fight_or_too_few_fights() {
        let group = Group {
            character: "SILENT".to_string(),
            act: 2,
        };
        let asserted = AssertedGroups {
            min_fights: 20,
            groups: [group.clone()].into(),
        };
        let check =
            |t: GroupTotals| floor_failures(&BTreeMap::from([(group.clone(), t)]), &asserted);
        assert!(check(totals_of(20, 20, 400, 396)).is_empty());
        let few = check(totals_of(19, 19, 400, 400));
        assert!(few.len() == 1 && few[0].contains("19 fixtures"), "{few:?}");
        let unbuilt = check(totals_of(21, 20, 400, 400));
        assert!(
            unbuilt.len() == 1 && unbuilt[0].contains("1 of 21"),
            "{unbuilt:?}"
        );
        let low = check(totals_of(20, 20, 400, 395));
        assert!(low.len() == 1 && low[0].contains("395 of 400"), "{low:?}");
        // A group with no fixture at all fails the minimum, never passes by being absent.
        let none = floor_failures(&BTreeMap::new(), &asserted);
        assert!(none.iter().any(|l| l.contains("0 fixtures")), "{none:?}");
        // An unasserted group is never a failure.
        let free = AssertedGroups {
            min_fights: 20,
            groups: Default::default(),
        };
        assert!(
            floor_failures(&BTreeMap::from([(group, totals_of(1, 0, 0, 0))]), &free).is_empty()
        );
    }

    fn view() -> View {
        View {
            hp: 10,
            max_hp: 80,
            block: 0,
            energy: 3,
            hand: vec![("BASH".into(), 0)],
            draw: Vec::new(),
            discard: Vec::new(),
            exhaust: Vec::new(),
            powers: Vec::new(),
            potions: BTreeMap::new(),
            choice: None,
            enemies: BTreeMap::from([(
                1,
                EnemyView {
                    hp: 20,
                    block: 0,
                    move_id: Some("BITE".into()),
                    powers: Vec::new(),
                },
            )]),
        }
    }

    #[test]
    fn confirm_selection_is_the_answer_to_a_screen_for_several_cards() {
        assert_eq!(
            ReplayAction::parse(&json!({"action": "confirm_selection"})).unwrap(),
            ReplayAction::ConfirmSelection
        );
    }

    #[test]
    fn parse_reads_each_logged_action() {
        let p = |v: Value| ReplayAction::parse(&v).unwrap();
        assert_eq!(
            p(json!({"action": "play_card", "card_index": 2, "target": "NIBBIT_0"})),
            ReplayAction::PlayCard {
                card_index: 2,
                target: Some("NIBBIT_0".into())
            }
        );
        assert_eq!(
            p(json!({"action": "use_potion", "slot": 1})),
            ReplayAction::UsePotion {
                slot: 1,
                target: None
            }
        );
        assert_eq!(p(json!({"action": "end_turn"})), ReplayAction::EndTurn);
        assert_eq!(
            p(json!({"action": "select_card", "index": 3})),
            ReplayAction::SelectCard { index: 3 }
        );
        assert_eq!(
            p(json!({"action": "combat_select_card", "card_index": 0})),
            ReplayAction::CombatSelectCard { card_index: 0 }
        );
        assert_eq!(
            p(json!({"action": "combat_confirm_selection"})),
            ReplayAction::CombatConfirm
        );
    }

    #[test]
    fn parse_refuses_an_unknown_action_and_a_missing_field() {
        assert!(ReplayAction::parse(&json!({"action": "dance"})).is_err());
        assert!(ReplayAction::parse(&json!({"action": "play_card"})).is_err());
    }

    #[test]
    fn diff_is_empty_for_equal_views_and_names_each_differing_field() {
        assert!(diff(&view(), &view()).is_empty());
        let mut sim = view();
        sim.hp = 9;
        sim.enemies.get_mut(&1).unwrap().block = 5;
        sim.enemies.insert(
            7,
            EnemyView {
                hp: 1,
                block: 0,
                move_id: None,
                powers: Vec::new(),
            },
        );
        let lines = diff(&sim, &view());
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("player.hp: sim 9, game 10"))
        );
        assert!(lines.iter().any(|l| l.starts_with("enemy 1.block")));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("enemy 7: only in the sim"))
        );
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn a_target_entity_id_resolves_through_the_logged_enemies() {
        let state = json!({"battle": {"enemies": [
            {"entity_id": "NIBBIT_0", "combat_id": 4},
            {"entity_id": "NIBBIT_1", "combat_id": 5},
        ]}});
        assert_eq!(combat_id_of(&state, "NIBBIT_1"), Some(5));
        assert_eq!(combat_id_of(&state, "NIBBIT_9"), None);
    }

    #[test]
    fn wilson_interval_brackets_the_rate_and_widens_for_few_trials() {
        let (lo, hi) = wilson(90, 100);
        assert!(lo < 0.9 && 0.9 < hi);
        let (lo_small, hi_small) = wilson(9, 10);
        assert!(hi_small - lo_small > hi - lo);
    }
}
