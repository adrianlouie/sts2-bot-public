//! Monsters: what each one is (`data/<version>/monsters.json`) and how it picks its moves.
//!
//! Sits between the extracted data and `combat`, like `power` and `relic` do. A monster's HP,
//! numbers and intents come from the data by Ascension variant, so a patch that retunes a monster
//! needs no code change; its move graph (`MonsterModel.GenerateMoveStateMachine`) comes from the
//! data too. What the graph cannot hold is hand-written elsewhere: each move's effect and each
//! branch condition live in `sim/effects/monsters.toml` (step 4.4a), because the game keeps them in
//! C# lambdas. The graph is run by [`MoveMachine`], a port of `MonsterMoveStateMachine`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::power::HookStatus;

mod effect;
mod machine;

pub use effect::{
    AloneNode, Amount, CardDest, Flags, LambdaWeight, MonsterCond, MonsterEffectDb,
    MonsterEffectError, MonsterOp, MonsterProgram, MonsterStatus, PowerTarget, ProgramEnv,
    StartRow, WeightCond,
};
pub use machine::{MoveEnv, MoveError, MoveMachine, NoEnv, REVIVE, STUNNED};

/// Why `monsters.json` could not be used.
#[derive(Debug)]
pub enum MonsterDbError {
    /// The file could not be read.
    Io(String),
    /// The JSON is not the expected shape.
    Parse(String),
    /// One monster's data cannot be trusted: an unknown kind (a patch added one), a state the graph
    /// points at that does not exist, or HP the game itself would refuse. Naming the monster is
    /// the point: the sim never guesses.
    Invalid {
        /// The monster id.
        monster: String,
        /// What is wrong with it.
        reason: String,
    },
    /// A monster id the data does not have.
    UnknownMonster(String),
}

impl fmt::Display for MonsterDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MonsterDbError::Io(e) => write!(f, "cannot read monster data: {e}"),
            MonsterDbError::Parse(e) => write!(f, "cannot parse monster data: {e}"),
            MonsterDbError::Invalid { monster, reason } => {
                write!(f, "monster {monster} is invalid: {reason}")
            }
            MonsterDbError::UnknownMonster(id) => write!(f, "unknown monster id {id:?}"),
        }
    }
}

impl std::error::Error for MonsterDbError {}

/// What an intent shows the player (`IntentType`, the `type` of a `MonsterMoves.Intents` class).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentKind {
    /// Single or multi attack.
    Attack,
    /// The monster buffs itself or an ally.
    Buff,
    /// A debuff on the player.
    Debuff,
    /// A strong debuff on the player.
    DebuffStrong,
    /// The monster gains block.
    Defend,
    /// Adds status cards to the player's piles.
    StatusCard,
    /// Summons a monster.
    Summon,
    /// The monster is stunned.
    Stun,
    /// The monster heals.
    Heal,
    /// The monster sleeps.
    Sleep,
    /// A debuff that acts on cards.
    CardDebuff,
    /// A finishing blow.
    DeathBlow,
    /// The monster leaves the fight.
    Escape,
    /// The intent is hidden from the player.
    Hidden,
}

impl IntentKind {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "Attack" => Self::Attack,
            "Buff" => Self::Buff,
            "Debuff" => Self::Debuff,
            "DebuffStrong" => Self::DebuffStrong,
            "Defend" => Self::Defend,
            "StatusCard" => Self::StatusCard,
            "Summon" => Self::Summon,
            "Stun" => Self::Stun,
            "Heal" => Self::Heal,
            "Sleep" => Self::Sleep,
            "CardDebuff" => Self::CardDebuff,
            "DeathBlow" => Self::DeathBlow,
            "Escape" => Self::Escape,
            "Hidden" => Self::Hidden,
            _ => return None,
        })
    }
}

/// What an enemy's next move shows the player (`AbstractIntent`), as `Combat::intents` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intent {
    /// What the intent shows.
    pub kind: IntentKind,
    /// An attack's damage per hit as the game displays it, through Strength, Weak and Vulnerable;
    /// `None` for any other intent, and for an attack whose number the data could not evaluate.
    pub damage: Option<u32>,
    /// How many hits an attack makes; 0 for any other intent.
    pub hits: u32,
}

/// One intent of a move, as the data records it for an Ascension variant. An attack's `damage` is
/// the base number before Strength, Weak and Vulnerable (`Combat::intents` applies those).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentDef {
    /// What the intent shows.
    pub kind: IntentKind,
    /// The base damage of one hit, for an attack whose number the data could evaluate.
    pub damage: Option<u32>,
    /// How many hits, for a multi attack.
    pub repeats: Option<u32>,
    /// How many status cards, for a status intent.
    pub card_count: Option<u32>,
    /// Members the damage reads from the fight (`THE_FORGOTTEN`'s Dread): the number is state, so
    /// the data does not hold it and the sim does not guess.
    pub computed: Vec<String>,
}

/// How often a random branch may pick the same move in a row (`MoveRepeatType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    /// Never twice in a row.
    CannotRepeat,
    /// At most this many times in a row (`CanRepeatXTimes`, with `maxTimes`).
    CanRepeatXTimes(u32),
    /// No limit.
    CanRepeatForever,
    /// Once per fight.
    UseOnlyOnce,
}

/// One weighted branch of a random node (`RandomBranchState.StateWeight`).
#[derive(Debug, Clone, PartialEq)]
pub struct RandomBranch {
    /// The state this branch leads to.
    pub to: String,
    /// The weight, a float as in the game. `None` when it is a lambda (`TWO_TAILED_RAT`), which
    /// the sim must be given.
    pub weight: Option<f32>,
    /// The repeat rule.
    pub repeat: Repeat,
    /// The branch cannot be picked again until this many moves have passed (`cooldown`).
    pub cooldown: u32,
}

/// One state of a monster's move graph (`MonsterMoveStateMachine.MonsterState`).
#[derive(Debug, Clone, PartialEq)]
pub enum StateDef {
    /// A move the monster performs (`MoveState`).
    Move {
        /// The state after this one, if the game names one.
        follow_up: Option<String>,
        /// The monster cannot leave this move until it has performed it (`CanTransitionAway`).
        must_perform_once: bool,
        /// The name of the game's method that performs it, for citing and error messages.
        effect_method: String,
    },
    /// A weighted random pick (`RandomBranchState`).
    Random {
        /// The branches in the game's order.
        branches: Vec<RandomBranch>,
    },
    /// The first branch whose condition holds (`ConditionalBranchState`). The conditions are C#
    /// lambdas, so `sim/effects/monsters.toml` holds them by index.
    Conditional {
        /// The target of each branch, in the game's order.
        branches: Vec<String>,
    },
}

impl StateDef {
    /// True for a move, the only kind that is performed and shown as an intent.
    pub fn is_move(&self) -> bool {
        matches!(self, StateDef::Move { .. })
    }

    /// True for the states the game records in `StateLog` (`ShouldAppearInLogs`): moves only.
    pub fn is_logged(&self) -> bool {
        self.is_move()
    }
}

/// A monster's move graph.
#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    /// The state the machine starts in.
    pub initial: String,
    /// Every state by id.
    pub states: BTreeMap<String, StateDef>,
}

/// A monster's numbers from one Ascension up (`AscensionHelper.GetValueIfAscension`).
#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    /// The first Ascension this variant applies at.
    pub min_ascension: u8,
    /// Lowest starting HP (`MinInitialHp`).
    pub hp_min: u32,
    /// Highest starting HP (`MaxInitialHp`).
    pub hp_max: u32,
    /// The class's own numeric properties by name, e.g. `ButtDamage` (`monsters.json` `numbers`).
    pub numbers: BTreeMap<String, f64>,
    /// The intents of each move by move id.
    pub intents: BTreeMap<String, Vec<IntentDef>>,
}

/// The hooks of a monster's class that the sim handles, by hook name, with the reason for each
/// that needs no code (`AfterAddedToRoom` that only starts a sound, ...).
///
/// The other half of [`MonsterDef::overrides`]: `tests/monster_coverage.rs` fails when a monster's
/// data lists a hook this table lacks, so a patch cannot give a monster behaviour unnoticed. A
/// monster with no entry has no hooks the sim handles. `AfterAddedToRoom` is `Modelled` exactly
/// when the monster's `monsters.toml` entry has a `setup` program (the coverage test checks it).
pub fn monster_hook_coverage(id: &str) -> &'static [(&'static str, HookStatus)] {
    use HookStatus::{Modelled, NoEffect};
    match id {
        "INKLET" => &[
            ("AfterAddedToRoom", Modelled),
            (
                "HurtAnimationTrackOffsetForDoom",
                NoEffect("an animation offset"),
            ),
        ],
        "CUBEX_CONSTRUCT" => &[
            ("AfterAddedToRoom", Modelled),
            (
                "BeforeRemovedFromRoom",
                NoEffect("stops a sound loop and unsubscribes the sound's HP handler"),
            ),
        ],
        "CORPSE_SLUG" | "FOSSIL_STALKER" | "PUNCH_CONSTRUCT" | "SEWER_CLAM" | "EYE_WITH_TEETH"
        | "GAS_BOMB" => &[("AfterAddedToRoom", Modelled)],
        "CHOMPER" | "EXOSKELETON" | "LOUSE_PROGENITOR" | "PARAFRIGHT" => {
            &[("AfterAddedToRoom", Modelled)]
        }
        "BOWLBUG_EGG" => &[("AfterAddedToRoom", NoEffect("only picks the egg's skin"))],
        "SEAPUNK" | "TWO_TAILED_RAT" => &[("AfterAddedToRoom", NoEffect("only calls the base"))],
        "GREMLIN_MERC"
        | "BYGONE_EFFIGY"
        | "BYRDONIS"
        | "PHANTASMAL_GARDENER"
        | "PHROG_PARASITE"
        | "SKULKING_COLONY"
        | "TERROR_EEL" => &[("AfterAddedToRoom", Modelled)],
        "KIN_FOLLOWER" => &[("AfterAddedToRoom", Modelled)],
        "VANTOM" => &[
            ("AfterAddedToRoom", Modelled),
            ("AfterDeath", NoEffect("updates the music")),
        ],
        "KIN_PRIEST" => &[(
            "AfterDeath",
            NoEffect("updates the music and talks (`AllFollowerDeathResponse` only plays a line)"),
        )],
        "SOUL_FYSH" => &[
            ("AfterDeath", NoEffect("updates the music")),
            (
                "AfterCardChangedPilesLate",
                NoEffect("sets a music parameter while a Beckon is in the hand"),
            ),
        ],
        "LAGAVULIN_MATRIARCH" => &[
            ("AfterAddedToRoom", Modelled),
            (
                "AfterDamageReceived",
                NoEffect("opens the eyes once at half HP: an animation"),
            ),
            ("AfterDeath", NoEffect("closes the eyes: an animation")),
        ],
        "WATERFALL_GIANT" => &[
            ("AfterAddedToRoom", Modelled),
            ("AfterDeath", NoEffect("updates the music")),
            ("BeforeRemovedFromRoom", NoEffect("stops a sound loop")),
        ],
        "SNAPPING_JAXFRUIT" => &[
            ("AfterAddedToRoom", NoEffect("starts a sound loop")),
            ("BeforeRemovedFromRoom", NoEffect("stops the sound loop")),
        ],
        _ => &[],
    }
}

/// What `monsters.json` says about one monster.
#[derive(Debug, Clone, PartialEq)]
pub struct MonsterDef {
    /// The id, e.g. `NIBBIT`.
    pub id: String,
    /// The hooks the monster's class overrides (`AfterAddedToRoom`, `AfterDeath`, ...). The
    /// coverage test compares them with `monster_hook_coverage` (step 4.4a).
    pub overrides: Vec<String>,
    /// The move graph.
    pub graph: Graph,
    /// Ascension variants, the first at Ascension 0, in ascending order.
    pub variants: Vec<Variant>,
}

impl MonsterDef {
    /// The variant that applies at this Ascension: the last one that starts at or below it.
    pub fn variant(&self, ascension: u8) -> &Variant {
        self.variants
            .iter()
            .rev()
            .find(|v| v.min_ascension <= ascension)
            .unwrap_or(&self.variants[0])
    }

    /// A state of the graph.
    pub fn state(&self, id: &str) -> Option<&StateDef> {
        self.graph.states.get(id)
    }
}

#[derive(Deserialize)]
struct RawFile {
    game_version: String,
    monsters: Vec<RawMonster>,
}

#[derive(Deserialize)]
struct RawMonster {
    id: String,
    overrides: Vec<String>,
    graph: RawGraph,
    variants: Vec<RawVariant>,
}

#[derive(Deserialize)]
struct RawGraph {
    initial: String,
    states: Vec<RawState>,
}

#[derive(Deserialize)]
struct RawState {
    id: String,
    kind: String,
    follow_up: Option<String>,
    #[serde(default)]
    must_perform_once: bool,
    effect: Option<RawEffect>,
    #[serde(default)]
    branches: Vec<RawBranch>,
}

#[derive(Deserialize)]
struct RawEffect {
    method: String,
}

#[derive(Deserialize)]
struct RawBranch {
    to: String,
    weight: Option<f64>,
    weight_lambda: Option<Value>,
    repeat: Option<String>,
    max_times: Option<u32>,
    cooldown: Option<u32>,
}

#[derive(Deserialize)]
struct RawVariant {
    min_ascension: u8,
    hp: RawHp,
    numbers: BTreeMap<String, f64>,
    intents: BTreeMap<String, Vec<RawIntent>>,
}

#[derive(Deserialize)]
struct RawHp {
    min: u32,
    max: u32,
}

#[derive(Deserialize)]
struct RawIntent {
    #[serde(rename = "type")]
    kind: String,
    damage: Option<u32>,
    repeats: Option<u32>,
    card_count: Option<u32>,
    computed: Vec<String>,
}

/// Every monster of one game version, by id.
#[derive(Debug, Clone, Default)]
pub struct MonsterDb {
    version: String,
    defs: BTreeMap<String, MonsterDef>,
}

impl MonsterDb {
    /// Reads `data/<version>/monsters.json` from a file.
    pub fn load(path: &Path) -> Result<Self, MonsterDbError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| MonsterDbError::Io(format!("{}: {e}", path.display())))?;
        Self::from_json_str(&text)
    }

    /// Parses the text of `monsters.json`. Anything the sim does not understand (an intent type,
    /// a repeat rule, a state kind that a patch added; a graph that points at a missing state;
    /// variants that do not start at Ascension 0; HP whose minimum is above its maximum, which the
    /// game refuses in `Creature`'s constructor) is an error naming the monster.
    pub fn from_json_str(text: &str) -> Result<Self, MonsterDbError> {
        let raw: RawFile =
            serde_json::from_str(text).map_err(|e| MonsterDbError::Parse(e.to_string()))?;
        let mut db = MonsterDb {
            version: raw.game_version,
            defs: BTreeMap::new(),
        };
        for m in raw.monsters {
            let def = convert(m)?;
            db.defs.insert(def.id.clone(), def);
        }
        Ok(db)
    }

    /// The game version the data was extracted from.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The definition of a monster.
    pub fn get(&self, id: &str) -> Result<&MonsterDef, MonsterDbError> {
        self.defs
            .get(id)
            .ok_or_else(|| MonsterDbError::UnknownMonster(id.to_string()))
    }

    /// Every monster, by id.
    pub fn iter(&self) -> impl Iterator<Item = &MonsterDef> {
        self.defs.values()
    }
}

fn invalid(monster: &str, reason: impl Into<String>) -> MonsterDbError {
    MonsterDbError::Invalid {
        monster: monster.to_string(),
        reason: reason.into(),
    }
}

fn convert(m: RawMonster) -> Result<MonsterDef, MonsterDbError> {
    let id = m.id.clone();
    let mut states = BTreeMap::new();
    for s in m.graph.states {
        let def = match s.kind.as_str() {
            "move" => StateDef::Move {
                follow_up: s.follow_up,
                must_perform_once: s.must_perform_once,
                effect_method: s.effect.map(|e| e.method).unwrap_or_default(),
            },
            "random" => {
                let mut branches = Vec::new();
                for b in s.branches {
                    let repeat = match (b.repeat.as_deref(), b.max_times) {
                        (Some("CannotRepeat"), _) => Repeat::CannotRepeat,
                        (Some("CanRepeatXTimes"), Some(n)) => Repeat::CanRepeatXTimes(n),
                        (Some("CanRepeatXTimes"), None) => {
                            return Err(invalid(&id, "CanRepeatXTimes without a maximum"));
                        }
                        (Some("CanRepeatForever"), _) => Repeat::CanRepeatForever,
                        (Some("UseOnlyOnce"), _) => Repeat::UseOnlyOnce,
                        (other, _) => {
                            return Err(invalid(&id, format!("unknown repeat rule {other:?}")));
                        }
                    };
                    let weight = match (b.weight, &b.weight_lambda) {
                        (Some(w), None) => Some(w as f32),
                        (None, Some(_)) => None,
                        _ => {
                            return Err(invalid(
                                &id,
                                format!(
                                    "branch to {} has neither or both of weight and lambda",
                                    b.to
                                ),
                            ));
                        }
                    };
                    branches.push(RandomBranch {
                        to: b.to,
                        weight,
                        repeat,
                        cooldown: b.cooldown.unwrap_or(0),
                    });
                }
                StateDef::Random { branches }
            }
            "conditional" => StateDef::Conditional {
                branches: s.branches.into_iter().map(|b| b.to).collect(),
            },
            other => {
                return Err(invalid(
                    &id,
                    format!("state {} has unknown kind {other:?}", s.id),
                ));
            }
        };
        states.insert(s.id, def);
    }
    if !states.contains_key(&m.graph.initial) {
        return Err(invalid(
            &id,
            format!("initial state {} is missing", m.graph.initial),
        ));
    }
    for (sid, state) in &states {
        let targets: Vec<&str> = match state {
            StateDef::Move { follow_up, .. } => follow_up.iter().map(String::as_str).collect(),
            StateDef::Random { branches } => branches.iter().map(|b| b.to.as_str()).collect(),
            StateDef::Conditional { branches } => branches.iter().map(String::as_str).collect(),
        };
        for t in targets {
            if !states.contains_key(t) {
                return Err(invalid(
                    &id,
                    format!("state {sid} leads to missing state {t}"),
                ));
            }
        }
    }
    let mut variants = Vec::new();
    for v in m.variants {
        if v.hp.min > v.hp.max {
            return Err(invalid(
                &id,
                format!("min HP {} is above max {}", v.hp.min, v.hp.max),
            ));
        }
        let mut intents = BTreeMap::new();
        for (move_id, list) in v.intents {
            let mut out = Vec::new();
            for i in list {
                let kind = IntentKind::parse(&i.kind)
                    .ok_or_else(|| invalid(&id, format!("unknown intent type {:?}", i.kind)))?;
                out.push(IntentDef {
                    kind,
                    damage: i.damage,
                    repeats: i.repeats,
                    card_count: i.card_count,
                    computed: i.computed,
                });
            }
            intents.insert(move_id, out);
        }
        variants.push(Variant {
            min_ascension: v.min_ascension,
            hp_min: v.hp.min,
            hp_max: v.hp.max,
            numbers: v.numbers,
            intents,
        });
    }
    if variants.first().map(|v| v.min_ascension) != Some(0)
        || variants
            .windows(2)
            .any(|w| w[0].min_ascension >= w[1].min_ascension)
    {
        return Err(invalid(
            &id,
            "variants must start at Ascension 0 and ascend",
        ));
    }
    Ok(MonsterDef {
        id: m.id,
        overrides: m.overrides,
        graph: Graph {
            initial: m.graph.initial,
            states,
        },
        variants,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real() -> MonsterDb {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1/monsters.json");
        MonsterDb::load(&path).unwrap()
    }

    #[test]
    fn every_monster_of_the_game_loads() {
        let db = real();
        assert_eq!(db.version(), "v0.111.1");
        assert_eq!(db.iter().count(), 119);
    }

    #[test]
    fn nibbit_hp_and_numbers_come_from_the_ascension_variant() {
        let db = real();
        let nibbit = db.get("NIBBIT").unwrap();
        // Ascension 8 (Tough Enemies) raises HP from 42-46 to 44-48 and the Slice's block from 5
        // to 6; Ascension 9 (Deadly Enemies) raises the damage (Butt 12 to 13, Slice 6 to 7) and
        // the Hiss's Strength (2 to 3).
        let base = nibbit.variant(0);
        assert_eq!((base.hp_min, base.hp_max), (42, 46));
        assert_eq!(
            (base.numbers["ButtDamage"], base.numbers["SliceBlock"]),
            (12.0, 5.0)
        );
        assert_eq!(nibbit.variant(7).hp_min, 42);
        let tough = nibbit.variant(8);
        assert_eq!((tough.hp_min, tough.hp_max), (44, 48));
        assert_eq!(
            (tough.numbers["ButtDamage"], tough.numbers["SliceBlock"]),
            (12.0, 6.0)
        );
        let deadly = nibbit.variant(10);
        assert_eq!(deadly.min_ascension, 9);
        assert_eq!(
            (
                deadly.numbers["ButtDamage"],
                deadly.numbers["HissStrengthGain"]
            ),
            (13.0, 3.0)
        );
    }

    #[test]
    fn nibbits_move_graph_starts_on_a_conditional_and_cycles_butt_slice_hiss() {
        let db = real();
        let nibbit = db.get("NIBBIT").unwrap();
        assert_eq!(nibbit.graph.initial, "INIT_MOVE");
        assert!(matches!(
            nibbit.state("INIT_MOVE"),
            Some(StateDef::Conditional { branches }) if branches == &["HISS_MOVE", "SLICE_MOVE"]
        ));
        let follow = |id: &str| match nibbit.state(id) {
            Some(StateDef::Move { follow_up, .. }) => follow_up.clone().unwrap(),
            other => panic!("{id} is not a move: {other:?}"),
        };
        assert_eq!(follow("BUTT_MOVE"), "SLICE_MOVE");
        assert_eq!(follow("SLICE_MOVE"), "HISS_MOVE");
        assert_eq!(follow("HISS_MOVE"), "BUTT_MOVE");
    }

    #[test]
    fn nibbit_slice_shows_an_attack_and_a_defend_intent() {
        let db = real();
        let slice = &db.get("NIBBIT").unwrap().variant(0).intents["SLICE_MOVE"];
        assert_eq!(slice.len(), 2);
        assert_eq!(
            (slice[0].kind, slice[0].damage),
            (IntentKind::Attack, Some(6))
        );
        assert_eq!(slice[1].kind, IntentKind::Defend);
    }

    #[test]
    fn mawler_random_node_keeps_its_repeat_rules() {
        let db = real();
        let Some(StateDef::Random { branches }) = db.get("MAWLER").unwrap().state("RAND") else {
            panic!("RAND is a random node");
        };
        let rules: Vec<(&str, Repeat)> =
            branches.iter().map(|b| (b.to.as_str(), b.repeat)).collect();
        assert_eq!(
            rules,
            [
                ("RIP_AND_TEAR_MOVE", Repeat::CannotRepeat),
                ("ROAR_MOVE", Repeat::UseOnlyOnce),
                ("CLAW_MOVE", Repeat::CannotRepeat),
            ]
        );
    }

    #[test]
    fn two_tailed_rat_has_lambda_weights_the_sim_must_supply() {
        let db = real();
        let lambdas = db
            .get("TWO_TAILED_RAT")
            .unwrap()
            .graph
            .states
            .values()
            .filter_map(|s| match s {
                StateDef::Random { branches } => Some(branches),
                _ => None,
            })
            .flatten()
            .filter(|b| b.weight.is_none())
            .count();
        assert_eq!(lambdas, 4);
    }

    #[test]
    fn an_unknown_monster_is_an_error_naming_it() {
        let err = real().get("NOT_A_MONSTER").unwrap_err();
        assert!(err.to_string().contains("NOT_A_MONSTER"));
    }

    /// One monster as `monsters.json` writes it, with the pieces a test breaks one at a time.
    fn synthetic(
        initial: &str,
        follow_up: &str,
        hp: (u32, u32),
        intent: &str,
        variants: &str,
    ) -> String {
        format!(
            r#"{{"game_version":"v0.0.0","monsters":[{{"id":"TEST","overrides":[],
            "graph":{{"initial":"{initial}","states":[{{"id":"A_MOVE","kind":"move",
              "follow_up":"{follow_up}","must_perform_once":false,"effect":{{"method":"A"}}}}]}},
            "variants":[{{"min_ascension":{variants},"hp":{{"min":{},"max":{}}},"numbers":{{}},
              "intents":{{"A_MOVE":[{{"type":"{intent}","damage":null,"repeats":null,
              "card_count":null,"computed":[]}}]}}}}]}}]}}"#,
            hp.0, hp.1
        )
    }

    #[test]
    fn a_well_formed_synthetic_monster_loads() {
        let text = synthetic("A_MOVE", "A_MOVE", (5, 6), "Buff", "0");
        assert!(MonsterDb::from_json_str(&text).is_ok());
    }

    #[test]
    fn a_new_intent_type_is_an_error_not_a_default() {
        let text = synthetic("A_MOVE", "A_MOVE", (5, 6), "Teleport", "0");
        let err = MonsterDb::from_json_str(&text).unwrap_err().to_string();
        assert!(err.contains("TEST") && err.contains("Teleport"), "{err}");
    }

    #[test]
    fn a_graph_that_points_at_a_missing_state_is_an_error() {
        let text = synthetic("A_MOVE", "GONE_MOVE", (5, 6), "Buff", "0");
        let err = MonsterDb::from_json_str(&text).unwrap_err().to_string();
        assert!(err.contains("GONE_MOVE"), "{err}");
        let text = synthetic("NOWHERE", "A_MOVE", (5, 6), "Buff", "0");
        assert!(MonsterDb::from_json_str(&text).is_err());
    }

    #[test]
    fn min_hp_above_max_hp_is_an_error_as_in_the_games_constructor() {
        let text = synthetic("A_MOVE", "A_MOVE", (7, 6), "Buff", "0");
        assert!(MonsterDb::from_json_str(&text).is_err());
    }

    #[test]
    fn variants_that_do_not_start_at_ascension_zero_are_an_error() {
        let text = synthetic("A_MOVE", "A_MOVE", (5, 6), "Buff", "3");
        assert!(MonsterDb::from_json_str(&text).is_err());
    }
}
