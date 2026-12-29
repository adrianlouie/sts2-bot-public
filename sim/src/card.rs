//! Card definitions read from `data/<game-version>/cards.json`, and the card instances in a fight.
//!
//! Sits between the extracted data and `combat`: the database says what a card *is* (type, cost,
//! keywords), an instance says which copy it is and at what upgrade level. Only what the core
//! combat state needs is read, plus the facts the effect DSL (`effect`, step 4.2) refers to: target
//! type, tags, pool and the numeric vars at each upgrade level. An unknown card type, keyword,
//! target or tag is an error, never a silent default, so a game patch that adds one is noticed.
//!
//! It also answers which cards a generation effect can draw from ([`CardDb::generation_pool`]),
//! which needs the rarity, the multiplayer constraint, the generation flag and the pool order.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;

use serde::Deserialize;

/// What kind of card this is (`CardType` in the game). Decides where a played card goes: a
/// `Power` leaves combat (`CardModel.GetResultLocationForCardPlay`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum CardType {
    /// Deals damage, usually.
    Attack,
    /// Block, draw, and other non-damage effects.
    Skill,
    /// Stays in play for the rest of the fight.
    Power,
    /// Added by enemies (Burn, Dazed).
    Status,
    /// Added by events and relics.
    Curse,
    /// A quest card of an event.
    Quest,
    /// The game's `None` type (one card, `MAD_SCIENCE`).
    None,
}

/// A card's rarity (`CardRarity`). Generation skips `Basic`, `Ancient` and `Event`
/// (`CardFactory.FilterForCombat`, `CardFactory.cs:162`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rarity {
    /// Starter cards.
    Basic,
    /// Common.
    Common,
    /// Uncommon.
    Uncommon,
    /// Rare.
    Rare,
    /// Offered only by ancients.
    Ancient,
    /// Offered only by events.
    Event,
    /// Made by other cards (Giant Rock, Shiv).
    Token,
    /// Status cards (Wound, Burn).
    Status,
    /// Curses.
    Curse,
    /// Quest cards.
    Quest,
    /// The game's `None` rarity.
    None,
}

impl Rarity {
    /// The place of this rarity in the game's `CardRarity` enum, which the draw pile's selection
    /// screen sorts by (`CardSelectCmd.FromCombatPile`, `orderby c.Rarity`); `None` comes first.
    pub fn order(self) -> u8 {
        match self {
            Rarity::None => 0,
            Rarity::Basic => 1,
            Rarity::Common => 2,
            Rarity::Uncommon => 3,
            Rarity::Rare => 4,
            Rarity::Ancient => 5,
            Rarity::Event => 6,
            Rarity::Token => 7,
            Rarity::Status => 8,
            Rarity::Curse => 9,
            Rarity::Quest => 10,
        }
    }
}

/// A card keyword that the turn loop acts on (`CardKeyword`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Keyword {
    /// Goes to the exhaust pile when played.
    Exhaust,
    /// Exhausts at end of turn if still in hand.
    Ethereal,
    /// Stays in hand at end of turn.
    Retain,
    /// Starts in the opening hand.
    Innate,
    /// Cannot be played.
    Unplayable,
    /// Played for free when discarded (`TODO(4.7d2)`: not simulated yet).
    Sly,
    /// Cannot be removed from the deck; no effect inside a fight.
    Eternal,
}

/// Who a card is aimed at (`TargetType` in the game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetType {
    /// The player; no target is chosen.
    SelfOnly,
    /// One enemy, chosen by the player.
    AnyEnemy,
    /// Every enemy.
    AllEnemies,
    /// One enemy picked by the `targets` RNG stream.
    RandomEnemy,
    /// One ally (multiplayer; the player in single player).
    AnyAlly,
    /// Every ally.
    AllAllies,
    /// No target at all (curses, statuses).
    None,
}

/// A card tag that other cards count (`CardTag`), e.g. Perfected Strike counts `Strike`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum CardTag {
    /// Basic and class Strikes.
    Strike,
    /// Basic and class Defends.
    Defend,
    /// Shivs (Silent).
    Shiv,
    /// Necrobinder minions.
    Minion,
    /// Necrobinder's Osty attacks.
    OstyAttack,
}

/// What a card costs to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cost {
    /// A fixed energy cost (0 and up).
    Energy(u32),
    /// X cost: spends all energy and records X (`CardModel.SpendResources`).
    X,
    /// No cost at all: curses, statuses and quest cards, which are `Unplayable`.
    None,
}

/// Static facts about one card at one upgrade level.
#[derive(Debug, Clone, PartialEq)]
pub struct CardStats {
    /// Energy cost.
    pub cost: Cost,
    /// Keywords at this level (an upgrade can add or drop one, e.g. Innate).
    pub keywords: Vec<Keyword>,
    /// The card's numeric vars (`DynamicVars`) by name at this level, e.g. `Damage`. Fractions
    /// such as Tank's 1.5 are kept, so the values are `f64`.
    pub vars: BTreeMap<String, f64>,
}

/// One card of the game, by id, with its base and upgraded stats.
#[derive(Debug, Clone, PartialEq)]
pub struct CardDef {
    /// The game's id, e.g. `STRIKE_IRONCLAD`.
    pub id: String,
    /// Card type.
    pub card_type: CardType,
    /// Who the card is aimed at.
    pub target: TargetType,
    /// Tags other cards count.
    pub tags: Vec<CardTag>,
    /// The card pool, e.g. `IRONCLAD_CARD_POOL`.
    pub pool: String,
    /// The playable character the card belongs to, lowercase as the data has it (`ironclad`);
    /// `None` for colorless, event, token, status and curse cards, and in data extracted before
    /// the field existed.
    pub character: Option<String>,
    /// Rarity.
    pub rarity: Rarity,
    /// True if the card only exists in a multiplayer run (`CardMultiplayerConstraint`), so a
    /// one-player fight never generates it (`CardFactory.FilterForPlayerCount`).
    pub multiplayer_only: bool,
    /// False for cards the game never generates in combat (`CanBeGeneratedInCombat`: Feed, Not Yet).
    pub generated_in_combat: bool,
    /// Place in the pool's `GenerateAllCards` order. Generation draws in this order, which is not
    /// id order; `None` in data extracted before ModelDump 6.
    pub pool_index: Option<u32>,
    /// True if `OnPlay` applies the upgrade itself (Armaments, Cascade, ...), so the data's upgrade
    /// entry shows no change and an effect program must be given for the upgraded card.
    pub upgrade_in_effect_code: bool,
    /// The `CardModel` members the game's class overrides (`OnPlay`, `AfterCardExhausted`, ...).
    /// Anything beyond `OnPlay` and `OnUpgrade` is behaviour outside the effect program.
    pub overrides: Vec<String>,
    /// Stats at upgrade level 0.
    pub base: CardStats,
    /// Stats at upgrade level 1, if the card can be upgraded.
    pub upgraded: Option<CardStats>,
}

impl CardDef {
    /// The stats of this card at an upgrade level. Levels above 1 use the level 1 stats: the
    /// extracted data has one upgrade per card (`TODO(4.8)`: multi-level upgrades, none exist in
    /// v0.111.1).
    pub fn stats(&self, upgrade: u8) -> &CardStats {
        match (&self.upgraded, upgrade) {
            (Some(up), 1..) => up,
            _ => &self.base,
        }
    }
}

/// Index of a card in the [`CardDb`]. Definitions are sorted by id, so comparing indexes compares
/// ids the way the game does (`ModelId.CompareTo`, ordinal).
pub type CardIdx = u32;

/// One copy of a card in a fight.
///
/// The derived order is (definition, upgrade, uid): the game's `CardModel.CompareTo` (id, then
/// upgrade level) with the uid breaking ties. **Do not sort cards by it where the game sorts**: the
/// game's order of equal copies is whatever `List.Sort` leaves, and copies differ by what
/// `CompareTo` ignores (an enchantment). Sort with `rng::dotnet_sort_by` on (def, upgrade) instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CardInstance {
    /// Which card.
    pub def: CardIdx,
    /// Upgrade level (0 or 1).
    pub upgrade: u8,
    /// Unique among the cards of one fight, in deck order.
    pub uid: u32,
}

/// Why `cards.json` could not be used.
#[derive(Debug)]
pub enum CardDbError {
    /// The file could not be read.
    Io(String),
    /// The JSON is not the expected shape.
    Parse(String),
    /// A card type the sim does not know (a new game version?).
    UnknownType { card: String, value: String },
    /// A keyword the sim does not know.
    UnknownKeyword { card: String, value: String },
    /// A target type the sim does not know.
    UnknownTarget { card: String, value: String },
    /// A card tag the sim does not know.
    UnknownTag { card: String, value: String },
    /// A rarity the sim does not know.
    UnknownRarity { card: String, value: String },
    /// A multiplayer constraint the sim does not know.
    UnknownMultiplayer { card: String, value: String },
    /// A card pool with no cards in the data.
    UnknownPool(String),
    /// A character with no cards in the data (a typo, or a character this game version lacks).
    UnknownCharacter(String),
    /// A character whose cards span more than one pool, so its generation pool is undecided.
    AmbiguousCharacterPool(String),
    /// A card that generation could draw has no `pool_index`: the data predates ModelDump 6, and
    /// guessing id order would silently desynchronise the sim from the game.
    MissingPoolOrder(String),
    /// A deck named a card id that is not in the data.
    UnknownCard(String),
}

impl fmt::Display for CardDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CardDbError::Io(e) => write!(f, "cannot read card data: {e}"),
            CardDbError::Parse(e) => write!(f, "cannot parse card data: {e}"),
            CardDbError::UnknownType { card, value } => {
                write!(f, "card {card} has unknown type {value:?}")
            }
            CardDbError::UnknownKeyword { card, value } => {
                write!(f, "card {card} has unknown keyword {value:?}")
            }
            CardDbError::UnknownTarget { card, value } => {
                write!(f, "card {card} has unknown target {value:?}")
            }
            CardDbError::UnknownTag { card, value } => {
                write!(f, "card {card} has unknown tag {value:?}")
            }
            CardDbError::UnknownRarity { card, value } => {
                write!(f, "card {card} has unknown rarity {value:?}")
            }
            CardDbError::UnknownMultiplayer { card, value } => {
                write!(
                    f,
                    "card {card} has unknown multiplayer constraint {value:?}"
                )
            }
            CardDbError::UnknownPool(pool) => write!(f, "unknown card pool {pool:?}"),
            CardDbError::UnknownCharacter(c) => {
                write!(f, "character {c} has no cards in the data")
            }
            CardDbError::AmbiguousCharacterPool(c) => {
                write!(f, "character {c} has cards in more than one pool")
            }
            CardDbError::MissingPoolOrder(id) => write!(
                f,
                "card {id} has no pool_index: re-extract the data with ModelDump 6 or later"
            ),
            CardDbError::UnknownCard(id) => write!(f, "unknown card id {id:?}"),
        }
    }
}

impl std::error::Error for CardDbError {}

#[derive(Deserialize)]
struct RawFile {
    game_version: String,
    cards: Vec<RawCard>,
}

#[derive(Deserialize)]
struct RawCost {
    energy: Option<u32>,
    x: bool,
}

#[derive(Deserialize)]
struct RawVar {
    name: String,
    base: f64,
}

#[derive(Deserialize)]
struct RawUpgrade {
    cost: RawCost,
    keywords: Vec<String>,
    vars: Vec<RawVar>,
}

#[derive(Deserialize)]
struct RawCard {
    id: String,
    #[serde(rename = "type")]
    card_type: String,
    cost: RawCost,
    keywords: Vec<String>,
    target: String,
    tags: Vec<String>,
    pool: String,
    #[serde(default)]
    character: Option<String>,
    rarity: String,
    multiplayer: String,
    generated_in_combat: bool,
    #[serde(default)]
    pool_index: Option<u32>,
    upgrade_in_effect_code: bool,
    overrides: Vec<String>,
    vars: Vec<RawVar>,
    upgrades: Vec<RawUpgrade>,
}

fn convert_cost(raw: &RawCost) -> Cost {
    if raw.x {
        Cost::X
    } else {
        raw.energy.map_or(Cost::None, Cost::Energy)
    }
}

fn convert_keywords(card: &str, raw: &[String]) -> Result<Vec<Keyword>, CardDbError> {
    raw.iter()
        .map(|k| match k.as_str() {
            "Exhaust" => Ok(Keyword::Exhaust),
            "Ethereal" => Ok(Keyword::Ethereal),
            "Retain" => Ok(Keyword::Retain),
            "Innate" => Ok(Keyword::Innate),
            "Unplayable" => Ok(Keyword::Unplayable),
            "Sly" => Ok(Keyword::Sly),
            "Eternal" => Ok(Keyword::Eternal),
            other => Err(CardDbError::UnknownKeyword {
                card: card.to_string(),
                value: other.to_string(),
            }),
        })
        .collect()
}

fn convert_vars(raw: &[RawVar]) -> BTreeMap<String, f64> {
    raw.iter().map(|v| (v.name.clone(), v.base)).collect()
}

fn convert_target(card: &str, raw: &str) -> Result<TargetType, CardDbError> {
    Ok(match raw {
        "Self" => TargetType::SelfOnly,
        "AnyEnemy" => TargetType::AnyEnemy,
        "AllEnemies" => TargetType::AllEnemies,
        "RandomEnemy" => TargetType::RandomEnemy,
        "AnyAlly" => TargetType::AnyAlly,
        "AllAllies" => TargetType::AllAllies,
        "None" => TargetType::None,
        other => {
            return Err(CardDbError::UnknownTarget {
                card: card.to_string(),
                value: other.to_string(),
            });
        }
    })
}

fn convert_tags(card: &str, raw: &[String]) -> Result<Vec<CardTag>, CardDbError> {
    raw.iter()
        .map(|t| match t.as_str() {
            "Strike" => Ok(CardTag::Strike),
            "Defend" => Ok(CardTag::Defend),
            "Shiv" => Ok(CardTag::Shiv),
            "Minion" => Ok(CardTag::Minion),
            "OstyAttack" => Ok(CardTag::OstyAttack),
            other => Err(CardDbError::UnknownTag {
                card: card.to_string(),
                value: other.to_string(),
            }),
        })
        .collect()
}

fn convert_rarity(card: &str, raw: &str) -> Result<Rarity, CardDbError> {
    Ok(match raw {
        "Basic" => Rarity::Basic,
        "Common" => Rarity::Common,
        "Uncommon" => Rarity::Uncommon,
        "Rare" => Rarity::Rare,
        "Ancient" => Rarity::Ancient,
        "Event" => Rarity::Event,
        "Token" => Rarity::Token,
        "Status" => Rarity::Status,
        "Curse" => Rarity::Curse,
        "Quest" => Rarity::Quest,
        "None" => Rarity::None,
        other => {
            return Err(CardDbError::UnknownRarity {
                card: card.to_string(),
                value: other.to_string(),
            });
        }
    })
}

/// Whether a card is multiplayer-only; `singleplayer_only` cards stay in a one-player fight.
fn convert_multiplayer(card: &str, raw: &str) -> Result<bool, CardDbError> {
    match raw {
        "any" | "singleplayer_only" => Ok(false),
        "multiplayer_only" => Ok(true),
        other => Err(CardDbError::UnknownMultiplayer {
            card: card.to_string(),
            value: other.to_string(),
        }),
    }
}

fn convert_type(card: &str, raw: &str) -> Result<CardType, CardDbError> {
    Ok(match raw {
        "Attack" => CardType::Attack,
        "Skill" => CardType::Skill,
        "Power" => CardType::Power,
        "Status" => CardType::Status,
        "Curse" => CardType::Curse,
        "Quest" => CardType::Quest,
        "None" => CardType::None,
        other => {
            return Err(CardDbError::UnknownType {
                card: card.to_string(),
                value: other.to_string(),
            });
        }
    })
}

/// Every card of one game version.
#[derive(Debug, Clone)]
pub struct CardDb {
    game_version: String,
    defs: Vec<CardDef>,
    index: HashMap<String, CardIdx>,
}

impl CardDb {
    /// Reads `data/<version>/cards.json` from a file.
    pub fn load(path: &Path) -> Result<Self, CardDbError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| CardDbError::Io(format!("{}: {e}", path.display())))?;
        Self::from_json_str(&text)
    }

    /// Parses the text of `cards.json`. Definitions are sorted by id so that [`CardIdx`] order is
    /// the game's id order.
    pub fn from_json_str(text: &str) -> Result<Self, CardDbError> {
        let raw: RawFile =
            serde_json::from_str(text).map_err(|e| CardDbError::Parse(e.to_string()))?;
        let mut defs = Vec::with_capacity(raw.cards.len());
        for c in &raw.cards {
            let base = CardStats {
                cost: convert_cost(&c.cost),
                keywords: convert_keywords(&c.id, &c.keywords)?,
                vars: convert_vars(&c.vars),
            };
            let upgraded = match c.upgrades.first() {
                Some(u) => Some(CardStats {
                    cost: convert_cost(&u.cost),
                    keywords: convert_keywords(&c.id, &u.keywords)?,
                    vars: convert_vars(&u.vars),
                }),
                None => None,
            };
            defs.push(CardDef {
                id: c.id.clone(),
                card_type: convert_type(&c.id, &c.card_type)?,
                target: convert_target(&c.id, &c.target)?,
                tags: convert_tags(&c.id, &c.tags)?,
                pool: c.pool.clone(),
                character: c.character.clone(),
                rarity: convert_rarity(&c.id, &c.rarity)?,
                multiplayer_only: convert_multiplayer(&c.id, &c.multiplayer)?,
                generated_in_combat: c.generated_in_combat,
                pool_index: c.pool_index,
                upgrade_in_effect_code: c.upgrade_in_effect_code,
                overrides: c.overrides.clone(),
                base,
                upgraded,
            });
        }
        defs.sort_by(|a, b| a.id.cmp(&b.id));
        let index = defs
            .iter()
            .enumerate()
            .map(|(i, d)| (d.id.clone(), i as CardIdx))
            .collect();
        Ok(CardDb {
            game_version: raw.game_version,
            defs,
            index,
        })
    }

    /// The game version the data was extracted from, e.g. `v0.111.1`.
    pub fn game_version(&self) -> &str {
        &self.game_version
    }

    /// Number of cards.
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// True if there are no cards.
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// The index of a card id.
    pub fn idx(&self, id: &str) -> Result<CardIdx, CardDbError> {
        self.index
            .get(id)
            .copied()
            .ok_or_else(|| CardDbError::UnknownCard(id.to_string()))
    }

    /// The definition at an index. Panics only for an index this database did not hand out.
    pub fn def(&self, idx: CardIdx) -> &CardDef {
        &self.defs[idx as usize]
    }

    /// The card pool of a playable character, read from the data (`CharacterModel.CardPool`): the
    /// one pool all the cards that name the character share. `character` is the bridge's name
    /// (`IRONCLAD`); the data's is lowercase.
    ///
    /// # Errors
    /// `UnknownCharacter` when no card names it, `AmbiguousCharacterPool` when its cards span pools.
    pub fn character_pool(&self, character: &str) -> Result<&str, CardDbError> {
        let wanted = character.to_ascii_lowercase();
        let mut pools = self
            .defs
            .iter()
            .filter(|d| d.character.as_deref() == Some(wanted.as_str()))
            .map(|d| d.pool.as_str());
        let first = pools
            .next()
            .ok_or_else(|| CardDbError::UnknownCharacter(character.to_string()))?;
        if pools.any(|p| p != first) {
            return Err(CardDbError::AmbiguousCharacterPool(character.to_string()));
        }
        Ok(first)
    }

    /// The cards a generation effect in a one-player fight can draw from, in the order the game
    /// draws them: the pool's `GenerateAllCards` order (`CardPoolModel.AllCards`, `:44`).
    ///
    /// Mirrors `GetUnlockedCards` (`CardPoolModel.cs:101-114`) and `CardFactory.FilterForCombat`
    /// (`:162`): leave out `locked` cards (not yet unlocked through epochs,
    /// `IroncladCardPool.FilterThroughEpochs`), multiplayer-only cards, cards the game never
    /// generates, and `Basic`, `Ancient` and `Event` rarities. A character's own pool never repeats
    /// a card, so the game's `Distinct` changes nothing here.
    ///
    /// # Errors
    /// `UnknownPool` when no card has this pool, and `MissingPoolOrder` when a card that would be
    /// drawn has no `pool_index`.
    pub fn generation_pool(
        &self,
        pool: &str,
        locked: &[CardIdx],
    ) -> Result<Vec<CardIdx>, CardDbError> {
        if !self.defs.iter().any(|d| d.pool == pool) {
            return Err(CardDbError::UnknownPool(pool.to_string()));
        }
        let mut drawable = Vec::new();
        for (idx, def) in self.defs.iter().enumerate() {
            let idx = idx as CardIdx;
            let allowed = def.pool == pool
                && !locked.contains(&idx)
                && !def.multiplayer_only
                && def.generated_in_combat
                && !matches!(def.rarity, Rarity::Basic | Rarity::Ancient | Rarity::Event);
            if allowed {
                let order = def
                    .pool_index
                    .ok_or_else(|| CardDbError::MissingPoolOrder(def.id.clone()))?;
                drawable.push((order, idx));
            }
        }
        drawable.sort_unstable();
        Ok(drawable.into_iter().map(|(_, idx)| idx).collect())
    }

    /// Stats of a card instance at its upgrade level.
    pub fn stats(&self, card: &CardInstance) -> &CardStats {
        self.def(card.def).stats(card.upgrade)
    }

    /// True if the instance has the keyword at its upgrade level.
    pub fn has(&self, card: &CardInstance, keyword: Keyword) -> bool {
        self.stats(card).keywords.contains(&keyword)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real_db() -> CardDb {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1/cards.json");
        CardDb::load(&path).expect("cards.json loads")
    }

    #[test]
    fn all_596_cards_of_v0_111_1_load() {
        let db = real_db();
        assert_eq!(db.game_version(), "v0.111.1");
        assert_eq!(db.len(), 596);
    }

    #[test]
    fn strike_costs_one_and_has_no_keywords() {
        let db = real_db();
        let strike = db.def(db.idx("STRIKE_IRONCLAD").unwrap());
        assert_eq!(strike.card_type, CardType::Attack);
        assert_eq!(strike.base.cost, Cost::Energy(1));
        assert!(strike.base.keywords.is_empty());
    }

    #[test]
    fn upgrade_can_change_cost_and_keywords() {
        let db = real_db();
        let abundance = db.def(db.idx("ABUNDANCE").unwrap());
        assert_eq!(abundance.stats(0).cost, Cost::Energy(1));
        assert_eq!(abundance.stats(1).cost, Cost::Energy(0));
        let aggression = db.def(db.idx("AGGRESSION").unwrap());
        assert!(!aggression.stats(0).keywords.contains(&Keyword::Innate));
        assert!(aggression.stats(1).keywords.contains(&Keyword::Innate));
    }

    #[test]
    fn x_cost_and_costless_cards_are_distinguished() {
        let db = real_db();
        assert_eq!(db.def(db.idx("CASCADE").unwrap()).base.cost, Cost::X);
        let burn = db.def(db.idx("BURN").unwrap());
        assert_eq!(burn.base.cost, Cost::None);
        assert!(burn.base.keywords.contains(&Keyword::Unplayable));
    }

    #[test]
    fn index_order_is_id_order() {
        let db = real_db();
        assert!(db.idx("ANGER").unwrap() < db.idx("BASH").unwrap());
        assert!(db.idx("BASH").unwrap() < db.idx("STRIKE_IRONCLAD").unwrap());
    }

    #[test]
    fn instances_sort_by_card_then_upgrade_then_uid() {
        let a0 = CardInstance {
            def: 1,
            upgrade: 0,
            uid: 9,
        };
        let a1 = CardInstance {
            def: 1,
            upgrade: 1,
            uid: 0,
        };
        let b0 = CardInstance {
            def: 2,
            upgrade: 0,
            uid: 0,
        };
        let mut v = vec![b0, a1, a0];
        v.sort();
        assert_eq!(v, vec![a0, a1, b0]);
    }

    #[test]
    fn unknown_card_id_is_an_error_naming_it() {
        let err = real_db().idx("NOT_A_CARD").unwrap_err();
        assert!(err.to_string().contains("NOT_A_CARD"));
    }

    #[test]
    fn unknown_keyword_and_type_are_errors_not_defaults() {
        let bad_keyword = card_json("Frobnicate", "Self", "Strike");
        let err = CardDb::from_json_str(&bad_keyword).unwrap_err();
        assert!(err.to_string().contains("Frobnicate"));
        let bad_type = card_json("Exhaust", "Self", "Strike").replace("Attack", "Spell");
        let err = CardDb::from_json_str(&bad_type).unwrap_err();
        assert!(err.to_string().contains("Spell"));
    }

    /// One-card `cards.json` text with the given keyword, target and tag.
    fn card_json(keyword: &str, target: &str, tag: &str) -> String {
        format!(
            r#"{{"game_version":"v9","cards":[{{"id":"X","type":"Attack","cost":{{"energy":1,"x":false}},"keywords":["{keyword}"],"target":"{target}","tags":["{tag}"],"pool":"P","rarity":"Common","multiplayer":"any","generated_in_combat":true,"upgrade_in_effect_code":false,"overrides":[],"vars":[],"upgrades":[]}}]}}"#
        )
    }

    #[test]
    fn unknown_target_and_tag_are_errors_not_defaults() {
        let err = CardDb::from_json_str(&card_json("Exhaust", "Everyone", "Strike")).unwrap_err();
        assert!(err.to_string().contains("Everyone"));
        let err = CardDb::from_json_str(&card_json("Exhaust", "Self", "Slap")).unwrap_err();
        assert!(err.to_string().contains("Slap"));
    }

    #[test]
    fn bash_vars_follow_the_upgrade() {
        let db = real_db();
        let bash = db.def(db.idx("BASH").unwrap());
        assert_eq!(bash.stats(0).vars["Damage"], 8.0);
        assert_eq!(bash.stats(0).vars["VulnerablePower"], 2.0);
        assert_eq!(bash.stats(1).vars["Damage"], 10.0);
        assert_eq!(bash.stats(1).vars["VulnerablePower"], 3.0);
    }

    #[test]
    fn target_tags_and_pool_are_read() {
        let db = real_db();
        let strike = db.def(db.idx("STRIKE_IRONCLAD").unwrap());
        assert_eq!(strike.target, TargetType::AnyEnemy);
        assert_eq!(strike.tags, vec![CardTag::Strike]);
        assert_eq!(strike.pool, "IRONCLAD_CARD_POOL");
        let boomerang = db.def(db.idx("SWORD_BOOMERANG").unwrap());
        assert_eq!(boomerang.target, TargetType::RandomEnemy);
        let whirlwind = db.def(db.idx("WHIRLWIND").unwrap());
        assert_eq!(whirlwind.target, TargetType::AllEnemies);
        let defend = db.def(db.idx("DEFEND_IRONCLAD").unwrap());
        assert_eq!(defend.target, TargetType::SelfOnly);
    }

    #[test]
    fn overridden_hooks_are_read() {
        let db = real_db();
        let drum = db.def(db.idx("DRUM_OF_BATTLE").unwrap());
        assert!(drum.overrides.iter().any(|o| o == "AfterCardExhausted"));
        let strike = db.def(db.idx("STRIKE_IRONCLAD").unwrap());
        assert_eq!(strike.overrides, vec!["OnPlay", "OnUpgrade"]);
    }

    #[test]
    fn fractional_vars_are_kept() {
        let db = real_db();
        let tank = db.def(db.idx("TANK").unwrap());
        assert_eq!(tank.stats(0).vars["DamageIncrease"], 1.5);
    }

    /// Names of a generation pool's cards.
    fn names(db: &CardDb, pool: &[CardIdx]) -> Vec<String> {
        pool.iter().map(|i| db.def(*i).id.clone()).collect()
    }

    #[test]
    fn generation_pool_follows_pool_order_not_id_order() {
        let db = real_db();
        let pool = names(&db, &db.generation_pool("IRONCLAD_CARD_POOL", &[]).unwrap());
        // The id BLOODLETTING sorts first, but the game lists the BloodWall class first.
        let at = |id: &str| pool.iter().position(|c| c == id).unwrap();
        assert!(at("BLOOD_WALL") < at("BLOODLETTING"));
        assert_eq!(pool[0], "AGGRESSION");
        assert_eq!(pool[1], "ANGER");
    }

    #[test]
    fn generation_pool_drops_basic_ancient_ungeneratable_and_multiplayer_only() {
        let db = real_db();
        let pool = db.generation_pool("IRONCLAD_CARD_POOL", &[]).unwrap();
        assert_eq!(pool.len(), 78);
        let pool = names(&db, &pool);
        for gone in [
            "STRIKE_IRONCLAD",
            "BASH",
            "BREAK",
            "CORRUPTION",
            "FEED",
            "NOT_YET",
            "OUTRAGE",
            "BLAZE",
            "MIDNIGHT",
            "TANK",
            "DEMONIC_SHIELD",
        ] {
            assert!(!pool.iter().any(|c| c == gone), "{gone} should be left out");
        }
        let attacks = pool
            .iter()
            .filter(|c| db.def(db.idx(c).unwrap()).card_type == CardType::Attack)
            .count();
        assert_eq!(attacks, 33);
    }

    #[test]
    fn locked_cards_are_left_out_of_the_generation_pool() {
        let db = real_db();
        let locked = [db.idx("INFERNO").unwrap(), db.idx("DOMINATE").unwrap()];
        let pool = names(
            &db,
            &db.generation_pool("IRONCLAD_CARD_POOL", &locked).unwrap(),
        );
        assert_eq!(pool.len(), 76);
        assert!(!pool.iter().any(|c| c == "INFERNO" || c == "DOMINATE"));
    }

    #[test]
    fn the_card_pool_of_each_character_comes_from_the_data() {
        let db = real_db();
        for (character, pool) in [
            ("IRONCLAD", "IRONCLAD_CARD_POOL"),
            ("SILENT", "SILENT_CARD_POOL"),
            ("DEFECT", "DEFECT_CARD_POOL"),
            ("REGENT", "REGENT_CARD_POOL"),
            ("NECROBINDER", "NECROBINDER_CARD_POOL"),
        ] {
            assert_eq!(db.character_pool(character).unwrap(), pool);
        }
        let err = db.character_pool("WATCHER").unwrap_err();
        assert!(matches!(err, CardDbError::UnknownCharacter(_)));
        assert!(err.to_string().contains("WATCHER"));
    }

    #[test]
    fn a_character_whose_cards_span_two_pools_is_an_error_not_a_guess() {
        let card = |id: &str, pool: &str| {
            format!(
                r#"{{"id":"{id}","type":"Attack","cost":{{"energy":1,"x":false}},"keywords":[],"target":"Self","tags":[],"pool":"{pool}","character":"silent","rarity":"Common","multiplayer":"any","generated_in_combat":true,"upgrade_in_effect_code":false,"overrides":[],"vars":[],"upgrades":[]}}"#
            )
        };
        let text = format!(
            r#"{{"game_version":"v9","cards":[{},{}]}}"#,
            card("A", "P"),
            card("B", "Q")
        );
        let db = CardDb::from_json_str(&text).unwrap();
        assert!(matches!(
            db.character_pool("SILENT"),
            Err(CardDbError::AmbiguousCharacterPool(_))
        ));
    }

    #[test]
    fn generation_pool_without_pool_order_is_an_error() {
        let old = card_json("Exhaust", "Self", "Strike");
        let db = CardDb::from_json_str(&old).unwrap();
        let err = db.generation_pool("P", &[]).unwrap_err();
        assert!(matches!(err, CardDbError::MissingPoolOrder(id) if id == "X"));
        assert!(matches!(
            db.generation_pool("NOPE", &[]),
            Err(CardDbError::UnknownPool(_))
        ));
    }

    #[test]
    fn unknown_rarity_and_multiplayer_are_errors_not_defaults() {
        let base = card_json("Exhaust", "Self", "Strike");
        let err = CardDb::from_json_str(&base.replace("\"Common\"", "\"Mythic\"")).unwrap_err();
        assert!(err.to_string().contains("Mythic"));
        let err = CardDb::from_json_str(&base.replace("\"any\"", "\"coop\"")).unwrap_err();
        assert!(err.to_string().contains("coop"));
    }
}
