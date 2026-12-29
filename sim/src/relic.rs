//! Relics: the data for each relic (`data/<version>/relics.json`) and a relic the player holds.
//!
//! Sits beside `power` under `combat`. What a relic *does* is code in `combat::relic_hooks` keyed
//! by its id; the numbers it uses (Burning Blood's heal, Vajra's Strength) come from [`RelicDb`],
//! so a patch that retunes a relic needs no code change. A [`RelicInstance`] is the part of a relic
//! that outlives one fight (a counter, a flag); state that lasts one fight lives on `Combat`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use serde::Deserialize;

pub use crate::power::HookStatus;
use crate::power::PowerDbError;

/// Hooks whose only callers are outside a fight: rewards, the merchant, rest sites, the map, gold
/// and pickup. `tests/relic_coverage.rs` treats a relic that overrides only these as having no
/// combat behaviour. `AfterRoomEntered` is deliberately absent: a relic that acts in a combat room
/// (Vajra) overrides it, so each such relic says so in [`relic_hook_coverage`].
pub const OUT_OF_COMBAT_HOOKS: &[&str] = &[
    "AfterCloned",
    "AfterGoldGained",
    "AfterItemPurchased",
    "AfterModifyingCardRewardOptions",
    "AfterModifyingGoldGained",
    "AfterModifyingRewards",
    "AfterObtained",
    "AfterRestSiteHeal",
    "BeforeCombatRewardOffered",
    "IsAllowed",
    "IsAllowedAtNeow",
    "ModifyCardRewardCreationOptions",
    "ModifyExtraRestSiteHealText",
    "ModifyGeneratedMap",
    "ModifyGeneratedMapLate",
    "ModifyGoldGained",
    "ModifyMerchantCardCreationResults",
    "ModifyMerchantPrice",
    "ModifyRestSiteHealAmount",
    "ModifyUnknownMapPointRoomTypes",
    "ShouldAllowFreeTravel",
    "ShouldDisableRemainingRestSiteOptions",
    "ShouldForcePotionReward",
    "ShouldGenerateTreasure",
    "ShouldRefillMerchantEntry",
    "TryModifyCardBeingAddedToDeck",
    "TryModifyCardRewardAlternatives",
    "TryModifyCardRewardOptions",
    "TryModifyCardRewardOptionsLate",
    "TryModifyRestSiteHealRewards",
    "TryModifyRestSiteOptions",
    "TryModifyRewards",
    "TryModifyRewardsLate",
];

/// What `relics.json` says about one relic.
#[derive(Debug, Clone, PartialEq)]
pub struct RelicDef {
    /// The id, e.g. `BURNING_BLOOD`.
    pub id: String,
    /// The pool it is offered from, e.g. `IRONCLAD_RELIC_POOL`.
    pub pool: String,
    /// Starter, Common, Uncommon, Rare, Shop, Event or Ancient.
    pub rarity: String,
    /// The `DynamicVars` by name with their base value, e.g. `Heal` 6.
    pub vars: BTreeMap<String, f64>,
    /// The hooks the relic's class overrides. The coverage test compares this list with
    /// [`relic_hook_coverage`], so a patch that gives a relic a new hook fails a test instead of
    /// being ignored.
    pub overrides: Vec<String>,
}

/// A relic the player holds, with the state that survives between fights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelicInstance {
    /// The relic's id.
    pub id: String,
    /// A running count (Happy Flower's turns, Pendulum's turns, Joss Paper's exhausts).
    pub counter: i32,
    /// Spent for good (`RelicModel.IsUsedUp`).
    pub used_up: bool,
    /// A one-bit memory across rooms (Venerable Tea Set after a rest site).
    pub flag: bool,
}

impl RelicInstance {
    /// A relic fresh from the pool: counter 0, not used up, no flag.
    pub fn new(id: &str) -> Self {
        RelicInstance {
            id: id.to_string(),
            counter: 0,
            used_up: false,
            flag: false,
        }
    }
}

/// Why `relics.json` could not be used.
#[derive(Debug)]
pub enum RelicDbError {
    /// The file could not be read.
    Io(String),
    /// The JSON is not the expected shape (including a relic with no `overrides`, which a game
    /// version too old for the sim's coverage check would be).
    Parse(String),
    /// A relic id that the data does not have.
    UnknownRelic(String),
    /// A held relic applies a power that the power data lacks (or there is no power data).
    Power(PowerDbError),
    /// A held relic draws from a card pool that the card data cannot give (Toolbox's colorless
    /// pool), so the fight could not roll its cards.
    Cards(crate::card::CardDbError),
    /// A held relic procures a potion (Petrified Toad's rock) that the potion data cannot give,
    /// or the fight has no potion data ([`crate::combat::Combat::with_potions`] comes first).
    Potions(crate::potion::PotionDbError),
}

impl fmt::Display for RelicDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RelicDbError::Io(e) => write!(f, "cannot read relic data: {e}"),
            RelicDbError::Parse(e) => write!(f, "cannot parse relic data: {e}"),
            RelicDbError::UnknownRelic(id) => write!(f, "unknown relic id {id:?}"),
            RelicDbError::Power(e) => write!(f, "a relic needs a power the sim lacks: {e}"),
            RelicDbError::Cards(e) => write!(f, "a relic needs a card pool the sim lacks: {e}"),
            RelicDbError::Potions(e) => write!(f, "a relic needs a potion the sim lacks: {e}"),
        }
    }
}

impl std::error::Error for RelicDbError {}

#[derive(Deserialize)]
struct RawFile {
    relics: Vec<RawRelic>,
}

#[derive(Deserialize)]
struct RawRelic {
    id: String,
    pool: String,
    rarity: String,
    overrides: Vec<String>,
    vars: Vec<RawVar>,
}

#[derive(Deserialize)]
struct RawVar {
    name: String,
    base: f64,
}

/// Every relic of one game version, by id.
#[derive(Debug, Clone, Default)]
pub struct RelicDb {
    defs: BTreeMap<String, RelicDef>,
}

impl RelicDb {
    /// Reads `data/<version>/relics.json` from a file.
    pub fn load(path: &Path) -> Result<Self, RelicDbError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| RelicDbError::Io(format!("{}: {e}", path.display())))?;
        Self::from_json_str(&text)
    }

    /// Parses the text of `relics.json`.
    pub fn from_json_str(text: &str) -> Result<Self, RelicDbError> {
        let raw: RawFile =
            serde_json::from_str(text).map_err(|e| RelicDbError::Parse(e.to_string()))?;
        let defs = raw
            .relics
            .into_iter()
            .map(|r| {
                let vars = r.vars.into_iter().map(|v| (v.name, v.base)).collect();
                (
                    r.id.clone(),
                    RelicDef {
                        id: r.id,
                        pool: r.pool,
                        rarity: r.rarity,
                        vars,
                        overrides: r.overrides,
                    },
                )
            })
            .collect();
        Ok(RelicDb { defs })
    }

    /// The definition of a relic, or an error naming the id.
    pub fn get(&self, id: &str) -> Result<&RelicDef, RelicDbError> {
        self.defs
            .get(id)
            .ok_or_else(|| RelicDbError::UnknownRelic(id.to_string()))
    }

    /// Every relic, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &RelicDef> {
        self.defs.values()
    }

    /// A `DynamicVar` of a relic, e.g. `("BURNING_BLOOD", "Heal")`.
    pub fn var(&self, id: &str, name: &str) -> Result<f64, RelicDbError> {
        self.get(id)?
            .vars
            .get(name)
            .copied()
            .ok_or_else(|| RelicDbError::UnknownRelic(format!("{id}.{name}")))
    }
}

/// The hooks of a relic that the sim handles, by hook name; the other half of
/// [`RelicDef::overrides`]. A `Code:Class` entry names behaviour that another class reads off the
/// relic and that the data's `overrides` cannot show (Paper Phrog is read by `VulnerablePower`).
pub fn relic_hook_coverage(id: &str) -> &'static [(&'static str, HookStatus)] {
    use HookStatus::{Modelled, NoEffect};
    match id {
        "VAJRA" | "ODDLY_SMOOTH_STONE" | "GORGET" | "GIRYA" | "SLING_OF_COURAGE"
        | "STONE_CRACKER" | "BRONZE_SCALES" => &[("AfterRoomEntered", Modelled)],
        "PANTOGRAPH" => &[
            (
                "AfterRoomEntered",
                NoEffect("only decides an icon; the heal is `BeforeCombatStart`"),
            ),
            ("BeforeCombatStart", Modelled),
        ],
        "ETERNAL_FEATHER" => &[(
            "AfterRoomEntered",
            NoEffect("heals in a rest site room only; the run step 6.2 owns it"),
        )],
        "PLANISPHERE" => &[(
            "AfterRoomEntered",
            NoEffect("heals on entering an unknown map point; the run step 6.2 owns it"),
        )],
        "LUCKY_FYSH" => &[(
            "AfterCardChangedPiles",
            NoEffect("pays gold when a card joins the Deck; the run step 6.2 owns it"),
        )],
        "BING_BONG" | "DARKSTONE_PERIAPT" => &[(
            "AfterCardChangedPiles",
            NoEffect(
                "reacts to a card joining the Deck (heal or max HP); the run step 6.2 owns it",
            ),
        )],
        "LORDS_PARASOL" | "MAW_BANK" | "SILVER_CRUCIBLE" | "WINGED_BOOTS" => &[(
            "AfterRoomEntered",
            NoEffect("acts on the map, shop or rewards of a room; the run step 6.2 owns it"),
        )],
        "ARCHAIC_TOOTH" | "TOUCH_OF_OROBAS" | "YUMMY_COOKIE" => &[(
            "AfterCloned",
            NoEffect("copies fields when the relic is cloned; no fight can do that"),
        )],
        "PAELS_TOOTH" => &[
            (
                "AfterCloned",
                NoEffect("copies fields when the relic is cloned; no fight can do that"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("returns removed cards to the Deck; the run step 6.2 owns it"),
            ),
        ],
        "FISHING_ROD" | "TOY_BOX" | "WONGOS_MYSTERY_TICKET" => &[(
            "AfterCombatEnd",
            NoEffect("changes the Deck, relics or rewards after a fight; the run step 6.2 owns it"),
        )],
        "WAR_HAMMER" | "SWORD_OF_STONE" => &[(
            "AfterCombatVictory",
            NoEffect(
                "upgrades a Deck card or replaces a relic after a win; the run step 6.2 owns it",
            ),
        )],
        "FAKE_ANCHOR" | "TEA_OF_DISCOURTESY" => &[("BeforeCombatStart", Modelled)],
        "SWORD_OF_JADE" | "EMBER_TEA" => &[("AfterRoomEntered", Modelled)],
        "ROYAL_POISON" | "BONE_TEA" => &[("AfterPlayerTurnStart", Modelled)],
        "FAKE_BLOOD_VIAL" => &[("AfterPlayerTurnStartLate", Modelled)],
        "VERY_HOT_COCOA" | "DIAMOND_DIADEM" | "SEAL_OF_GOLD" => &[("AfterSideTurnStart", Modelled)],
        "FAKE_VENERABLE_TEA_SET" => &[
            ("AfterEnergyReset", Modelled),
            (
                "AfterRoomEntered",
                NoEffect("acts in a rest site room only; the run sets the flag"),
            ),
        ],
        "FUR_COAT" => &[
            ("BeforeCombatStart", Modelled),
            ("AfterCreatureAddedToCombat", Modelled),
        ],
        "PHILOSOPHERS_STONE" => &[
            ("ModifyMaxEnergy", Modelled),
            ("AfterRoomEntered", Modelled),
            ("AfterCreatureAddedToCombat", Modelled),
        ],
        "BLESSED_ANTLER" => &[("ModifyMaxEnergy", Modelled), ("BeforeHandDraw", Modelled)],
        "BLOOD_SOAKED_ROSE" | "ECTOPLASM" | "PRISMATIC_GEM" => &[("ModifyMaxEnergy", Modelled)],
        "PUMPKIN_CANDLE" => &[("ModifyMaxEnergy", Modelled), ("AfterCombatEnd", Modelled)],
        "SPIKED_GAUNTLETS" => &[
            ("ModifyMaxEnergy", Modelled),
            ("TryModifyEnergyCostInCombat", Modelled),
        ],
        "PAELS_FLESH" => &[
            ("ModifyMaxEnergy", Modelled),
            (
                "BeforeCombatStart",
                NoEffect("only refreshes its counter display"),
            ),
            (
                "BeforeSideTurnStart",
                NoEffect("only refreshes its counter display"),
            ),
            ("AfterSideTurnStart", NoEffect("only sets its icon status")),
            ("AfterCombatEnd", NoEffect("only resets its icon status")),
        ],
        "ANCHOR" => &[("BeforeCombatStart", Modelled)],
        "BAG_OF_MARBLES" | "RED_MASK" => &[("BeforeSideTurnStart", Modelled)],
        "BURNING_BLOOD" | "BLACK_BLOOD" => &[("AfterCombatVictory", Modelled)],
        "CHOSEN_CHEESE" => &[("AfterCombatEnd", Modelled)],
        "STRIKE_DUMMY" | "FAKE_STRIKE_DUMMY" => &[("ModifyDamageAdditive", Modelled)],
        "DAUGHTER_OF_THE_WIND" | "LOST_WISP" | "IRON_CLUB" => &[("AfterCardPlayed", Modelled)],
        "VELVET_CHOKER" => &[
            ("ModifyMaxEnergy", Modelled),
            ("ShouldPlay", Modelled),
            ("AfterCardPlayed", Modelled),
            ("BeforeSideTurnStart", Modelled),
            (
                "AfterRoomEntered",
                NoEffect("clears a per-fight count; a new fight starts clear"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("clears a per-fight count; a new fight starts clear"),
            ),
        ],
        "BRILLIANT_SCARF" => &[
            ("AfterCardPlayed", Modelled),
            ("BeforeSideTurnStart", Modelled),
            ("TryModifyEnergyCostInCombatLate", Modelled),
            (
                "TryModifyStarCost",
                NoEffect("makes the same card's Star cost 0; the sim has no Stars (`TODO(4.7f1)`)"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("clears a per-fight count; a new fight starts clear"),
            ),
        ],
        "THROWING_AXE" => &[
            ("ModifyCardPlayCount", Modelled),
            ("AfterModifyingCardPlayCount", Modelled),
            (
                "AfterRoomEntered",
                NoEffect("resets a per-fight flag; a new fight starts clear"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("resets a per-fight flag; a new fight starts clear"),
            ),
        ],
        "THE_BOOT" => &[
            ("ModifyHpLostAfterOstyLate", Modelled),
            (
                "AfterModifyingHpLostAfterOsty",
                NoEffect("only plays the relic's flash"),
            ),
        ],
        "HAND_DRILL" => &[("AfterBlockBroken", Modelled)],
        "PAELS_LEGION" => &[
            ("ModifyBlockMultiplicative", Modelled),
            ("AfterModifyingBlockAmount", Modelled),
            ("AfterCardPlayed", Modelled),
            ("AfterSideTurnStart", Modelled),
            (
                "BeforeCombatStart",
                NoEffect(
                    "summons its pet (`PlayerCmd.AddPet`), a 9999 HP ally that only plays animations: \
                     it is on the player's side but not a player creature, rolls no HP and takes no \
                     turn, and no `AfterCreatureAddedToCombat` listener acts on an ally",
                ),
            ),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "BIIIG_HUG" => &[
            ("AfterShuffle", Modelled),
            (
                "AfterObtained",
                NoEffect("removes cards from the Deck; the run step 6.2 owns it"),
            ),
        ],
        "HISTORY_COURSE" => &[
            ("AfterAutoPrePlayPhaseEntered", Modelled),
            ("Code:PlayerTurnPhase", Modelled),
        ],
        "PAELS_EYE" => &[
            ("BeforeSideTurnEndEarly", Modelled),
            ("ShouldTakeExtraTurn", Modelled),
            ("AfterTakingExtraTurn", Modelled),
            // The extra turn itself and `PlayerCombatState.TurnNumber` live in `CombatManager`.
            ("Code:CombatManager", Modelled),
            (
                "BeforeCardPlayed",
                NoEffect("only sets the relic's UI status"),
            ),
            (
                "AfterSideTurnStart",
                NoEffect(
                    "multiplayer: whether the owner took part in the last turn; always true alone",
                ),
            ),
            (
                "AfterObtained",
                NoEffect("multiplayer: same flag, set when the relic is obtained"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("clears the used flag; a new fight starts clear"),
            ),
        ],
        // The potion belt (4.3d4a). Belt Buckle keeps its Dexterity bit per fight
        // (`BELT_BUCKLE_DEX`), so the two combat-end hooks only reset what a new fight clears.
        "BELT_BUCKLE" => &[
            ("BeforeCombatStart", Modelled),
            ("AfterPotionProcured", Modelled),
            ("AfterPotionDiscarded", Modelled),
            ("AfterPotionUsed", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("clears the Dexterity bit; a new fight starts clear"),
            ),
            (
                "AfterCombatVictory",
                NoEffect("clears the Dexterity bit; a new fight starts clear"),
            ),
        ],
        "DELICATE_FROND" => &[("BeforeCombatStart", Modelled)],
        "REPTILE_TRINKET" => &[
            ("AfterPotionUsed", Modelled),
            ("Code:ReptileTrinketPower", Modelled),
        ],
        "PETRIFIED_TOAD" => &[("BeforeCombatStartLate", Modelled)],
        "SOZU" => &[
            ("ModifyMaxEnergy", Modelled),
            ("ShouldProcurePotion", Modelled),
        ],
        "WHISPERING_EARRING" => &[
            ("ModifyMaxEnergy", Modelled),
            ("AfterAutoPrePlayPhaseEnteredLate", Modelled),
            ("Code:PlayerTurnPhase", Modelled),
        ],
        "RAZOR_TOOTH" => &[("AfterCardPlayed", Modelled)],
        "MUSIC_BOX" => &[
            ("BeforeCardPlayed", Modelled),
            ("AfterCardPlayed", Modelled),
            ("BeforeSideTurnStart", Modelled),
            // `KeywordSources.Local`: its Ethereal is stored on the clone, so it survives Hex
            // ending (`Combat::added_keywords`).
            ("Code:KeywordSources", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("clears per-fight state; a new fight starts clear"),
            ),
        ],
        "FORGOTTEN_SOUL" => &[("AfterCardExhausted", Modelled)],
        "BOOK_OF_FIVE_RINGS" => &[(
            "AfterCardChangedPiles",
            NoEffect(
                "counts cards entering the Deck (rewards, shops, events); the run step 6.2 owns it",
            ),
        )],
        "MEAL_TICKET" => &[(
            "AfterRoomEntered",
            NoEffect("heals in a shop room only; the run step 6.2 owns it"),
        )],
        "REGAL_PILLOW" => &[(
            "AfterRoomEntered",
            NoEffect("only sets its icon; its rest site heal is run step 6.2"),
        )],
        "PAPER_PHROG" => &[("Code:VulnerablePower", Modelled)],
        "PAPER_KRANE" => &[("Code:WeakPower", Modelled)],
        "CHARONS_ASHES" => &[("AfterCardExhausted", Modelled)],
        "SELF_FORMING_CLAY" => &[("AfterDamageReceived", Modelled)],
        "DEMON_TONGUE" => &[
            ("AfterDamageReceived", Modelled),
            ("BeforeSideTurnStart", Modelled),
        ],
        "CENTENNIAL_PUZZLE" => &[
            ("AfterDamageReceived", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("clears a per-fight flag; a new fight starts clear"),
            ),
        ],
        "RED_SKULL" => &[
            ("AfterRoomEntered", Modelled),
            ("AfterCurrentHpChanged", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("clears per-fight state; a new fight starts clear"),
            ),
        ],
        "RUINED_HELMET" => &[
            ("TryModifyPowerAmountReceived", Modelled),
            ("AfterModifyingPowerAmountReceived", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("clears a per-fight flag; a new fight starts clear"),
            ),
        ],
        "ICE_CREAM" => &[("ShouldPlayerResetEnergy", Modelled)],
        "VENERABLE_TEA_SET" => &[
            ("AfterEnergyReset", Modelled),
            (
                "AfterRoomEntered",
                NoEffect("acts in a rest site room only; the run sets the flag"),
            ),
        ],
        "PENDULUM" => &[
            ("BeforeHandDraw", Modelled),
            ("ModifyHandDraw", Modelled),
            ("AfterCombatEnd", NoEffect("resets its icon only")),
        ],
        "BAG_OF_PREPARATION" | "PAELS_BLOOD" | "RING_OF_THE_DRAKE" => {
            &[("ModifyHandDraw", Modelled)]
        }
        "SNECKO_EYE" => &[
            ("BeforeCombatStart", Modelled),
            ("ModifyHandDraw", Modelled),
        ],
        "FAKE_SNECKO_EYE" => &[("BeforeCombatStart", Modelled)],
        "RADIANT_PEARL" | "JEWELED_MASK" => &[("BeforeHandDraw", Modelled)],
        "CROSSBOW" => &[("AfterSideTurnStart", Modelled)],
        "CHOICES_PARADOX" | "TOASTY_MITTENS" | "MR_STRUGGLES" => {
            &[("AfterPlayerTurnStart", Modelled)]
        }
        "SAI" => &[("AfterSideTurnStart", Modelled)],
        "PAELS_TEARS" => &[
            (
                "AfterCombatEnd",
                NoEffect("clears a per-fight flag; the sim's flag ends with the fight"),
            ),
            ("AfterSideTurnStart", Modelled),
            ("BeforeSideTurnEnd", Modelled),
        ],
        "SPARKLING_ROUGE" => &[("AfterBlockCleared", Modelled)],
        "RUNIC_PYRAMID" => &[("ShouldFlush", Modelled)],
        "FIDDLE" => &[
            ("AfterPreventingDraw", NoEffect("only flashes the relic")),
            ("ModifyHandDraw", Modelled),
            ("ShouldDraw", Modelled),
        ],
        "BIG_MUSHROOM" => &[
            (
                "AfterRoomEntered",
                NoEffect("only scales the creature's model"),
            ),
            ("ModifyHandDraw", Modelled),
        ],
        "BOOMING_CONCH" => &[
            ("AfterSideTurnStart", Modelled),
            ("ModifyHandDraw", Modelled),
        ],
        "POLLINOUS_CORE" => &[
            ("AfterCombatEnd", NoEffect("resets its icon only")),
            ("AfterModifyingHandDraw", Modelled),
            ("BeforeHandDraw", Modelled),
            ("ModifyHandDraw", Modelled),
        ],
        "FESTIVE_POPPER" => &[("AfterPlayerTurnStart", Modelled)],
        "BLOOD_VIAL" => &[("AfterPlayerTurnStartLate", Modelled)],
        "LANTERN" | "BRIMSTONE" => &[("AfterSideTurnStart", Modelled)],
        "HAPPY_FLOWER" | "FAKE_HAPPY_FLOWER" => &[
            ("AfterSideTurnStart", Modelled),
            ("AfterCombatEnd", NoEffect("resets its icon only")),
        ],
        "CANDELABRA" | "CHANDELIER" | "AKABEKO" => &[("AfterSideTurnStart", Modelled)],
        "HORN_CLEAT" | "CAPTAINS_WHEEL" => &[("AfterBlockCleared", Modelled)],
        "MERCURY_HOURGLASS" | "BELLOWS" => &[("AfterPlayerTurnStart", Modelled)],
        "RINGING_TRIANGLE" => &[("ShouldFlush", Modelled)],
        "GAMBLING_CHIP" | "VEXING_PUZZLEBOX" => &[("AfterPlayerTurnStart", Modelled)],
        "TOOLBOX" => &[("BeforeHandDraw", Modelled)],
        "MINIATURE_CANNON" | "MYSTIC_LIGHTER" => &[("ModifyDamageAdditive", Modelled)],
        "CHEMICAL_X" => &[
            ("ModifyXValue", Modelled),
            ("Code:CardModel", Modelled),
            (
                "BeforeCardPlayed",
                NoEffect("the override returns without doing anything"),
            ),
        ],
        "VAMBRACE" => &[
            ("ModifyBlockMultiplicative", Modelled),
            ("AfterModifyingBlockAmount", Modelled),
            ("AfterCardPlayed", Modelled),
            (
                "BeforeCombatStart",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "THE_ABACUS" => &[("AfterShuffle", Modelled)],
        "UNCEASING_TOP" => &[
            ("AfterHandEmptied", Modelled),
            ("Code:CombatManager", Modelled),
        ],
        "TUNGSTEN_ROD" => &[
            ("ModifyHpLostAfterOsty", Modelled),
            (
                "AfterModifyingHpLostAfterOsty",
                NoEffect("only plays the relic's flash"),
            ),
        ],
        "BEATING_REMNANT" => &[
            ("ModifyHpLostAfterOsty", Modelled),
            ("AfterDamageReceived", Modelled),
            ("BeforeSideTurnStart", Modelled),
            (
                "AfterModifyingHpLostAfterOsty",
                NoEffect("only plays the relic's flash"),
            ),
        ],
        "LIZARD_TAIL" => &[
            ("ShouldDieLate", Modelled),
            ("AfterPreventingDeath", Modelled),
        ],
        "GREMLIN_HORN" => &[("AfterDeath", Modelled)],
        "MEAT_ON_THE_BONE" => &[
            ("AfterCombatVictoryEarly", Modelled),
            (
                "BeforeCombatStart",
                NoEffect("only sets the relic's icon status"),
            ),
            (
                "AfterCurrentHpChanged",
                NoEffect("only sets the relic's icon status"),
            ),
        ],
        "LAVA_LAMP" => &[
            ("AfterRoomEntered", Modelled),
            ("AfterDamageReceived", Modelled),
            (
                "TryModifyCardRewardOptionsLate",
                NoEffect("upgrades the card rewards after a fight; the run step 6.2 owns it"),
            ),
        ],
        "ORICHALCUM" | "FAKE_ORICHALCUM" => &[
            ("BeforeSideTurnEndVeryEarly", Modelled),
            ("BeforeSideTurnEnd", Modelled),
            ("BeforeSideTurnStart", Modelled),
        ],
        "CLOAK_CLASP" | "SCREAMING_FLAGON" => &[("BeforeSideTurnEnd", Modelled)],
        "PARRYING_SHIELD" => &[("AfterSideTurnEnd", Modelled)],
        "STURDY_CLAMP" => &[
            ("ShouldClearBlock", Modelled),
            ("AfterPreventingBlockClear", Modelled),
        ],
        "STONE_CALENDAR" => &[
            ("BeforeSideTurnEnd", Modelled),
            (
                "AfterSideTurnStart",
                NoEffect("only refreshes its counter display"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("only resets its counter display"),
            ),
            (
                "AfterRoomEntered",
                NoEffect("only resets its counter display"),
            ),
        ],
        "BREAD" => &[
            ("ModifyMaxEnergy", Modelled),
            ("AfterSideTurnStart", Modelled),
        ],
        "KUNAI" | "SHURIKEN" | "ORNAMENTAL_FAN" => &[
            ("AfterCardPlayed", Modelled),
            ("BeforeSideTurnStart", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "KUSARIGAMA" => &[
            ("AfterCardPlayed", Modelled),
            ("AfterSideTurnEnd", Modelled),
            (
                "BeforeCombatStart",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "LETTER_OPENER" => &[
            ("AfterCardPlayed", Modelled),
            ("AfterSideTurnStart", Modelled),
            (
                "BeforeCombatStart",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "NUNCHAKU" | "TUNING_FORK" | "GAME_PIECE" => &[("AfterCardPlayed", Modelled)],
        "PERMAFROST" => &[
            ("AfterCardPlayed", Modelled),
            (
                "AfterRoomEntered",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "RAINBOW_RING" => &[
            ("AfterCardPlayed", Modelled),
            ("BeforeSideTurnStart", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "RIPPLE_BASIN" => &[
            ("BeforeSideTurnEnd", Modelled),
            (
                "AfterCardPlayed",
                NoEffect("only sets the relic's icon status"),
            ),
            (
                "BeforeSideTurnStart",
                NoEffect("only sets the relic's icon status"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("only sets the relic's icon status"),
            ),
        ],
        "ART_OF_WAR" => &[
            ("AfterCardPlayed", Modelled),
            ("AfterSideTurnEnd", Modelled),
            ("AfterEnergyReset", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "POCKETWATCH" => &[
            ("AfterCardPlayed", Modelled),
            ("BeforeSideTurnStart", Modelled),
            ("ModifyHandDraw", Modelled),
            (
                "AfterModifyingHandDraw",
                NoEffect("the override returns without doing anything"),
            ),
            (
                "AfterSideTurnStart",
                NoEffect("only refreshes its icon status"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "BURNING_STICKS" => &[
            ("AfterCardExhausted", Modelled),
            (
                "AfterRoomEntered",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "JOSS_PAPER" => &[
            ("AfterCardExhausted", Modelled),
            ("AfterSideTurnEnd", Modelled),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "GHOST_SEED" => &[
            ("AfterRoomEntered", Modelled),
            ("AfterCardEnteredCombat", Modelled),
        ],
        "PEN_NIB" => &[
            ("BeforeCardPlayed", Modelled),
            ("AfterCardPlayed", Modelled),
            ("ModifyDamageMultiplicative", Modelled),
        ],
        "UNSETTLING_LAMP" => &[
            ("BeforePowerAmountChanged", Modelled),
            ("ModifyPowerAmountGivenMultiplicative", Modelled),
            ("AfterCardPlayed", Modelled),
            (
                "BeforeCombatStart",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
            (
                "AfterCombatEnd",
                NoEffect("resets per-fight state; a new fight starts clear"),
            ),
        ],
        "MUMMIFIED_HAND" => &[("AfterCardPlayed", Modelled)],
        "INTIMIDATING_HELMET" => &[("BeforeCardPlayed", Modelled)],
        _ => &[],
    }
}
