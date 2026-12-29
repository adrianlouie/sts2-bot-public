//! Powers: the data for each power (`data/<version>/powers.json`) and a power on a creature.
//!
//! Sits under `creature` and `combat`. A creature holds [`PowerInstance`]s in the order they were
//! applied, because the game walks hook listeners in that order (`CombatState.IterateHookListeners`,
//! `CombatState.cs:411`) and the order decides, for example, which modifier runs first. What a power
//! *does* is code in `combat` keyed by its id; the numbers it uses (Vulnerable's 1.5, Weak's 0.75)
//! and whether its stacks may go negative come from [`PowerDb`], so a patch that retunes a power
//! needs no code change. A power with no behaviour in `combat` is a plain stack count.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use serde::Deserialize;

/// Whether a power helps or hurts its owner (`PowerModel.Type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerKind {
    /// A buff.
    Buff,
    /// A debuff; one that lands on the player skips its first duration tick (`PowerCmd.cs:148-151`).
    Debuff,
}

/// How a second application of a power combines with the first (`PowerModel.StackType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackType {
    /// The power has no stacks to count.
    None,
    /// Applying it again changes nothing that matters: it is on or off.
    Single,
    /// Applying it again adds to the stacks.
    Counter,
}

/// What `powers.json` says about one power.
#[derive(Debug, Clone, PartialEq)]
pub struct PowerDef {
    /// The id, e.g. `VULNERABLE_POWER`.
    pub id: String,
    /// Buff or debuff.
    pub kind: PowerKind,
    /// Whether the stacks may go below 0 (`PowerModel.AllowNegative`): Strength, Dexterity, Focus.
    /// Any other power is removed when it reaches 0 or less (`ShouldRemoveDueToAmount`).
    pub allow_negative: bool,
    /// The power's `DynamicVars` by name with their base value, e.g. `DamageIncrease` 1.5.
    pub vars: BTreeMap<String, f64>,
    /// The hooks the power's class overrides, by name (`AfterSideTurnEnd`, ...). The coverage test
    /// compares this list with [`hook_coverage`], so a patch that gives a power a new hook fails
    /// a test instead of being silently ignored.
    pub overrides: Vec<String>,
    /// How stacks combine.
    pub stack_type: StackType,
}

/// Why `powers.json` could not be used.
#[derive(Debug)]
pub enum PowerDbError {
    /// The file could not be read.
    Io(String),
    /// The JSON is not the expected shape.
    Parse(String),
    /// A power type the sim does not know (a new game version?).
    UnknownType { power: String, value: String },
    /// A power instance type other than `None`, which the sim does not model yet: a second
    /// instance of the same power would silently stack into the first one.
    UnsupportedInstanceType { power: String, value: String },
    /// A power id that the data does not have.
    UnknownPower(String),
    /// A stack type the sim does not know (a new game version?).
    UnknownStackType { power: String, value: String },
}

impl fmt::Display for PowerDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PowerDbError::Io(e) => write!(f, "cannot read power data: {e}"),
            PowerDbError::Parse(e) => write!(f, "cannot parse power data: {e}"),
            PowerDbError::UnknownType { power, value } => {
                write!(f, "power {power} has unknown type {value:?}")
            }
            PowerDbError::UnsupportedInstanceType { power, value } => {
                write!(f, "power {power} has instance type {value:?}, not modelled")
            }
            PowerDbError::UnknownPower(id) => write!(f, "unknown power id {id:?}"),
            PowerDbError::UnknownStackType { power, value } => {
                write!(f, "power {power} has unknown stack type {value:?}")
            }
        }
    }
}

impl std::error::Error for PowerDbError {}

#[derive(Deserialize)]
struct RawFile {
    powers: Vec<RawPower>,
}

#[derive(Deserialize)]
struct RawPower {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    allow_negative: bool,
    instance_type: String,
    stack_type: String,
    overrides: Vec<String>,
    vars: Vec<RawVar>,
}

#[derive(Deserialize)]
struct RawVar {
    name: String,
    base: f64,
}

/// Instanced powers the sim runs as one ordinary power. An `Instanced` power adds a new instance
/// each time it is applied (`PowerCmd.cs:169-177`), which only matters when one creature holds
/// several. The Gremlin Merc applies `ThieveryPower` and the Fat Gremlin `HeistPower` once for each
/// player (`GremlinMerc.AfterAddedToRoom`, `SurprisePower.AfterDeath`), and the sim has one player,
/// so each is a single power with the gold in its counter. Any other instanced power is still
/// refused when something looks it up.
pub const SINGLE_PLAYER_INSTANCED: [&str; 2] = ["THIEVERY_POWER", "HEIST_POWER"];

/// Every power of one game version, by id.
#[derive(Debug, Clone, Default)]
pub struct PowerDb {
    defs: BTreeMap<String, PowerDef>,
    unsupported: BTreeMap<String, String>,
}

impl PowerDb {
    /// Reads `data/<version>/powers.json` from a file.
    pub fn load(path: &Path) -> Result<Self, PowerDbError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| PowerDbError::Io(format!("{}: {e}", path.display())))?;
        Self::from_json_str(&text)
    }

    /// Parses the text of `powers.json`. An unknown power type is an error. A power whose instance
    /// type is not `None`, other than the ones in [`SINGLE_PLAYER_INSTANCED`], is kept aside and refused only when something looks it up, because the
    /// data has 23 of them and a fight rarely meets one.
    pub fn from_json_str(text: &str) -> Result<Self, PowerDbError> {
        let raw: RawFile =
            serde_json::from_str(text).map_err(|e| PowerDbError::Parse(e.to_string()))?;
        let mut db = PowerDb::default();
        for p in raw.powers {
            let kind = match p.kind.as_str() {
                "Buff" => PowerKind::Buff,
                "Debuff" => PowerKind::Debuff,
                other => {
                    return Err(PowerDbError::UnknownType {
                        power: p.id,
                        value: other.to_string(),
                    });
                }
            };
            let single_player =
                p.instance_type == "Instanced" && SINGLE_PLAYER_INSTANCED.contains(&p.id.as_str());
            if p.instance_type != "None" && !single_player {
                db.unsupported.insert(p.id, p.instance_type);
                continue;
            }
            let stack_type = match p.stack_type.as_str() {
                "None" => StackType::None,
                "Single" => StackType::Single,
                "Counter" => StackType::Counter,
                other => {
                    return Err(PowerDbError::UnknownStackType {
                        power: p.id,
                        value: other.to_string(),
                    });
                }
            };
            let vars = p.vars.into_iter().map(|v| (v.name, v.base)).collect();
            db.defs.insert(
                p.id.clone(),
                PowerDef {
                    id: p.id,
                    kind,
                    allow_negative: p.allow_negative,
                    vars,
                    overrides: p.overrides,
                    stack_type,
                },
            );
        }
        Ok(db)
    }

    /// The definition of a power, or an error naming why it cannot be used.
    pub fn get(&self, id: &str) -> Result<&PowerDef, PowerDbError> {
        if let Some(def) = self.defs.get(id) {
            return Ok(def);
        }
        match self.unsupported.get(id) {
            Some(value) => Err(PowerDbError::UnsupportedInstanceType {
                power: id.to_string(),
                value: value.clone(),
            }),
            None => Err(PowerDbError::UnknownPower(id.to_string())),
        }
    }

    /// A `DynamicVar` of a power, e.g. `("VULNERABLE_POWER", "DamageIncrease")`.
    pub fn var(&self, id: &str, name: &str) -> Result<f64, PowerDbError> {
        self.get(id)?
            .vars
            .get(name)
            .copied()
            .ok_or_else(|| PowerDbError::UnknownPower(format!("{id}.{name}")))
    }
}

/// Whether the sim does something for one hook of one power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookStatus {
    /// `combat` runs the hook's effect.
    Modelled,
    /// The hook has no effect the sim needs (visuals, the multiplayer scale, a label), with the
    /// reason.
    NoEffect(&'static str),
}

use HookStatus::{Modelled, NoEffect};

/// The hooks of a power that the sim handles, by hook name, for the powers `ironclad.toml` applies
/// and Blur, which Silent applies and the status and curse cards' tests use (step 4.3c).
///
/// This is the other half of [`PowerDef::overrides`]: `tests/powers_coverage.rs` fails when a power's
/// data lists a hook this table lacks (so a patch cannot add behaviour unnoticed), and when this
/// table names a hook the data no longer has. A power with an empty entry, or none, is a plain
/// stack count. `Cruelty` overrides nothing itself, because `VulnerablePower` reads it, so it has
/// an entry of its own.
pub fn hook_coverage(id: &str) -> &'static [(&'static str, HookStatus)] {
    match id {
        "STRENGTH_POWER" => &[("ModifyDamageAdditive", Modelled)],
        // `Combat::modify_block` adds the stacks to powered block (`DexterityPower`).
        "DEXTERITY_POWER" => &[("ModifyBlockAdditive", Modelled)],
        "VIGOR_POWER" => &[
            ("AfterAttack", Modelled),
            (
                "BeforeAttack",
                NoEffect("`Combat::attack` takes the stacks it starts with"),
            ),
            (
                "InitInternalData",
                NoEffect("the attack's stacks are a local"),
            ),
            ("ModifyDamageAdditive", Modelled),
        ],
        // `FrailPower`: `Combat::modify_block` takes a quarter off its owner's powered card or
        // monster block, and it ticks down at the end of the enemy side (`TICKING_DEBUFFS`).
        "FRAIL_POWER" => &[
            ("AfterSideTurnEnd", Modelled),
            ("ModifyBlockMultiplicative", Modelled),
        ],
        "VULNERABLE_POWER" | "WEAK_POWER" => &[
            ("AfterSideTurnEnd", Modelled),
            ("ModifyDamageMultiplicative", Modelled),
        ],
        "CRIMSON_MANTLE_POWER" => &[("AfterPlayerTurnStart", Modelled)],
        "INFERNO_POWER" => &[
            ("AfterDamageReceived", Modelled),
            ("AfterPlayerTurnStart", Modelled),
        ],
        "TANK_POWER" => &[
            (
                "AfterApplied",
                NoEffect("gives its stacks of Guarded to teammates: multiplayer"),
            ),
            ("ModifyDamageMultiplicative", Modelled),
        ],
        "COLOSSUS_POWER" => &[
            ("AfterSideTurnEnd", Modelled),
            ("ModifyDamageMultiplicative", Modelled),
        ],
        "CRUELTY_POWER" => &[("Code:VulnerablePower", Modelled)],
        "SELF_FORMING_CLAY_POWER" => &[("AfterBlockCleared", Modelled)],
        "BARRICADE_POWER" => &[
            (
                "AfterApplied",
                NoEffect("only names the applier for the tooltip"),
            ),
            ("ShouldClearBlock", Modelled),
        ],
        "BLUR_POWER" => &[
            (
                "AfterPreventingBlockClear",
                NoEffect("only flashes the power"),
            ),
            ("AfterSideTurnStart", Modelled),
            ("ShouldClearBlock", Modelled),
        ],
        "DEMON_FORM_POWER" => &[
            ("AfterApplied", NoEffect("starts a visual effect")),
            ("AfterRemoved", NoEffect("stops a visual effect")),
            ("AfterSideTurnStart", Modelled),
        ],
        "ARTIFACT_POWER" => &[
            ("AfterModifyingPowerAmountReceived", Modelled),
            (
                "GetScaledAmountForMultiplayer",
                NoEffect("multiplayer only"),
            ),
            ("TryModifyPowerAmountReceived", Modelled),
        ],
        "TANGLED_POWER" => &[
            ("AfterApplied", Modelled),
            ("AfterCardEnteredCombat", Modelled),
            ("AfterRemoved", Modelled),
            ("AfterSideTurnEnd", Modelled),
            ("TryModifyEnergyCostInCombat", Modelled),
        ],
        "RAVENOUS_POWER" => &[("AfterDeath", Modelled)],
        "HEIST_POWER" => &[("BeforeDeath", Modelled)],
        // `SlowPower`: the count lives in `PowerInstance::counter` (`SlowAmount`); `Flash` and the
        // displayed amount are pictures.
        "SLOW_POWER" => &[
            ("AfterCardPlayed", Modelled),
            ("AfterModifyingDamageAmount", NoEffect("flashes the power")),
            ("AfterSideTurnStart", Modelled),
            ("ModifyDamageMultiplicative", Modelled),
        ],
        "TERRITORIAL_POWER" => &[("AfterSideTurnEnd", Modelled)],
        // `SkittishPower`: `Combat::attack` runs it after a card's attack; the once-per-turn flag
        // is `PowerInstance::counter`. One player, so the multiplayer scaling is x1.
        "SKITTISH_POWER" => &[
            ("AfterAttack", Modelled),
            ("AfterSideTurnEnd", Modelled),
            (
                "GetScaledAmountForMultiplayer",
                NoEffect("scales by the player count, which is 1"),
            ),
            (
                "InitInternalData",
                NoEffect("the once-per-turn flag is `PowerInstance::counter`"),
            ),
        ],
        // `HardenedShellPower`: the HP lost this turn is `PowerInstance::counter`.
        "HARDENED_SHELL_POWER" => &[
            ("AfterDamageReceived", Modelled),
            (
                "AfterModifyingHpLostBeforeOsty",
                NoEffect("flashes the power"),
            ),
            ("BeforeSideTurnStart", Modelled),
            (
                "InitInternalData",
                NoEffect("the HP lost this turn is `PowerInstance::counter`"),
            ),
            ("ModifyHpLostBeforeOstyLate", Modelled),
        ],
        "SHRIEK_POWER" => &[("AfterDamageReceived", Modelled)],
        "INFESTED_POWER" => &[
            ("AfterDeath", Modelled),
            ("ShouldStopCombatFromEnding", Modelled),
        ],
        "SURPRISE_POWER" => &[
            ("AfterDeath", Modelled),
            ("ShouldStopCombatFromEnding", Modelled),
        ],
        "MINION_POWER" => &[
            ("OwnerIsSecondaryEnemy", Modelled),
            ("ShouldOwnerDeathTriggerFatal", Modelled),
            ("ShouldPlayVfx", NoEffect("a visual effect")),
            ("ShouldPowerBeRemovedAfterOwnerDeath", Modelled),
        ],
        "ILLUSION_POWER" => &[
            ("AfterApplied", Modelled),
            ("AfterCombatEnd", NoEffect("plays a death animation")),
            ("AfterDeath", Modelled),
            (
                "InitInternalData",
                NoEffect(
                    "makes the revive flag; a dead creature under Illusion is the one reviving",
                ),
            ),
            ("ShouldAllowHitting", Modelled),
            ("ShouldCreatureBeRemovedFromCombatAfterDeath", Modelled),
            ("ShouldPlayVfx", NoEffect("a visual effect")),
            ("ShouldPowerBeRemovedOnDeath", Modelled),
        ],
        "SMOGGY_POWER" => &[
            ("AfterCardEnteredCombat", Modelled),
            ("AfterCardPlayed", Modelled),
            ("AfterSideTurnEnd", Modelled),
            ("ShouldPlay", Modelled),
        ],
        "PLOW_POWER" => &[("AfterDamageReceived", Modelled)],
        "THE_GAMBIT_POWER" => &[("AfterDamageReceived", Modelled)],
        "RINGING_POWER" => &[
            ("AfterApplied", Modelled),
            ("AfterCardEnteredCombat", Modelled),
            ("AfterRemoved", Modelled),
            ("AfterSideTurnEnd", Modelled),
            ("ShouldPlay", Modelled),
        ],
        "STEAM_ERUPTION_POWER" => &[
            ("AfterDeath", Modelled),
            ("ShouldCreatureBeRemovedFromCombatAfterDeath", Modelled),
            ("ShouldPowerBeRemovedAfterOwnerDeath", Modelled),
            ("ShouldStopCombatFromEnding", Modelled),
        ],
        "SUCK_POWER" => &[("AfterAttack", Modelled)],
        "CONSTRICT_POWER" => &[("AfterDeath", Modelled), ("AfterSideTurnEnd", Modelled)],
        "ASLEEP_POWER" => &[
            ("AfterDamageReceived", Modelled),
            ("AfterSideTurnEnd", Modelled),
            ("BeforeSideTurnEndVeryEarly", Modelled),
        ],
        "INTANGIBLE_POWER" => &[
            (
                "AfterModifyingDamageAmount",
                NoEffect("plays a flash, nothing else"),
            ),
            (
                "AfterModifyingHpLostAfterOsty",
                NoEffect("plays a flash, nothing else"),
            ),
            ("AfterSideTurnEnd", Modelled),
            ("ModifyDamageCap", Modelled),
            ("ModifyHpLostAfterOsty", Modelled),
        ],
        "CURL_UP_POWER" => &[
            ("AfterCardPlayed", Modelled),
            ("AfterDamageReceived", Modelled),
            (
                "InitInternalData",
                NoEffect("makes the remembered card slot, kept in `PowerInstance::counter`"),
            ),
        ],
        "TENDER_POWER" => &[
            ("AfterCardPlayed", Modelled),
            ("AfterSideTurnEnd", Modelled),
        ],
        "HARD_TO_KILL_POWER" => &[
            (
                "AfterModifyingDamageAmount",
                NoEffect("plays a flash, nothing else"),
            ),
            ("ModifyDamageCap", Modelled),
        ],
        "SLIPPERY_POWER" => &[
            ("AfterDamageReceived", Modelled),
            (
                "GetScaledAmountForMultiplayer",
                NoEffect("multiplayer only"),
            ),
            ("ModifyHpLostAfterOsty", Modelled),
        ],
        "PLATING_POWER" => &[
            (
                "AfterApplied",
                NoEffect("sets an enemy owner's decrement to the player count: 1"),
            ),
            ("AfterSideTurnStart", Modelled),
            ("BeforeSideTurnEndEarly", Modelled),
            ("BeforeSideTurnStart", Modelled),
            (
                "GetScaledAmountForMultiplayer",
                NoEffect("multiplayer only"),
            ),
        ],
        "HELLRAISER_POWER" => &[
            ("AfterCardDrawnEarly", Modelled),
            (
                "AfterSideTurnEnd",
                NoEffect(
                    "resets the nine-play cap for enemies with infinite HP, which only event dummies have: TODO(4.7b5)",
                ),
            ),
            ("BeforeAttack", NoEffect("attack visual effects only")),
            (
                "InitInternalData",
                NoEffect("the cap counter and the visual set"),
            ),
        ],
        "ONE_TWO_PUNCH_POWER" => &[
            ("AfterModifyingCardPlayCount", Modelled),
            ("AfterSideTurnEnd", Modelled),
            ("ModifyCardPlayCount", Modelled),
        ],
        "STAMPEDE_POWER" => &[("AfterAutoPostPlayPhaseEntered", Modelled)],
        "PYRE_POWER" => &[("ModifyMaxEnergy", Modelled)],
        "FRIENDSHIP_POWER" => &[("ModifyMaxEnergy", Modelled)],
        "AGGRESSION_POWER" => &[("BeforeSideTurnStart", Modelled)],
        "CONFUSED_POWER" => &[("AfterCardDrawn", Modelled)],
        "NO_DRAW_POWER" => &[("AfterSideTurnEnd", Modelled), ("ShouldDraw", Modelled)],
        "FLAME_BARRIER_POWER" => &[
            ("AfterDamageReceived", Modelled),
            ("AfterSideTurnEnd", Modelled),
        ],
        "SETUP_STRIKE_POWER" => &[
            ("OriginModel", NoEffect("names the card for the tooltip")),
            ("Code:TemporaryStrengthPower", Modelled),
        ],
        "FLEX_POTION_POWER" | "SPEED_POTION_POWER" | "REPTILE_TRINKET_POWER" => &[
            (
                "OriginModel",
                NoEffect("names the potion or relic for the tooltip"),
            ),
            ("Code:TemporaryStrengthPower", Modelled),
        ],
        "SHACKLING_POTION_POWER" => &[
            ("IsPositive", Modelled),
            ("OriginModel", NoEffect("names the potion for the tooltip")),
            ("Code:TemporaryStrengthPower", Modelled),
        ],
        "MANGLE_POWER" => &[
            ("IsPositive", Modelled),
            ("OriginModel", NoEffect("names the card for the tooltip")),
            ("Code:TemporaryStrengthPower", Modelled),
        ],
        "UNMOVABLE_POWER" => &[("ModifyBlockMultiplicative", Modelled)],
        "CORRUPTION_POWER" => &[
            (
                "AfterModifyingCardPlayResultLocation",
                NoEffect("flashes the icon"),
            ),
            ("ModifyCardPlayResultLocation", Modelled),
            ("TryModifyEnergyCostInCombatLate", Modelled),
        ],
        "JUGGERNAUT_POWER" => &[("AfterBlockGained", Modelled)],
        "VICIOUS_POWER" => &[("AfterPowerAmountChanged", Modelled)],
        "RAGE_POWER" => &[
            ("AfterCardPlayed", Modelled),
            ("AfterSideTurnEnd", Modelled),
        ],
        "RUPTURE_POWER" => &[
            ("AfterCardPlayed", Modelled),
            ("AfterDamageReceived", Modelled),
            ("BeforeCardPlayed", Modelled),
            (
                "InitInternalData",
                NoEffect("the pending Strength is `PowerInstance::pending_strength`"),
            ),
        ],
        "JUGGLING_POWER" => &[
            ("AfterApplied", Modelled),
            ("AfterSideTurnEnd", Modelled),
            ("BeforeCardPlayed", Modelled),
            (
                "InitInternalData",
                NoEffect("the count is `PowerInstance::counter`"),
            ),
        ],
        "FEEL_NO_PAIN_POWER" => &[("AfterCardExhausted", Modelled)],
        "DARK_EMBRACE_POWER" => &[
            ("AfterCardExhausted", Modelled),
            ("AfterSideTurnEnd", Modelled),
            (
                "InitInternalData",
                NoEffect("the Ethereal count is `PowerInstance::counter`"),
            ),
        ],
        "FREE_ATTACK_POWER" => &[
            ("BeforeCardPlayed", Modelled),
            ("TryModifyEnergyCostInCombatLate", Modelled),
        ],
        // The extra turn is asked in `Combat::finish_turn_end`; the invisible flag is UI.
        "AMBERGRIS_POWER" => &[
            ("ShouldTakeExtraTurn", Modelled),
            ("AfterTakingExtraTurn", Modelled),
            ("IsVisibleInternal", NoEffect("whether the icon shows")),
        ],
        "RITUAL_POWER" => &[
            (
                "AfterApplied",
                Modelled, // an enemy owner skips its first turn end
            ),
            ("AfterSideTurnEnd", Modelled),
        ],
        "REGEN_POWER" => &[("BeforeSideTurnEndEarly", Modelled)],
        "CLARITY_POWER" => &[
            ("AfterSideTurnStart", Modelled),
            ("ModifyHandDraw", Modelled),
        ],
        "RADIANCE_POWER" => &[("AfterEnergyReset", Modelled)],
        "DUPLICATION_POWER" => &[
            ("AfterModifyingCardPlayCount", Modelled),
            ("AfterSideTurnEnd", Modelled),
            ("ModifyCardPlayCount", Modelled),
        ],
        "GIGANTIFICATION_POWER" => &[
            ("AfterAttack", Modelled),
            ("BeforeAttack", Modelled),
            (
                "InitInternalData",
                NoEffect("the locked attack is `Combat::gigantified`"),
            ),
            ("ModifyDamageMultiplicative", Modelled),
        ],
        "THORNS_POWER" => &[("BeforeDamageReceived", Modelled)],
        "BUFFER_POWER" => &[
            ("AfterModifyingHpLostAfterOsty", Modelled),
            (
                "GetScaledAmountForMultiplayer",
                NoEffect("multiplayer only"),
            ),
            ("ModifyHpLostAfterOstyLate", Modelled),
        ],
        "DEMISE_POWER" => &[("AfterSideTurnEnd", Modelled)],
        "SHRINK_POWER" => &[
            (
                "AfterApplied",
                NoEffect("scales the creature's sprite and names the applier for the tooltip"),
            ),
            ("AfterDeath", Modelled),
            ("AfterRemoved", NoEffect("restores the sprite scale")),
            ("AfterSideTurnEnd", Modelled),
            ("ModifyDamageMultiplicative", Modelled),
            (
                "StackType",
                NoEffect(
                    "Single for a negative amount, but stacking ignores it: \
                     `PowerCmd.FindExistingInstanceForStacking` goes by the instance type",
                ),
            ),
        ],
        "RETAIN_HAND_POWER" => &[("AfterSideTurnEnd", Modelled), ("ShouldFlush", Modelled)],
        "BLOCK_NEXT_TURN_POWER" => &[("AfterBlockCleared", Modelled)],
        _ => &[],
    }
}

/// A power on a creature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerInstance {
    /// The power's id.
    pub id: String,
    /// Its stacks.
    pub amount: i32,
    /// Set when a debuff lands on the player: the first duration tick does nothing, so a debuff
    /// lasts its full duration through the enemy turn that follows (`PowerCmd.cs:148-151`).
    pub skip_next_tick: bool,
    /// The self-damage Crimson Mantle and Inferno grow by one per play
    /// (`IncrementSelfDamage`); 0 for every other power.
    pub self_damage: i32,
    /// Per-power counter the game keeps in `InitInternalData`: Dark Embrace's Ethereal cards
    /// exhausted this turn, Juggling's Attacks played this turn, the gold a Thievery has stolen
    /// (`ThieveryPower`'s `Gold` var); 0 for every other power.
    pub counter: i32,
    /// Rupture's Strength owed for the card plays in progress, by card uid
    /// (`RupturePower.Data.playedCards`); empty for every other power.
    pub pending_strength: BTreeMap<u32, i32>,
    /// The enemy (its index) that applied the power when it was first applied, for a power that
    /// goes away when its applier dies (`PowerModel.Applier`, `ShrinkPower.AfterDeath`); `None` for
    /// a power the player or nothing applied.
    pub applier: Option<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = r#"{"powers":[
        {"id":"VULNERABLE_POWER","type":"Debuff","allow_negative":false,"instance_type":"None",
         "stack_type":"Counter","overrides":["ModifyDamageMultiplicative"],"vars":[{"name":"DamageIncrease","base":1.5}]},
        {"id":"STRENGTH_POWER","type":"Buff","allow_negative":true,"instance_type":"None","stack_type":"Counter","overrides":[],"vars":[]},
        {"id":"POISON_POWER","type":"Debuff","allow_negative":false,"instance_type":"InstancedPerApplier","stack_type":"Counter","overrides":[],"vars":[]}
    ]}"#;

    #[test]
    fn a_power_reads_its_kind_negativity_and_vars() {
        let db = PowerDb::from_json_str(DATA).unwrap();
        let vuln = db.get("VULNERABLE_POWER").unwrap();
        assert_eq!(vuln.kind, PowerKind::Debuff);
        assert!(!vuln.allow_negative);
        assert_eq!(db.var("VULNERABLE_POWER", "DamageIncrease").unwrap(), 1.5);
        assert!(db.get("STRENGTH_POWER").unwrap().allow_negative);
    }

    #[test]
    fn an_unknown_power_and_an_unmodelled_instance_type_are_errors() {
        let db = PowerDb::from_json_str(DATA).unwrap();
        assert!(matches!(
            db.get("NOPE_POWER"),
            Err(PowerDbError::UnknownPower(_))
        ));
        assert!(matches!(
            db.get("POISON_POWER"),
            Err(PowerDbError::UnsupportedInstanceType { .. })
        ));
    }

    #[test]
    fn thievery_and_heist_load_as_single_powers_and_other_instanced_ones_do_not() {
        let text = r#"{"powers":[
            {"id":"THIEVERY_POWER","type":"Buff","allow_negative":false,"instance_type":"Instanced",
             "stack_type":"Counter","overrides":[],"vars":[{"name":"Gold","base":0,"kind":"GoldVar"}]},
            {"id":"HEIST_POWER","type":"Buff","allow_negative":false,"instance_type":"Instanced",
             "stack_type":"Counter","overrides":["BeforeDeath"],"vars":[]},
            {"id":"THE_BOMB_POWER","type":"Buff","allow_negative":false,"instance_type":"Instanced",
             "stack_type":"Counter","overrides":[],"vars":[]}]}"#;
        let db = PowerDb::from_json_str(text).unwrap();
        assert_eq!(
            db.get("THIEVERY_POWER").unwrap().stack_type,
            StackType::Counter
        );
        assert!(db.get("HEIST_POWER").is_ok());
        assert!(matches!(
            db.get("THE_BOMB_POWER"),
            Err(PowerDbError::UnsupportedInstanceType { .. })
        ));
    }

    #[test]
    fn an_unknown_power_type_fails_the_load() {
        let bad = r#"{"powers":[{"id":"X_POWER","type":"Neutral","allow_negative":false,
            "instance_type":"None","stack_type":"Counter","overrides":[],"vars":[]}]}"#;
        assert!(matches!(
            PowerDb::from_json_str(bad),
            Err(PowerDbError::UnknownType { .. })
        ));
    }
}
