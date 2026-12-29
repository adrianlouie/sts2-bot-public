//! Potions: the data for each potion (`data/<version>/potions.json`) and which of their hooks the
//! sim handles.
//!
//! Sits beside `relic` under `combat`. What a potion *does* when drunk is an effect program in
//! `effects/potions.toml` (4.3d4a) run by `combat`; the numbers it uses (Block Potion's 12, Fire
//! Potion's 20) come from [`PotionDb`], so a patch that retunes a potion needs no code change.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;

use serde::Deserialize;

use crate::effect::Op;
use crate::rng::Rng;

pub use crate::power::HookStatus;

/// When the game lets a potion be used (`PotionModel.Usage`, `PotionUsage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum PotionUsage {
    /// Only in a fight, on the player's turn.
    CombatOnly,
    /// In a fight or out of one.
    AnyTime,
    /// The game uses it itself (Fairy in a Bottle); a player can never use it by hand.
    Automatic,
}

/// What a potion is thrown at (`PotionModel.TargetType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum PotionTarget {
    /// The player; in a one-player fight the target is the player and needs no choice.
    AnyPlayer,
    /// One living enemy, chosen by the player.
    AnyEnemy,
    /// Every enemy.
    AllEnemies,
    /// The owner only (Fairy in a Bottle).
    #[serde(rename = "Self")]
    Myself,
    /// No creature at all (Foul Potion out of combat, at the merchant).
    TargetedNoCreature,
}

/// What `potions.json` says about one potion.
#[derive(Debug, Clone, PartialEq)]
pub struct PotionDef {
    /// The id, e.g. `BLOCK_POTION`.
    pub id: String,
    /// The pool it comes from, e.g. `SHARED_POTION_POOL`.
    pub pool: String,
    /// The playable character it belongs to, lowercase as the data has it; `None` for shared,
    /// event, token and deprecated potions, and in data extracted before the field existed.
    pub character: Option<String>,
    /// Common, Uncommon, Rare, Event, Token or none (the deprecated potion).
    pub rarity: Option<String>,
    /// When it can be used.
    pub usage: PotionUsage,
    /// What it is used on.
    pub target: PotionTarget,
    /// The `DynamicVars` by name with their base value, e.g. `Block` 12.
    pub vars: BTreeMap<String, f64>,
    /// The hooks the potion's class overrides; compared with [`potion_hook_coverage`] so a patch
    /// that gives a potion a new hook fails a test instead of being ignored.
    pub overrides: Vec<String>,
    /// Whether a fight can roll it (`PotionModel.CanBeGeneratedInCombat`).
    pub can_be_generated_in_combat: bool,
    /// Its position in the pool's `GenerateAllPotions` order, which generation draws from (not id
    /// order). `None` in data extracted before the dump wrote it.
    pub pool_index: Option<u32>,
}

/// Why `potions.json` could not be used.
#[derive(Debug)]
pub enum PotionDbError {
    /// The file could not be read.
    Io(String),
    /// The JSON is not the expected shape, or holds a usage or target the sim does not know.
    Parse(String),
    /// A potion id that the data does not have.
    UnknownPotion(String),
    /// A character with no potions in the data.
    UnknownCharacter(String),
    /// A character whose potions span more than one pool.
    AmbiguousCharacterPool(String),
    /// A potion that generation needs has no `pool_index` (data from an older dump): the game's
    /// order is unknown, and id order would roll different potions.
    MissingPoolOrder(String),
}

impl fmt::Display for PotionDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PotionDbError::Io(e) => write!(f, "cannot read potion data: {e}"),
            PotionDbError::Parse(e) => write!(f, "cannot parse potion data: {e}"),
            PotionDbError::UnknownPotion(id) => write!(f, "unknown potion id {id:?}"),
            PotionDbError::UnknownCharacter(c) => {
                write!(f, "character {c} has no potions in the data")
            }
            PotionDbError::AmbiguousCharacterPool(c) => {
                write!(f, "character {c} has potions in more than one pool")
            }
            PotionDbError::MissingPoolOrder(id) => {
                write!(f, "potion {id:?} has no pool_index: re-extract the data")
            }
        }
    }
}

impl std::error::Error for PotionDbError {}

#[derive(Deserialize)]
struct RawFile {
    game_version: String,
    potions: Vec<RawPotion>,
}

#[derive(Deserialize)]
struct RawPotion {
    id: String,
    pool: String,
    #[serde(default)]
    character: Option<String>,
    rarity: Option<String>,
    usage: PotionUsage,
    target: PotionTarget,
    overrides: Vec<String>,
    vars: Vec<RawVar>,
    can_be_generated_in_combat: bool,
    #[serde(default)]
    pool_index: Option<u32>,
}

#[derive(Deserialize)]
struct RawVar {
    name: String,
    base: f64,
}

/// Every potion of one game version, by id.
#[derive(Debug, Clone, Default)]
pub struct PotionDb {
    game_version: String,
    defs: BTreeMap<String, PotionDef>,
}

impl PotionDb {
    /// Reads `data/<version>/potions.json` from a file.
    pub fn load(path: &Path) -> Result<Self, PotionDbError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| PotionDbError::Io(format!("{}: {e}", path.display())))?;
        Self::from_json_str(&text)
    }

    /// Parses the text of `potions.json`.
    pub fn from_json_str(text: &str) -> Result<Self, PotionDbError> {
        let raw: RawFile =
            serde_json::from_str(text).map_err(|e| PotionDbError::Parse(e.to_string()))?;
        let game_version = raw.game_version;
        let defs = raw
            .potions
            .into_iter()
            .map(|p| {
                let vars = p.vars.into_iter().map(|v| (v.name, v.base)).collect();
                (
                    p.id.clone(),
                    PotionDef {
                        id: p.id,
                        pool: p.pool,
                        character: p.character,
                        rarity: p.rarity,
                        usage: p.usage,
                        target: p.target,
                        vars,
                        overrides: p.overrides,
                        can_be_generated_in_combat: p.can_be_generated_in_combat,
                        pool_index: p.pool_index,
                    },
                )
            })
            .collect();
        Ok(PotionDb { game_version, defs })
    }

    /// The game version the data was extracted from.
    pub fn game_version(&self) -> &str {
        &self.game_version
    }

    /// The definition of a potion, or an error naming the id.
    pub fn get(&self, id: &str) -> Result<&PotionDef, PotionDbError> {
        self.defs
            .get(id)
            .ok_or_else(|| PotionDbError::UnknownPotion(id.to_string()))
    }

    /// The potion pool of a playable character, read from the data (`CharacterModel.PotionPool`):
    /// the one pool all the potions that name the character share. `character` is the bridge's
    /// name (`IRONCLAD`); the data's is lowercase.
    ///
    /// # Errors
    /// `UnknownCharacter` when no potion names it, `AmbiguousCharacterPool` when they span pools.
    pub fn character_pool(&self, character: &str) -> Result<&str, PotionDbError> {
        let wanted = character.to_ascii_lowercase();
        let mut pools = self
            .defs
            .values()
            .filter(|d| d.character.as_deref() == Some(wanted.as_str()))
            .map(|d| d.pool.as_str());
        let first = pools
            .next()
            .ok_or_else(|| PotionDbError::UnknownCharacter(character.to_string()))?;
        if pools.any(|p| p != first) {
            return Err(PotionDbError::AmbiguousCharacterPool(character.to_string()));
        }
        Ok(first)
    }

    /// Every potion, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &PotionDef> {
        self.defs.values()
    }

    /// The potions a random roll draws from, in the game's order
    /// (`PotionFactory.GetPotionOptions`): the character's pool minus `locked` (the epoch filter,
    /// `IroncladPotionPool.GetUnlockedPotions`), then the shared pool, each in `GenerateAllPotions`
    /// order. The out-of-combat roll does not filter `CanBeGeneratedInCombat`, so Fairy in a Bottle
    /// is in the list. Fails with [`PotionDbError::MissingPoolOrder`] when a potion has no
    /// `pool_index`, and with `UnknownPotion` for a locked id the data lacks.
    pub fn generation_options(
        &self,
        character_pool: &str,
        locked: &[&str],
    ) -> Result<Vec<String>, PotionDbError> {
        for id in locked {
            self.get(id)?;
        }
        let mut options = Vec::new();
        for pool in [character_pool, "SHARED_POTION_POOL"] {
            let mut members: Vec<(u32, &PotionDef)> = Vec::new();
            for def in self.defs.values().filter(|d| d.pool == pool) {
                if locked.contains(&def.id.as_str()) {
                    continue;
                }
                let at = def
                    .pool_index
                    .ok_or_else(|| PotionDbError::MissingPoolOrder(def.id.clone()))?;
                members.push((at, def));
            }
            members.sort_by_key(|(at, _)| *at);
            options.extend(members.into_iter().map(|(_, d)| d.id.clone()));
        }
        Ok(options)
    }

    /// One random potion from `options` (`PotionFactory.CreateRandomPotions`, `count` = 1): a float
    /// picks the rarity (at most 0.1 Rare, at most 0.35 Uncommon, else Common), then `NextItem`
    /// picks among the options of that rarity, drawing even for a single one. `None` when none has
    /// that rarity (the game would return a default and fail), without the second draw.
    pub fn roll_potion(&self, options: &[String], rng: &mut Rng) -> Option<String> {
        let f = rng.next_float();
        let rarity = if f <= 0.1_f32 {
            "Rare"
        } else if f <= 0.35_f32 {
            "Uncommon"
        } else {
            "Common"
        };
        let of_rarity: Vec<&String> = options
            .iter()
            .filter(|id| {
                self.defs
                    .get(id.as_str())
                    .is_some_and(|d| d.rarity.as_deref() == Some(rarity))
            })
            .collect();
        let at = rng.next_item_index(of_rarity.len())?;
        Some(of_rarity[at].clone())
    }

    /// A `DynamicVar` of a potion, e.g. `("BLOCK_POTION", "Block")`.
    pub fn var(&self, id: &str, name: &str) -> Result<f64, PotionDbError> {
        self.get(id)?
            .vars
            .get(name)
            .copied()
            .ok_or_else(|| PotionDbError::UnknownPotion(format!("{id}.{name}")))
    }
}

/// The hooks of a potion that the sim handles, by hook name; the other half of
/// [`PotionDef::overrides`]. Empty until a potion is modelled.
pub fn potion_hook_coverage(id: &str) -> &'static [(&'static str, HookStatus)] {
    use HookStatus::{Modelled, NoEffect};
    match id {
        "BLOCK_POTION"
        | "BLOOD_POTION"
        | "CURE_ALL"
        | "DEXTERITY_POTION"
        | "ENERGY_POTION"
        | "FLEX_POTION"
        | "FORTIFIER"
        | "FRUIT_JUICE"
        | "FYSH_OIL"
        | "STRENGTH_POTION"
        | "SWIFT_POTION"
        | "HEART_OF_IRON"
        | "SPEED_POTION"
        | "BLESSING_OF_THE_FORGE"
        | "FIRE_POTION"
        | "POTION_SHAPED_ROCK"
        | "VULNERABLE_POTION"
        | "WEAK_POTION"
        | "EXPLOSIVE_AMPOULE"
        | "POTION_OF_BINDING"
        | "SHACKLING_POTION"
        | "MAZALETHS_GIFT"
        | "REGEN_POTION"
        | "CLARITY"
        | "RADIANT_TINCTURE"
        | "STABLE_SERUM"
        | "SHIP_IN_A_BOTTLE"
        | "LIQUID_BRONZE"
        | "LUCKY_TONIC"
        | "BEETLE_JUICE"
        | "POWDERED_DEMISE"
        | "DUPLICATOR"
        | "GIGANTIFICATION_POTION"
        | "GLOWWATER_POTION"
        | "DISTILLED_CHAOS"
        | "OROBIC_ACID"
        | "ATTACK_POTION"
        | "SKILL_POTION"
        | "POWER_POTION"
        | "COLORLESS_POTION"
        | "LIQUID_MEMORIES"
        | "DROPLET_OF_PRECOGNITION"
        | "TOUCH_OF_INSANITY"
        | "ASHWATER"
        | "GAMBLERS_BREW"
        | "BOTTLED_POTENTIAL"
        | "SNECKO_OIL"
        | "SOLDIERS_STEW"
        | "ENTROPIC_BREW"
        | "AMBERGRIS" => &[("OnUse", Modelled)],
        // Fairy in a Bottle is used by `Combat::resolve_death`, never by hand (`Automatic`).
        "FAIRY_IN_A_BOTTLE" => &[
            ("OnUse", Modelled),
            ("ShouldDie", Modelled),
            ("AfterPreventingDeath", Modelled),
        ],
        "FOUL_POTION" => &[
            ("OnUse", Modelled),
            (
                "PassesCustomUsabilityCheck",
                NoEffect("only the merchant use needs it (6.2); in a fight it is always usable"),
            ),
        ],
        _ => &[],
    }
}

/// Why `potions.toml` could not be used.
#[derive(Debug)]
pub enum PotionEffectError {
    /// The file could not be read.
    Io(String),
    /// The TOML is not the expected shape.
    Parse(String),
    /// The file was verified against another game version than the potion data.
    VersionMismatch {
        /// The version the effect file names.
        effects: String,
        /// The version of the potion data.
        potions: String,
    },
    /// An entry for a potion the data does not have.
    UnknownPotion(String),
    /// A program reads a var the potion lacks.
    UnknownVar {
        /// The potion.
        potion: String,
        /// The var.
        var: String,
    },
    /// An entry that breaks a rule of the format.
    BadEntry {
        /// The potion.
        potion: String,
        /// What is wrong.
        problem: String,
    },
}

impl fmt::Display for PotionEffectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PotionEffectError::Io(e) => write!(f, "cannot read potion effect file: {e}"),
            PotionEffectError::Parse(e) => write!(f, "cannot parse potion effect file: {e}"),
            PotionEffectError::VersionMismatch { effects, potions } => write!(
                f,
                "potion effect file was verified against {effects} but the potion data is {potions}"
            ),
            PotionEffectError::UnknownPotion(id) => {
                write!(f, "effect entry for unknown potion {id}")
            }
            PotionEffectError::UnknownVar { potion, var } => {
                write!(f, "potion {potion} has no var {var:?}")
            }
            PotionEffectError::BadEntry { potion, problem } => {
                write!(f, "potion {potion}: {problem}")
            }
        }
    }
}

impl std::error::Error for PotionEffectError {}

#[derive(Deserialize)]
struct RawEffectFile {
    verified_against: String,
    potions: BTreeMap<String, RawEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    source: Option<String>,
    effects: Vec<Op>,
    /// Hooks other than `OnUse` the potion's class overrides, that this entry knowingly does not
    /// need or does by other means.
    acknowledged_hooks: Option<Vec<String>>,
}

/// The effect programs of the potions the sim can drink (`PotionModel.OnUse`), run by `combat`
/// with the same ops as a card's `OnPlay`. A potion with no entry is refused when used.
#[derive(Debug, Clone, Default)]
pub struct PotionEffectDb {
    programs: HashMap<String, Vec<Op>>,
}

impl PotionEffectDb {
    /// Reads an effect file and checks it against the potion data.
    pub fn load(path: &Path, potions: &PotionDb) -> Result<Self, PotionEffectError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| PotionEffectError::Io(format!("{}: {e}", path.display())))?;
        Self::from_toml_str(&text, potions)
    }

    /// Parses the text of an effect file and checks it against the potion data: the version, every
    /// id, every var an op reads and every hook beyond `OnUse` (which must be acknowledged).
    pub fn from_toml_str(text: &str, potions: &PotionDb) -> Result<Self, PotionEffectError> {
        let raw: RawEffectFile =
            toml::from_str(text).map_err(|e| PotionEffectError::Parse(e.to_string()))?;
        if raw.verified_against != potions.game_version() {
            return Err(PotionEffectError::VersionMismatch {
                effects: raw.verified_against,
                potions: potions.game_version().to_string(),
            });
        }
        let mut programs = HashMap::new();
        for (id, entry) in raw.potions {
            let def = potions
                .get(&id)
                .map_err(|_| PotionEffectError::UnknownPotion(id.clone()))?;
            let bad = |problem: &str| PotionEffectError::BadEntry {
                potion: id.clone(),
                problem: problem.to_string(),
            };
            if entry.source.as_deref().is_none_or(|s| s.trim().is_empty()) {
                return Err(bad(
                    "needs a `source`, the decompiled method it was read from",
                ));
            }
            let acknowledged = entry.acknowledged_hooks.unwrap_or_default();
            if let Some(hook) = def
                .overrides
                .iter()
                .find(|o| o.as_str() != "OnUse" && !acknowledged.contains(o))
            {
                return Err(bad(&format!(
                    "overrides {hook}, which an `OnUse` program does not cover; \
                     list it in `acknowledged_hooks` once it is handled or irrelevant"
                )));
            }
            for op in &entry.effects {
                if let Some(problem) = op.problem() {
                    return Err(bad(problem));
                }
                let mut walked = Vec::new();
                op.walk(&mut walked);
                if walked.iter().any(|o| o.needs_card()) {
                    return Err(bad(
                        "a potion has no card, so it cannot run an op that acts on one",
                    ));
                }
                for var in op.collect_all().0 {
                    if !def.vars.contains_key(&var) {
                        return Err(PotionEffectError::UnknownVar {
                            potion: id.clone(),
                            var,
                        });
                    }
                }
            }
            programs.insert(id, entry.effects);
        }
        Ok(PotionEffectDb { programs })
    }

    /// The ops to run when the potion is used, or `None` if it has no program.
    pub fn program(&self, id: &str) -> Option<&[Op]> {
        self.programs.get(id).map(Vec::as_slice)
    }

    /// Every id that has a program, in id order.
    pub fn ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.programs.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    /// Every power id any program applies, sorted and deduplicated.
    pub fn referenced_powers(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .programs
            .values()
            .flatten()
            .flat_map(|op| op.collect_all().1)
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real_db() -> PotionDb {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1/potions.json");
        PotionDb::load(&path).expect("potions.json loads")
    }

    #[test]
    fn the_potion_pool_of_each_character_comes_from_the_data() {
        let db = real_db();
        for (character, pool) in [
            ("IRONCLAD", "IRONCLAD_POTION_POOL"),
            ("SILENT", "SILENT_POTION_POOL"),
            ("DEFECT", "DEFECT_POTION_POOL"),
            ("REGENT", "REGENT_POTION_POOL"),
            ("NECROBINDER", "NECROBINDER_POTION_POOL"),
        ] {
            assert_eq!(db.character_pool(character).unwrap(), pool);
        }
        let err = db.character_pool("WATCHER").unwrap_err();
        assert!(matches!(err, PotionDbError::UnknownCharacter(_)));
        assert!(err.to_string().contains("WATCHER"));
    }
}
