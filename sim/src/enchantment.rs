//! Enchantments: the data for each enchantment (`data/<version>/enchantments.json`) and the state
//! one enchanted card carries through a fight.
//!
//! Sits beside `relic` and `power` under `combat`. What an enchantment *does* is code in
//! `combat::enchantment_hooks` keyed by its id; the numbers it uses (Glam's replays, Tezcatara's
//! Ember's damage) come from [`EnchantmentDb`], so a patch that retunes one needs no code change.
//! A card holds at most one enchantment (`CardModel.Enchantment`), so the fight keeps one
//! [`EnchantmentInstance`] per card uid in a side table, like `cost_mods`: `CardInstance` derives
//! `Ord` for the reshuffle and gains no field.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use serde::Deserialize;

pub use crate::power::HookStatus;
use crate::power::PowerDbError;

/// Why `enchantments.json` could not be used, or an enchanted deck could not be set up.
#[derive(Debug)]
pub enum EnchantmentDbError {
    /// The file could not be read.
    Io(String),
    /// The JSON is not the expected shape.
    Parse(String),
    /// An enchantment id that the data does not have.
    UnknownEnchantment(String),
    /// An enchanted card uid that is not a card of the fight's deck.
    NotInDeck(u32),
    /// Two enchantments for the same card: a card holds one (`CardModel.Enchantment`).
    Duplicate(u32),
    /// An enchantment applies a power that the power data lacks (or there is no power data).
    Power(PowerDbError),
}

impl fmt::Display for EnchantmentDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnchantmentDbError::Io(e) => write!(f, "cannot read enchantment data: {e}"),
            EnchantmentDbError::Parse(e) => write!(f, "cannot parse enchantment data: {e}"),
            EnchantmentDbError::UnknownEnchantment(id) => write!(f, "unknown enchantment {id:?}"),
            EnchantmentDbError::NotInDeck(uid) => {
                write!(f, "enchanted card {uid} is not in the deck")
            }
            EnchantmentDbError::Duplicate(uid) => {
                write!(
                    f,
                    "card {uid} is enchanted twice; a card holds one enchantment"
                )
            }
            EnchantmentDbError::Power(e) => {
                write!(f, "an enchantment needs a power the sim lacks: {e}")
            }
        }
    }
}

impl std::error::Error for EnchantmentDbError {}

#[derive(Deserialize)]
struct RawFile {
    enchantments: Vec<RawEnchantment>,
}

#[derive(Deserialize)]
struct RawEnchantment {
    id: String,
    overrides: Vec<String>,
    vars: Vec<RawVar>,
    deprecated: bool,
}

#[derive(Deserialize)]
struct RawVar {
    name: String,
    base: f64,
}

/// One enchantment as the data describes it.
#[derive(Debug, Clone)]
pub struct EnchantmentDef {
    /// The id, e.g. `SHARP`.
    pub id: String,
    /// `DynamicVar`s by name (Glam's `Times`, Tezcatara's Ember's `Damage`).
    pub vars: BTreeMap<String, f64>,
    /// The hooks the class overrides, as `ModelDump` recorded them.
    pub overrides: Vec<String>,
    /// The retired placeholder (`DeprecatedEnchantment`), which has no behaviour.
    pub deprecated: bool,
}

/// Every enchantment of one game version, by id.
#[derive(Debug, Clone, Default)]
pub struct EnchantmentDb {
    defs: BTreeMap<String, EnchantmentDef>,
}

impl EnchantmentDb {
    /// Reads `data/<version>/enchantments.json` from a file.
    pub fn load(path: &Path) -> Result<Self, EnchantmentDbError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| EnchantmentDbError::Io(format!("{}: {e}", path.display())))?;
        Self::from_json_str(&text)
    }

    /// Parses the text of `enchantments.json`.
    pub fn from_json_str(text: &str) -> Result<Self, EnchantmentDbError> {
        let raw: RawFile =
            serde_json::from_str(text).map_err(|e| EnchantmentDbError::Parse(e.to_string()))?;
        let defs = raw
            .enchantments
            .into_iter()
            .map(|e| {
                let vars = e.vars.into_iter().map(|v| (v.name, v.base)).collect();
                (
                    e.id.clone(),
                    EnchantmentDef {
                        id: e.id,
                        vars,
                        overrides: e.overrides,
                        deprecated: e.deprecated,
                    },
                )
            })
            .collect();
        Ok(EnchantmentDb { defs })
    }

    /// The definition of an enchantment, or an error naming the id.
    pub fn get(&self, id: &str) -> Result<&EnchantmentDef, EnchantmentDbError> {
        self.defs
            .get(id)
            .ok_or_else(|| EnchantmentDbError::UnknownEnchantment(id.to_string()))
    }

    /// Every enchantment, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &EnchantmentDef> {
        self.defs.values()
    }

    /// A `DynamicVar` of an enchantment, e.g. `("GLAM", "Times")`.
    pub fn var(&self, id: &str, name: &str) -> Result<f64, EnchantmentDbError> {
        self.get(id)?
            .vars
            .get(name)
            .copied()
            .ok_or_else(|| EnchantmentDbError::UnknownEnchantment(format!("{id}.{name}")))
    }
}

/// One enchanted card of the deck, as the run hands it to a fight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enchanted {
    /// The card's uid: its index in the deck given to [`crate::combat::CombatSetup`].
    pub uid: u32,
    /// The enchantment's id.
    pub id: String,
    /// `EnchantmentModel.Amount` (Sharp's damage, Nimble's block, Swift's cards).
    pub amount: i32,
}

/// The state of one enchantment on one card during a fight. A fight starts from the deck's
/// enchantments with fresh state: the game's fight cards are clones of the deck cards, and what
/// these fields track (a spent Status, Momentum's damage) is set during the fight only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnchantmentInstance {
    /// The enchantment's id.
    pub id: String,
    /// `EnchantmentModel.Amount`; Goopy raises it every play.
    pub amount: i32,
    /// `EnchantmentStatus.Disabled`: Vigorous, Sown and Swift after their one use. Glam's "used this
    /// combat" is the same flag.
    pub disabled: bool,
    /// Momentum's `ExtraDamage`: the damage its plays have added so far.
    pub extra: i32,
}

/// The hooks of an enchantment that the sim handles, by hook name; the other half of
/// [`EnchantmentDef::overrides`]. `tests/enchantment_coverage.rs` fails when an enchantment's data
/// lists a hook this table lacks (so a patch cannot add behaviour unnoticed), and when this table
/// names a hook the data does not list.
///
/// `CanEnchant` and `CanEnchantCardType` decide which cards an event or relic may enchant, which
/// happens out of combat (step 6.2); the fight receives cards that are already enchanted.
pub fn enchantment_hook_coverage(id: &str) -> &'static [(&'static str, HookStatus)] {
    use HookStatus::{Modelled, NoEffect};
    const SCREEN: &str = "which cards can be enchanted is decided out of combat (6.2)";
    match id {
        "SHARP" => &[
            ("CanEnchantCardType", NoEffect(SCREEN)),
            ("EnchantDamageAdditive", Modelled),
        ],
        "INSTINCT" => &[
            ("CanEnchantCardType", NoEffect(SCREEN)),
            ("EnchantDamageMultiplicative", Modelled),
        ],
        "NIMBLE" => &[
            ("CanEnchant", NoEffect(SCREEN)),
            ("EnchantBlockAdditive", Modelled),
        ],
        "SPIRAL" => &[
            ("CanEnchant", NoEffect(SCREEN)),
            ("EnchantPlayCount", Modelled),
        ],
        "STEADY" => &[("OnEnchant", Modelled)],
        "ROYALLY_APPROVED" => &[
            ("CanEnchantCardType", NoEffect(SCREEN)),
            ("OnEnchant", Modelled),
        ],
        "SOULS_POWER" => &[("CanEnchant", NoEffect(SCREEN)), ("OnEnchant", Modelled)],
        "TEZCATARAS_EMBER" => &[("EnchantDamageAdditive", Modelled), ("OnEnchant", Modelled)],
        "CORRUPTED" => &[
            ("CanEnchantCardType", NoEffect(SCREEN)),
            ("EnchantDamageMultiplicative", Modelled),
            ("OnPlay", Modelled),
        ],
        "ADROIT" => &[("OnPlay", Modelled), ("RecalculateValues", Modelled)],
        "GLAM" => &[
            ("AfterCardPlayed", Modelled),
            ("EnchantPlayCount", Modelled),
        ],
        "GOOPY" => &[
            ("AfterCardPlayed", Modelled),
            ("CanEnchant", NoEffect(SCREEN)),
            ("EnchantBlockAdditive", Modelled),
            ("OnEnchant", Modelled),
        ],
        "INKY" | "SOWN" | "SWIFT" => &[("OnPlay", Modelled)],
        "MOMENTUM" => &[
            ("CanEnchantCardType", NoEffect(SCREEN)),
            ("EnchantDamageAdditive", Modelled),
            ("OnPlay", Modelled),
        ],
        "VIGOROUS" => &[
            ("AfterCardPlayed", Modelled),
            ("CanEnchantCardType", NoEffect(SCREEN)),
            ("EnchantDamageAdditive", Modelled),
        ],
        "IMBUED" => &[
            ("AfterAutoPrePlayPhaseEntered", Modelled),
            ("CanEnchantCardType", NoEffect(SCREEN)),
            ("ShouldStartAtBottomOfDrawPile", Modelled),
        ],
        "PERFECT_FIT" => &[("ModifyShuffleOrder", Modelled)],
        "SLITHER" => &[
            ("AfterCardDrawn", Modelled),
            ("CanEnchant", NoEffect(SCREEN)),
        ],
        "SLUMBERING_ESSENCE" => &[("BeforeFlush", Modelled)],
        _ => &[],
    }
}
