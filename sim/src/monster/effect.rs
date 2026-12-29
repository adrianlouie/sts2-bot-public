//! What a monster's moves do and what its graph's conditions mean, as data.
//!
//! Sits beside `effect` (the card DSL) and under `combat`. The game keeps a move's effect and a
//! branch's test in C# lambdas, which `monsters.json` can only describe, so each monster's shape is
//! hand-written in `sim/effects/monsters.toml`, read from the decompiled class, while every number
//! stays in the extracted variants: an op names the number it reads (`damage = "SwingDamage"`) or
//! gives a literal where the game's code does (Brute's Roar gives 3 Strength). Both vocabularies
//! are closed: a monster that needs another op or condition stays unimplemented until one is
//! added, so the sim never guesses a rule.
//!
//! A monster entry has either `moves` or `unimplemented = "<reason>"`. The loader checks it
//! against the monster, card and power data and refuses anything it cannot match.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;

use super::{MonsterDb, MonsterDef, MoveEnv, StateDef, Variant};
use crate::card::CardDb;
use crate::power::PowerDb;

/// A number in a move: a literal, or one of the monster's own numbers by name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Amount {
    /// A literal the game's code contains (`PowerCmd.Apply<StrengthPower>(.., 3m, ..)`).
    Literal(i32),
    /// A key of the variant's `numbers`, e.g. `SwingDamage`.
    Number(String),
    /// A key of the variant's `numbers`, negated (`-SpikenAmount`): `{ negated = "SpikenAmount" }`.
    Negated {
        /// The key.
        negated: String,
    },
    /// A property the encounter set on the monster (`CorpseSlug.StarterMoveIdx`,
    /// `PunchConstruct.StartingHpReduction`), by the name `flags` declares: `{ flag = "..." }`.
    Flag {
        /// The flag's name.
        flag: String,
    },
    /// A value the class picks with `AscensionHelper.GetValueIfAscension(level, then, otherwise)`
    /// inline, which the extracted `numbers` do not hold (`SewerClam.AfterAddedToRoom`'s Plating):
    /// `{ from_ascension = 8, then = 9, otherwise = 8 }`. `from_ascension` is 8 for
    /// `ToughEnemies` or 9 for `DeadlyEnemies`.
    IfAscension {
        /// The first Ascension at which `then` applies.
        from_ascension: u8,
        /// The value from that Ascension on.
        then: i32,
        /// The value below it.
        otherwise: i32,
    },
}

/// The encounter's properties of one monster, by the names its `flags` declare.
pub type Flags = BTreeMap<String, i32>;

impl Amount {
    /// The value at one Ascension variant, for a monster the encounter gave these flags. The
    /// loader has checked that a named number exists in every variant and is whole, and that a
    /// flag is declared; a flag the encounter left unset is 0, as a C# property's default is.
    pub fn resolve(&self, variant: &Variant, ascension: u8, flags: &Flags) -> i32 {
        match self {
            Amount::Literal(n) => *n,
            Amount::Number(name) => variant.numbers[name] as i32,
            Amount::Negated { negated } => -(variant.numbers[negated] as i32),
            Amount::Flag { flag } => flags.get(flag).copied().unwrap_or(0),
            Amount::IfAscension {
                from_ascension,
                then,
                otherwise,
            } => {
                if ascension >= *from_ascension {
                    *then
                } else {
                    *otherwise
                }
            }
        }
    }
}

/// Whom a power lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerTarget {
    /// The monster itself (`base.Creature`); `self` in the file.
    #[serde(rename = "self")]
    SelfCreature,
    /// The player (`targets`).
    Player,
    /// Every creature on the monster's side, itself included (`CombatState.GetTeammatesOf`, which
    /// is `GetCreaturesOnSide`: `Enemies`). A dead one takes nothing (The Obscura's Wail).
    Teammates,
}

/// Where made cards go (`PileType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardDest {
    /// `PileType.Discard`.
    Discard,
    /// `PileType.Draw` at `CardPilePosition.Random`: the place is `NextInt(count + 1)` on the
    /// `shuffle` stream (Soul Fysh's Beckon).
    Draw,
    /// `PileType.Hand`; a card that does not fit in a full hand goes to the discard pile
    /// (`CardPileCmd.Add`), as Myte's Toxic does.
    Hand,
}

/// One step of a monster's move.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum MonsterOp {
    /// `DamageCmd.Attack(damage).WithHitCount(hits).FromMonster(this)`: powered `Move` damage to
    /// the player, `hits` times.
    Attack {
        /// Damage per hit.
        damage: Amount,
        /// Number of hits; 1 when absent.
        #[serde(default)]
        hits: Option<Amount>,
    },
    /// `CreatureCmd.GainBlock(Creature, amount, ValueProp.Move, null)`.
    Block {
        /// Block gained.
        amount: Amount,
    },
    /// `PowerCmd.Apply<T>(ctx, target, amount, Creature, null)`; the amount can be negative
    /// (Toadpole's Spike Spit takes away Thorns, Shrinker Beetle applies -1 Shrink).
    ApplyPower {
        /// The power id, e.g. `STRENGTH_POWER`.
        power: String,
        /// Stacks to add.
        amount: Amount,
        /// Who gets it.
        to: PowerTarget,
    },
    /// `CardPileCmd.AddToCombatAndPreview<T>(targets, pile, count, null)`: new cards for the
    /// player (Slimed, Dazed).
    AddCards {
        /// The card id, e.g. `SLIMED`.
        card: String,
        /// How many.
        count: Amount,
        /// The pile they go to.
        pile: CardDest,
    },
    /// `Creature.SetCurrentHpInternal(Math.Max(1, CurrentHp - amount))`: a start-of-fight HP cut
    /// that runs no hook (Punch Construct's `StartingHpReduction`). Only a `setup` may use it.
    LowerHp {
        /// HP taken off the current HP; the monster keeps at least 1.
        amount: Amount,
    },
    /// `CreatureCmd.Add<T>(state, slot)`: a new monster joins the fight on the enemy side. A move
    /// may summon; a setup may not.
    Summon {
        /// The monster id; it needs a program of its own.
        monster: String,
        /// The slot it stands in: a name the encounter gives (Fogmog's `"illusion"`), or `"next"`
        /// for `EncounterModel.GetNextSlot`, the first free one, or `"last"` for the last free one
        /// (`TwoTailedRat.CallForBackup`, `Slots.LastOrDefault`). With no free slot, nothing is
        /// added (Living Fog's Bloat skips it).
        slot: String,
        /// How many, one after the other (`LivingFog.BloatAmount`); 1 when absent.
        #[serde(default)]
        count: Option<Amount>,
    },
    /// `CreatureCmd.Kill(base.Creature)`: the monster dies by its own move (Gas Bomb's explosion),
    /// through the whole death, so every `AfterDeath` listener hears it. A move may; a setup may
    /// not.
    KillSelf,
    /// `CreatureCmd.Escape(base.Creature)`: the monster leaves the fight alive (Fat Gremlin's
    /// `FLEE_MOVE`). It drops its powers silently and runs no death hook. Only a move may.
    Escape,
    /// `ThieveryPower.Steal` for each Thievery the monster holds: while the player lives and has
    /// gold, `min(Amount, gold)` leaves the player's gold (`PlayerCmd.LoseGold`, `Stolen`) and is
    /// added to the power's stolen total. The monster needs a Thievery (its setup applies it). Only
    /// a move may.
    Steal,
    /// A change to one of the monster's own counters: `TurnsUntilSummonable--` in the Two-Tailed
    /// Rat's attacks. The flag must be declared in `flags`. Only a move may; a setup may not.
    AddFlag {
        /// The declared flag.
        flag: String,
        /// Added to it; negative to take away.
        amount: Amount,
    },
    /// `CreatureCmd.Heal(base.Creature, amount)`: the monster regains HP, never past its max HP and
    /// not at all once the fight is ending (Waterfall Giant's Siphon).
    Heal {
        /// HP regained.
        amount: Amount,
    },
    /// A write to one of the monster's own properties: `CurrentPressureGunDamage =
    /// BasePressureGunDamage` in Waterfall Giant's `AfterAddedToRoom`. The flag must be declared in
    /// `flags`. A move or a setup may.
    SetFlag {
        /// The declared flag.
        flag: String,
        /// The value it takes.
        amount: Amount,
    },
    /// `Creature.GetPowerAmount<T>()` stored in a property, then `PowerCmd.Remove<T>` (Waterfall
    /// Giant's `AboutToBlowMove`): the flag becomes the power's stacks, 0 when it has none, and the
    /// power goes. The flag must be declared. Only a move may.
    SpendPowerIntoFlag {
        /// The power id.
        power: String,
        /// The declared flag that takes its stacks.
        flag: String,
    },
    /// `TwoTailedRat.CallForBackup`'s last step: every monster of this id in the room gets the
    /// largest value of `flag` among them plus one, so the count is shared. The flag must be
    /// declared. Only a move may; a setup may not.
    RaiseSharedFlag {
        /// The declared flag.
        flag: String,
    },
}

/// One row of a monster's `start` table: when the encounter set `flag` to `value`, the monster's
/// machine starts on `state` instead of the data's initial state (`Inklet._middleInklet`,
/// `CorpseSlug.StarterMoveIdx % 3`, `PunchConstruct.StartsWithFastPunch`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartRow {
    /// The flag it reads.
    pub flag: String,
    /// The value that selects this row.
    pub value: i32,
    /// The state the machine starts on.
    pub state: String,
}

/// The test of one conditional branch, as `ConditionalBranchState` runs it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonsterCond {
    /// `Monster.IsFront`: the encounter put this monster in the front slot.
    Front,
    /// `!Monster.IsFront`.
    NotFront,
    /// `Monster.IsAlone`: the encounter fields it by itself (`NibbitsWeak`).
    Alone,
    /// No lambda: the branch is always true.
    Always,
    /// `Creature.SlotName == "<name>"`: the encounter put this monster in that slot
    /// (`PhantasmalGardener` and `Wriggler` pick their first move by it). In the toml it is
    /// `{ slot = "first" }`.
    Slot(String),
    /// `Creature.HasPower<T>()` on the monster: Lagavulin Matriarch's `SLEEP_BRANCH` reads
    /// `HasPower<AsleepPower>`. In the toml it is `{ has_power = "ASLEEP_POWER" }`.
    HasPower(String),
    /// `!Creature.HasPower<T>()`: `{ lacks_power = "ASLEEP_POWER" }`.
    LacksPower(String),
}

impl MonsterCond {
    /// Whether the test holds for a monster the encounter set up with these flags, standing in
    /// `slot_name` (`None` when the encounter names no slots).
    pub fn holds(&self, front: bool, alone: bool, slot_name: Option<&str>) -> bool {
        self.holds_with(front, alone, slot_name, &[])
    }

    /// [`MonsterCond::holds`] for a monster that holds the powers `powers` (ids) right now.
    pub fn holds_with(
        &self,
        front: bool,
        alone: bool,
        slot_name: Option<&str>,
        powers: &[String],
    ) -> bool {
        match self {
            MonsterCond::HasPower(p) => powers.contains(p),
            MonsterCond::LacksPower(p) => !powers.contains(p),
            MonsterCond::Front => front,
            MonsterCond::NotFront => !front,
            MonsterCond::Alone => alone,
            MonsterCond::Always => true,
            MonsterCond::Slot(name) => slot_name == Some(name.as_str()),
        }
    }
}

/// A conditional node as the game builds it for a monster fielded alone: different branches from
/// the ones `monsters.json` has (`Nibbit.GenerateMoveStateMachine` checks `_isAlone`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AloneNode {
    /// The branch targets.
    pub branches: Vec<String>,
    /// Their conditions, one per branch.
    pub conditions: Vec<MonsterCond>,
}

/// The predicate of a lambda weight (`() => cond ? a : b` in `GenerateMoveStateMachine`). The sim
/// names each one it models and computes it from the fight, because it reads slots and other
/// monsters' announced moves, which a data file cannot express.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeightCond {
    /// `TwoTailedRat.CanSummon`.
    CanSummon,
}

/// One branch's lambda weight: `then` while `when` holds, `otherwise` while it does not.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LambdaWeight {
    /// The predicate.
    pub when: WeightCond,
    /// The weight while it holds.
    pub then: f32,
    /// The weight while it does not.
    pub otherwise: f32,
}

/// What the sim knows how to do for one monster.
#[derive(Debug, Clone, PartialEq)]
pub struct MonsterProgram {
    /// What `AfterAddedToRoom` does, in the class's order; empty for a monster with no setup.
    pub setup: Vec<MonsterOp>,
    /// The encounter-set properties the program reads, which `MonsterSpawn::with_flag` may set.
    pub flags: Vec<String>,
    /// The value a declared flag has when the encounter does not set it: a class field's initializer
    /// (`TwoTailedRat._turnsUntilSummonable = 2`, `StarterMoveIndex = -1`). A flag with no default
    /// is 0.
    pub defaults: BTreeMap<String, Amount>,
    /// The lambda weights of each random node that has any, one per branch in the graph's order.
    pub weights: BTreeMap<String, Vec<LambdaWeight>>,
    /// The first row whose flag holds picks the machine's first state.
    pub start: Vec<StartRow>,
    /// The program of each move by move id.
    pub moves: BTreeMap<String, Vec<MonsterOp>>,
    /// The damage an attack or DeathBlow intent shows, for a move whose damage is a flag the
    /// monster changes (`SingleAttackIntent(() => CurrentPressureGunDamage)`): the extracted data
    /// holds 0 for it, so `Combat::intents` evaluates this against the monster's live flags
    /// instead.
    pub intent_damage: BTreeMap<String, Amount>,
    /// The conditions of each conditional node, one per branch.
    pub conditions: BTreeMap<String, Vec<MonsterCond>>,
    /// Nodes rebuilt when the encounter fields the monster alone.
    pub alone: BTreeMap<String, AloneNode>,
}

impl MonsterProgram {
    /// The flags a monster starts with: every default of this Ascension's variant, then the ones the
    /// encounter set, which win. A summoned monster passes none, so it gets the class's initial
    /// values (a rat summoned by `CallForBackup` has `StarterMoveIndex` -1, not 0).
    pub fn initial_flags(&self, def: &MonsterDef, ascension: u8, set: &Flags) -> Flags {
        let variant = def.variant(ascension);
        let mut flags = Flags::new();
        for (flag, amount) in &self.defaults {
            flags.insert(flag.clone(), amount.resolve(variant, ascension, &flags));
        }
        flags.extend(set.iter().map(|(k, v)| (k.clone(), *v)));
        flags
    }

    /// The graph and conditions a monster fielded with these flags runs: the data's, with the
    /// first state replaced by the first `start` row the flags select and, when it is alone, with
    /// the `alone` nodes swapped in.
    pub fn resolve(
        &self,
        def: &MonsterDef,
        alone: bool,
        flags: &Flags,
    ) -> (MonsterDef, BTreeMap<String, Vec<MonsterCond>>) {
        let mut def = def.clone();
        let mut conditions = self.conditions.clone();
        if let Some(row) = self
            .start
            .iter()
            .find(|r| flags.get(&r.flag).copied().unwrap_or(0) == r.value)
        {
            def.graph.initial = row.state.clone();
        }
        if alone {
            for (node, rebuilt) in &self.alone {
                def.graph.states.insert(
                    node.clone(),
                    StateDef::Conditional {
                        branches: rebuilt.branches.clone(),
                    },
                );
                conditions.insert(node.clone(), rebuilt.conditions.clone());
            }
        }
        (def, conditions)
    }
}

/// The conditions of a fielded monster as a [`MoveEnv`].
pub struct ProgramEnv<'a> {
    /// The monster's conditions by node.
    pub conditions: &'a BTreeMap<String, Vec<MonsterCond>>,
    /// `IsFront`.
    pub front: bool,
    /// `IsAlone`.
    pub alone: bool,
    /// `Creature.SlotName`.
    pub slot_name: Option<&'a str>,
    /// The ids of the powers the monster holds now (`Creature.HasPower`).
    pub powers: &'a [String],
    /// The monster's lambda weights by node.
    pub weights: &'a BTreeMap<String, Vec<LambdaWeight>>,
    /// Whether `WeightCond::CanSummon` holds now, which only the fight can say.
    pub can_summon: bool,
}

impl MoveEnv for ProgramEnv<'_> {
    fn condition(&self, node: &str, branch: usize) -> Option<bool> {
        let cond = self.conditions.get(node)?.get(branch)?;
        Some(cond.holds_with(self.front, self.alone, self.slot_name, self.powers))
    }

    fn weight(&self, node: &str, branch: usize) -> Option<f32> {
        let lambda = self.weights.get(node)?.get(branch)?;
        let holds = match lambda.when {
            WeightCond::CanSummon => self.can_summon,
        };
        Some(if holds { lambda.then } else { lambda.otherwise })
    }
}

/// Whether the sim can run a monster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonsterStatus<'a> {
    /// The monster has a program for every move and a condition for every branch.
    Simulated,
    /// The monster is not simulated, for this reason.
    Unimplemented(&'a str),
}

/// Why the monster effect file could not be used.
#[derive(Debug)]
pub enum MonsterEffectError {
    /// The file could not be read.
    Io(String),
    /// The file is not valid TOML of the expected shape.
    Parse(String),
    /// The file was verified against another game version than the monster data's.
    VersionMismatch {
        /// Version the file says it was read from.
        effects: String,
        /// Version of the monster data.
        monsters: String,
    },
    /// An entry cannot be matched to the data; the text names the monster and says why.
    Bad {
        /// The monster id.
        monster: String,
        /// What is wrong.
        problem: String,
    },
}

impl fmt::Display for MonsterEffectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MonsterEffectError::Io(e) => write!(f, "cannot read monster effect file: {e}"),
            MonsterEffectError::Parse(e) => write!(f, "cannot parse monster effect file: {e}"),
            MonsterEffectError::VersionMismatch { effects, monsters } => write!(
                f,
                "monster effect file was verified against {effects} but the monster data is {monsters}"
            ),
            MonsterEffectError::Bad { monster, problem } => {
                write!(f, "monster {monster}: {problem}")
            }
        }
    }
}

impl std::error::Error for MonsterEffectError {}

fn bad(monster: &str, problem: impl Into<String>) -> MonsterEffectError {
    MonsterEffectError::Bad {
        monster: monster.to_string(),
        problem: problem.into(),
    }
}

#[derive(Deserialize)]
struct RawFile {
    verified_against: String,
    monsters: BTreeMap<String, toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMonster {
    source: Option<String>,
    setup: Option<Vec<MonsterOp>>,
    flags: Option<Vec<String>>,
    defaults: Option<BTreeMap<String, Amount>>,
    weights: Option<BTreeMap<String, Vec<LambdaWeight>>>,
    start: Option<Vec<StartRow>>,
    moves: Option<BTreeMap<String, Vec<MonsterOp>>>,
    intent_damage: Option<BTreeMap<String, Amount>>,
    conditions: Option<BTreeMap<String, Vec<MonsterCond>>>,
    alone: Option<BTreeMap<String, AloneNode>>,
    unimplemented: Option<String>,
}

#[derive(Debug, Clone)]
enum Entry {
    Program(MonsterProgram),
    Unimplemented(String),
}

/// The programs of a set of monsters.
#[derive(Debug, Clone, Default)]
pub struct MonsterEffectDb {
    entries: BTreeMap<String, Entry>,
    /// The data of every simulated monster, shared, so a monster added mid-fight needs no database.
    defs: BTreeMap<String, Arc<MonsterDef>>,
}

impl MonsterEffectDb {
    /// Reads `sim/effects/monsters.toml` and checks it against the data.
    pub fn load(
        path: &Path,
        monsters: &MonsterDb,
        cards: &CardDb,
        powers: &PowerDb,
    ) -> Result<Self, MonsterEffectError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| MonsterEffectError::Io(format!("{}: {e}", path.display())))?;
        Self::from_toml_str(&text, monsters, cards, powers)
    }

    /// Parses the text of the effect file and checks it: the monster exists, its moves are exactly
    /// the graph's moves, its conditions fit the graph's conditional nodes, every number named is
    /// a whole number in every Ascension variant, and every power and card exists.
    pub fn from_toml_str(
        text: &str,
        monsters: &MonsterDb,
        cards: &CardDb,
        powers: &PowerDb,
    ) -> Result<Self, MonsterEffectError> {
        let raw: RawFile =
            toml::from_str(text).map_err(|e| MonsterEffectError::Parse(e.to_string()))?;
        if raw.verified_against != monsters.version() {
            return Err(MonsterEffectError::VersionMismatch {
                effects: raw.verified_against,
                monsters: monsters.version().to_string(),
            });
        }
        let mut entries = BTreeMap::new();
        let mut defs = BTreeMap::new();
        for (id, value) in raw.monsters {
            let def = monsters
                .get(&id)
                .map_err(|_| bad(&id, "is not in the monster data"))?;
            let entry: RawMonster = value
                .try_into()
                .map_err(|e| MonsterEffectError::Parse(format!("monster {id}: {e}")))?;
            let checked = check(&id, def, entry, monsters, cards, powers)?;
            if matches!(checked, Entry::Program(_)) {
                defs.insert(id.clone(), Arc::new(def.clone()));
            }
            entries.insert(id.clone(), checked);
        }
        // A monster that summons another needs that one's program: a missing one would be a hole
        // that only a fight reaching the move would find.
        for (id, entry) in &entries {
            let Entry::Program(p) = entry else { continue };
            for op in p.moves.values().flatten() {
                if let MonsterOp::Summon { monster, .. } = op
                    && !matches!(entries.get(monster), Some(Entry::Program(_)))
                {
                    return Err(bad(id, format!("summons {monster}, which has no program")));
                }
            }
        }
        Ok(MonsterEffectDb { entries, defs })
    }

    /// Whether the sim can run the monster; one with no entry is unimplemented.
    pub fn status(&self, id: &str) -> MonsterStatus<'_> {
        match self.entries.get(id) {
            Some(Entry::Program(_)) => MonsterStatus::Simulated,
            Some(Entry::Unimplemented(reason)) => MonsterStatus::Unimplemented(reason),
            None => MonsterStatus::Unimplemented("no entry in monsters.toml"),
        }
    }

    /// Every power a simulated monster's move applies, for the coverage test that checks each has
    /// its hooks modelled (`power::hook_coverage`).
    pub fn referenced_powers(&self) -> BTreeSet<String> {
        self.entries
            .values()
            .filter_map(|e| match e {
                Entry::Program(p) => Some(p),
                Entry::Unimplemented(_) => None,
            })
            .flat_map(|p| p.moves.values().flatten().chain(p.setup.iter()))
            .filter_map(|op| match op {
                MonsterOp::ApplyPower { power, .. } => Some(power.clone()),
                _ => None,
            })
            .collect()
    }

    /// The data of a simulated monster, shared.
    pub fn def(&self, id: &str) -> Option<&Arc<MonsterDef>> {
        self.defs.get(id)
    }

    /// The program of a simulated monster.
    pub fn program(&self, id: &str) -> Option<&MonsterProgram> {
        match self.entries.get(id) {
            Some(Entry::Program(p)) => Some(p),
            _ => None,
        }
    }
}

fn check(
    id: &str,
    def: &MonsterDef,
    raw: RawMonster,
    monsters: &MonsterDb,
    cards: &CardDb,
    powers: &PowerDb,
) -> Result<Entry, MonsterEffectError> {
    if raw.source.is_none() {
        return Err(bad(id, "has no `source`"));
    }
    let (moves, conditions) = match (raw.moves, raw.unimplemented) {
        (Some(_), Some(_)) => return Err(bad(id, "has both `moves` and `unimplemented`")),
        (None, None) => return Err(bad(id, "has neither `moves` nor `unimplemented`")),
        (None, Some(reason)) => return Ok(Entry::Unimplemented(reason)),
        (Some(moves), None) => (moves, raw.conditions.unwrap_or_default()),
    };
    let alone = raw.alone.unwrap_or_default();
    let setup = raw.setup.unwrap_or_default();
    let flags = raw.flags.unwrap_or_default();
    let defaults = raw.defaults.unwrap_or_default();
    let weights = raw.weights.unwrap_or_default();
    let start = raw.start.unwrap_or_default();
    let intent_damage = raw.intent_damage.unwrap_or_default();

    let move_ids: BTreeSet<&str> = def
        .graph
        .states
        .iter()
        .filter(|(_, s)| s.is_move())
        .map(|(k, _)| k.as_str())
        .collect();
    let given: BTreeSet<&str> = moves.keys().map(String::as_str).collect();
    if move_ids != given {
        return Err(bad(
            id,
            format!("moves {given:?} are not the graph's moves {move_ids:?}"),
        ));
    }
    for (node, state) in &def.graph.states {
        match state {
            StateDef::Conditional { branches } => match conditions.get(node) {
                Some(list) if list.len() == branches.len() => {}
                _ => {
                    return Err(bad(
                        id,
                        format!(
                            "conditional node {node} needs {} conditions",
                            branches.len()
                        ),
                    ));
                }
            },
            StateDef::Random { branches } => {
                let lambdas = branches.iter().filter(|b| b.weight.is_none()).count();
                match (lambdas, weights.get(node)) {
                    (0, None) => {}
                    (0, Some(_)) => {
                        return Err(bad(
                            id,
                            format!("weights for random node {node}, which has no lambda weight"),
                        ));
                    }
                    (_, None) => {
                        return Err(bad(
                            id,
                            format!(
                                "random node {node} has a lambda weight and no `weights` entry"
                            ),
                        ));
                    }
                    (n, Some(list)) => {
                        if n != branches.len() {
                            return Err(bad(
                                id,
                                format!(
                                    "random node {node} mixes fixed and lambda weights, which the sim does not model"
                                ),
                            ));
                        }
                        if list.len() != branches.len() {
                            return Err(bad(
                                id,
                                format!(
                                    "random node {node} has {} branches but {} weights",
                                    branches.len(),
                                    list.len()
                                ),
                            ));
                        }
                    }
                }
            }
            StateDef::Move { .. } => {}
        }
    }
    for node in conditions.keys() {
        if !matches!(
            def.graph.states.get(node),
            Some(StateDef::Conditional { .. })
        ) {
            return Err(bad(
                id,
                format!("conditions for {node}, which is not a conditional node"),
            ));
        }
    }
    for cond in conditions.values().flatten() {
        if let MonsterCond::HasPower(p) | MonsterCond::LacksPower(p) = cond
            && powers.get(p).is_err()
        {
            return Err(bad(id, format!("a condition names unknown power {p}")));
        }
    }
    for (node, rebuilt) in &alone {
        if !matches!(
            def.graph.states.get(node),
            Some(StateDef::Conditional { .. })
        ) {
            return Err(bad(
                id,
                format!("alone node {node} is not a conditional node"),
            ));
        }
        if rebuilt.branches.len() != rebuilt.conditions.len() {
            return Err(bad(
                id,
                format!("alone node {node} needs a condition per branch"),
            ));
        }
        if let Some(t) = rebuilt
            .branches
            .iter()
            .find(|t| !def.graph.states.contains_key(*t))
        {
            return Err(bad(
                id,
                format!("alone node {node} leads to missing state {t}"),
            ));
        }
    }
    for node in weights.keys() {
        if !matches!(def.graph.states.get(node), Some(StateDef::Random { .. })) {
            return Err(bad(
                id,
                format!("weights for {node}, which is not a random node"),
            ));
        }
    }
    for (flag, amount) in &defaults {
        if !flags.contains(flag) {
            return Err(bad(id, format!("default for undeclared flag {flag}")));
        }
        if matches!(amount, Amount::Flag { .. }) {
            return Err(bad(id, format!("default of {flag} reads a flag")));
        }
    }
    for row in &start {
        if !flags.contains(&row.flag) {
            return Err(bad(
                id,
                format!("start row reads undeclared flag {}", row.flag),
            ));
        }
        if !def.graph.states.contains_key(&row.state) {
            return Err(bad(
                id,
                format!("start row leads to missing state {}", row.state),
            ));
        }
    }
    let ctx = OpCtx {
        id,
        def,
        monsters,
        cards,
        powers,
        flags: &flags,
    };
    for amount in defaults.values() {
        check_amount(&ctx, amount)?;
    }
    for (move_id, amount) in &intent_damage {
        if !move_ids.contains(move_id.as_str()) {
            return Err(bad(
                id,
                format!("intent_damage names {move_id}, which is not a move of the graph"),
            ));
        }
        check_amount(&ctx, amount)?;
    }
    for (move_id, ops) in &moves {
        // The data holds 0 for an attack whose damage is a flag, so the intent needs its own number.
        let flag_attack = ops.iter().any(|op| {
            matches!(
                op,
                MonsterOp::Attack {
                    damage: Amount::Flag { .. },
                    ..
                }
            )
        });
        if flag_attack && !intent_damage.contains_key(move_id) {
            return Err(bad(
                id,
                format!("move {move_id} attacks for a flag but has no intent_damage"),
            ));
        }
        for op in ops {
            if matches!(op, MonsterOp::LowerHp { .. }) {
                return Err(bad(
                    id,
                    format!("move {move_id} lowers HP: only a setup may"),
                ));
            }
            check_op(&ctx, move_id, op)?;
        }
    }
    for op in &setup {
        // `AfterAddedToRoom` runs before the first player turn: nothing in it attacks the
        // player or adds cards to its piles in any monster of v0.111.1, so those ops stay refused.
        if matches!(op, MonsterOp::Attack { .. } | MonsterOp::AddCards { .. }) {
            return Err(bad(id, "setup may not attack or add cards"));
        }
        if matches!(
            op,
            MonsterOp::Summon { .. } | MonsterOp::KillSelf | MonsterOp::Escape | MonsterOp::Steal
        ) {
            return Err(bad(id, "setup may not summon, kill, escape or steal"));
        }
        if matches!(
            op,
            MonsterOp::AddFlag { .. }
                | MonsterOp::RaiseSharedFlag { .. }
                | MonsterOp::SpendPowerIntoFlag { .. }
        ) {
            return Err(bad(id, "setup may not change a flag"));
        }
        check_op(&ctx, "setup", op)?;
    }
    Ok(Entry::Program(MonsterProgram {
        setup,
        flags,
        defaults,
        weights,
        start,
        moves,
        intent_damage,
        conditions,
        alone,
    }))
}

/// What `check_op` needs to know about the monster being checked.
struct OpCtx<'a> {
    id: &'a str,
    def: &'a MonsterDef,
    monsters: &'a MonsterDb,
    cards: &'a CardDb,
    powers: &'a PowerDb,
    flags: &'a [String],
}

fn check_amount(ctx: &OpCtx, amount: &Amount) -> Result<(), MonsterEffectError> {
    let id = ctx.id;
    let name = match amount {
        Amount::Number(name) | Amount::Negated { negated: name } => name,
        Amount::Flag { flag } => {
            if !ctx.flags.contains(flag) {
                return Err(bad(id, format!("reads undeclared flag {flag:?}")));
            }
            return Ok(());
        }
        Amount::Literal(_) | Amount::IfAscension { .. } => return Ok(()),
    };
    for v in &ctx.def.variants {
        match v.numbers.get(name) {
            None => {
                return Err(bad(
                    id,
                    format!(
                        "number {name:?} is missing at Ascension {}",
                        v.min_ascension
                    ),
                ));
            }
            Some(n) if n.fract() != 0.0 => {
                return Err(bad(
                    id,
                    format!("number {name:?} is not a whole number: {n}"),
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

fn check_op(ctx: &OpCtx, move_id: &str, op: &MonsterOp) -> Result<(), MonsterEffectError> {
    let id = ctx.id;
    match op {
        MonsterOp::Attack { damage, hits } => {
            check_amount(ctx, damage)?;
            if let Some(h) = hits {
                check_amount(ctx, h)?;
            }
        }
        MonsterOp::Block { amount }
        | MonsterOp::LowerHp { amount }
        | MonsterOp::Heal { amount } => check_amount(ctx, amount)?,
        MonsterOp::ApplyPower { power, amount, .. } => {
            ctx.powers
                .get(power)
                .map_err(|e| bad(id, format!("move {move_id}: {e}")))?;
            check_amount(ctx, amount)?;
        }
        MonsterOp::AddCards { card, count, .. } => {
            ctx.cards
                .idx(card)
                .map_err(|_| bad(id, format!("move {move_id} adds unknown card {card}")))?;
            check_amount(ctx, count)?;
        }
        MonsterOp::Summon {
            monster,
            slot,
            count,
        } => {
            ctx.monsters.get(monster).map_err(|_| {
                bad(
                    id,
                    format!("move {move_id} summons unknown monster {monster}"),
                )
            })?;
            if slot.is_empty() {
                return Err(bad(
                    id,
                    format!("move {move_id} summons into an empty slot"),
                ));
            }
            if let Some(c) = count {
                check_amount(ctx, c)?;
            }
        }
        MonsterOp::KillSelf | MonsterOp::Escape | MonsterOp::Steal => {}
        MonsterOp::AddFlag { flag, amount } => {
            check_flag(ctx, move_id, flag)?;
            check_amount(ctx, amount)?;
        }
        MonsterOp::RaiseSharedFlag { flag } => check_flag(ctx, move_id, flag)?,
        MonsterOp::SetFlag { flag, amount } => {
            check_flag(ctx, move_id, flag)?;
            check_amount(ctx, amount)?;
        }
        MonsterOp::SpendPowerIntoFlag { power, flag } => {
            ctx.powers
                .get(power)
                .map_err(|e| bad(id, format!("move {move_id}: {e}")))?;
            check_flag(ctx, move_id, flag)?;
        }
    }
    Ok(())
}

fn check_flag(ctx: &OpCtx, move_id: &str, flag: &str) -> Result<(), MonsterEffectError> {
    if ctx.flags.iter().any(|f| f == flag) {
        Ok(())
    } else {
        Err(bad(
            ctx.id,
            format!("move {move_id} changes undeclared flag {flag:?}"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> (MonsterDb, CardDb, PowerDb) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1");
        (
            MonsterDb::load(&dir.join("monsters.json")).unwrap(),
            CardDb::load(&dir.join("cards.json")).unwrap(),
            PowerDb::load(&dir.join("powers.json")).unwrap(),
        )
    }

    fn load(text: &str) -> Result<MonsterEffectDb, MonsterEffectError> {
        let (m, c, p) = data();
        MonsterEffectDb::from_toml_str(text, &m, &c, &p)
    }

    /// A Nibbit entry the tests break one piece at a time.
    fn nibbit(moves: &str, conditions: &str) -> String {
        format!(
            r#"verified_against = "v0.111.1"
[monsters.NIBBIT]
source = "Nibbit.GenerateMoveStateMachine"
{conditions}
[monsters.NIBBIT.moves]
{moves}"#
        )
    }

    const NIBBIT_MOVES: &str = r#"
BUTT_MOVE = [ { op = "attack", damage = "ButtDamage" } ]
SLICE_MOVE = [ { op = "attack", damage = "SliceDamage" }, { op = "block", amount = "SliceBlock" } ]
HISS_MOVE = [ { op = "apply_power", power = "STRENGTH_POWER", amount = "HissStrengthGain", to = "self" } ]
"#;
    const NIBBIT_COND: &str = r#"conditions = { INIT_MOVE = ["not_front", "front"] }"#;

    #[test]
    fn a_complete_entry_loads_and_is_simulated() {
        let db = load(&nibbit(NIBBIT_MOVES, NIBBIT_COND)).unwrap();
        assert_eq!(db.status("NIBBIT"), MonsterStatus::Simulated);
        assert!(matches!(
            db.status("MAWLER"),
            MonsterStatus::Unimplemented(_)
        ));
        let program = db.program("NIBBIT").unwrap();
        assert_eq!(program.moves["SLICE_MOVE"].len(), 2);
    }

    #[test]
    fn an_unimplemented_entry_keeps_its_reason() {
        let text = r#"verified_against = "v0.111.1"
[monsters.MAWLER]
source = "Mawler"
unimplemented = "needs 4.4b"
"#;
        assert_eq!(
            load(text).unwrap().status("MAWLER"),
            MonsterStatus::Unimplemented("needs 4.4b")
        );
    }

    #[test]
    fn a_missing_move_program_is_an_error() {
        let moves = NIBBIT_MOVES.replace("HISS_MOVE", "HISS_MOVE_TYPO");
        let err = load(&nibbit(&moves, NIBBIT_COND)).unwrap_err().to_string();
        assert!(err.contains("NIBBIT") && err.contains("HISS_MOVE"), "{err}");
    }

    #[test]
    fn a_conditional_node_without_its_conditions_is_an_error() {
        let err = load(&nibbit(NIBBIT_MOVES, "")).unwrap_err().to_string();
        assert!(err.contains("INIT_MOVE"), "{err}");
        let one = r#"conditions = { INIT_MOVE = ["front"] }"#;
        assert!(load(&nibbit(NIBBIT_MOVES, one)).is_err());
    }

    #[test]
    fn a_number_the_monster_does_not_have_is_an_error() {
        let moves = NIBBIT_MOVES.replace("ButtDamage", "ButtDamag");
        let err = load(&nibbit(&moves, NIBBIT_COND)).unwrap_err().to_string();
        assert!(err.contains("ButtDamag"), "{err}");
    }

    #[test]
    fn an_unknown_power_or_card_is_an_error() {
        let moves = NIBBIT_MOVES.replace("STRENGTH_POWER", "STRENGTH_POWERR");
        assert!(load(&nibbit(&moves, NIBBIT_COND)).is_err());
        let moves = NIBBIT_MOVES.replace(
            "HISS_MOVE = [",
            "HISS_MOVE = [ { op = \"add_cards\", card = \"NOT_A_CARD\", count = 1, pile = \"discard\" },",
        );
        assert!(load(&nibbit(&moves, NIBBIT_COND)).is_err());
    }

    #[test]
    fn an_unknown_op_or_field_is_an_error_not_a_guess() {
        let moves = NIBBIT_MOVES.replace("op = \"block\"", "op = \"teleport\"");
        assert!(load(&nibbit(&moves, NIBBIT_COND)).is_err());
        let moves = NIBBIT_MOVES.replace("op = \"block\"", "op = \"block\", extra = 1");
        assert!(load(&nibbit(&moves, NIBBIT_COND)).is_err());
    }

    #[test]
    fn a_file_for_another_game_version_is_refused() {
        let text = nibbit(NIBBIT_MOVES, NIBBIT_COND).replace("v0.111.1", "v0.99.9");
        assert!(matches!(
            load(&text),
            Err(MonsterEffectError::VersionMismatch { .. })
        ));
    }

    #[test]
    fn a_monster_the_data_does_not_have_is_an_error() {
        let text = nibbit(NIBBIT_MOVES, NIBBIT_COND).replace("NIBBIT", "NIBBITT");
        assert!(load(&text).is_err());
    }

    #[test]
    fn a_monster_fielded_alone_runs_the_rebuilt_node() {
        let alone = r#"
[monsters.NIBBIT.alone.INIT_MOVE]
branches = ["BUTT_MOVE"]
conditions = ["alone"]
"#;
        let db = load(&(nibbit(NIBBIT_MOVES, NIBBIT_COND) + alone)).unwrap();
        let (m, _, _) = data();
        let program = db.program("NIBBIT").unwrap();
        let def = m.get("NIBBIT").unwrap();
        let (together, conds) = program.resolve(def, false, &Flags::new());
        assert_eq!(together.state("INIT_MOVE"), def.state("INIT_MOVE"));
        assert_eq!(
            conds["INIT_MOVE"],
            [MonsterCond::NotFront, MonsterCond::Front]
        );
        let (solo, conds) = program.resolve(def, true, &Flags::new());
        assert!(matches!(
            solo.state("INIT_MOVE"),
            Some(StateDef::Conditional { branches }) if branches == &["BUTT_MOVE"]
        ));
        assert_eq!(conds["INIT_MOVE"], [MonsterCond::Alone]);
    }

    /// An Inklet entry (no conditional node) the schema tests extend with `extra` keys.
    fn inklet(extra: &str) -> String {
        format!(
            r#"verified_against = "v0.111.1"
[monsters.INKLET]
source = "Inklet.GenerateMoveStateMachine"
{extra}
[monsters.INKLET.moves]
JAB_MOVE = [ {{ op = "attack", damage = "JabDamage" }} ]
WHIRLWIND_MOVE = [ {{ op = "attack", damage = "WhirlwindDamage", hits = 3 }} ]
PIERCING_GAZE_MOVE = [ {{ op = "attack", damage = "PiercingGazeDamage" }} ]
"#
        )
    }

    const MIDDLE: &str = r#"
flags = ["MiddleInklet"]
start = [ { flag = "MiddleInklet", value = 1, state = "WHIRLWIND_MOVE" } ]
setup = [ { op = "apply_power", power = "SLIPPERY_POWER", amount = 1, to = "self" } ]
"#;

    fn flags(pairs: &[(&str, i32)]) -> Flags {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn a_start_row_replaces_the_first_state_only_when_its_flag_holds() {
        let db = load(&inklet(MIDDLE)).unwrap();
        let (m, _, _) = data();
        let def = m.get("INKLET").unwrap();
        let program = db.program("INKLET").unwrap();
        let (plain, _) = program.resolve(def, false, &Flags::new());
        assert_eq!(plain.graph.initial, "JAB_MOVE");
        let (middle, _) = program.resolve(def, false, &flags(&[("MiddleInklet", 1)]));
        assert_eq!(middle.graph.initial, "WHIRLWIND_MOVE");
        let (unset, _) = program.resolve(def, false, &flags(&[("MiddleInklet", 0)]));
        assert_eq!(unset.graph.initial, "JAB_MOVE");
    }

    #[test]
    fn a_setup_is_kept_and_its_powers_are_referenced() {
        let db = load(&inklet(MIDDLE)).unwrap();
        assert_eq!(db.program("INKLET").unwrap().setup.len(), 1);
        assert!(db.referenced_powers().contains("SLIPPERY_POWER"));
    }

    #[test]
    fn a_start_row_for_an_undeclared_flag_or_a_missing_state_is_an_error() {
        let undeclared = r#"
start = [ { flag = "MiddleInklet", value = 1, state = "WHIRLWIND_MOVE" } ]"#;
        let err = load(&inklet(undeclared)).unwrap_err().to_string();
        assert!(
            err.contains("INKLET") && err.contains("MiddleInklet"),
            "{err}"
        );
        let missing = MIDDLE.replace("state = \"WHIRLWIND_MOVE\"", "state = \"NOPE\"");
        let err = load(&inklet(&missing)).unwrap_err().to_string();
        assert!(err.contains("NOPE"), "{err}");
    }

    #[test]
    fn an_attack_or_added_cards_in_a_setup_is_an_error() {
        let attack = r#"setup = [ { op = "attack", damage = "JabDamage" } ]"#;
        assert!(load(&inklet(attack)).is_err());
        let cards =
            r#"setup = [ { op = "add_cards", card = "SLIMED", count = 1, pile = "discard" } ]"#;
        assert!(load(&inklet(cards)).is_err());
    }

    #[test]
    fn lowering_hp_is_allowed_in_a_setup_and_refused_in_a_move() {
        let ok = r#"
flags = ["StartingHpReduction"]
setup = [ { op = "lower_hp", amount = { flag = "StartingHpReduction" } } ]"#;
        assert!(load(&inklet(ok)).is_ok());
        let in_move = inklet("").replace(
            "JAB_MOVE = [ { op = \"attack\", damage = \"JabDamage\" } ]",
            "JAB_MOVE = [ { op = \"lower_hp\", amount = 1 } ]",
        );
        let err = load(&in_move).unwrap_err().to_string();
        assert!(
            err.contains("JAB_MOVE") && err.contains("lowers HP"),
            "{err}"
        );
    }

    #[test]
    fn summoning_killing_or_escaping_in_a_setup_is_an_error() {
        let summon = r#"setup = [ { op = "summon", monster = "NIBBIT", slot = "x" } ]"#;
        let err = load(&inklet(summon)).unwrap_err().to_string();
        assert!(
            err.contains("setup may not summon, kill, escape or steal"),
            "{err}"
        );
        let kill = r#"setup = [ { op = "kill_self" } ]"#;
        assert!(load(&inklet(kill)).is_err());
        let escape = r#"setup = [ { op = "escape" } ]"#;
        assert!(load(&inklet(escape)).is_err());
        let steal = r#"setup = [ { op = "steal" } ]"#;
        assert!(load(&inklet(steal)).is_err());
    }

    #[test]
    fn a_summon_needs_a_known_monster_with_a_program_of_its_own() {
        let with_summon = |monster: &str| {
            inklet("").replace(
                "JAB_MOVE = [ { op = \"attack\", damage = \"JabDamage\" } ]",
                &format!(
                    "JAB_MOVE = [ {{ op = \"summon\", monster = \"{monster}\", slot = \"x\" }} ]"
                ),
            )
        };
        let err = load(&with_summon("NOT_A_MONSTER")).unwrap_err().to_string();
        assert!(err.contains("unknown monster"), "{err}");
        // NIBBIT is in the data but this text gives it no program.
        let err = load(&with_summon("NIBBIT")).unwrap_err().to_string();
        assert!(err.contains("has no program"), "{err}");
    }

    #[test]
    fn a_flag_amount_must_be_declared() {
        let undeclared = r#"setup = [ { op = "lower_hp", amount = { flag = "Nope" } } ]"#;
        let err = load(&inklet(undeclared)).unwrap_err().to_string();
        assert!(err.contains("Nope"), "{err}");
    }

    #[test]
    fn a_flag_amount_reads_the_spawn_and_defaults_to_zero() {
        let (m, _, _) = data();
        let variant = m.get("INKLET").unwrap().variant(0);
        let amount = Amount::Flag {
            flag: "StartingHpReduction".to_string(),
        };
        assert_eq!(amount.resolve(variant, 0, &Flags::new()), 0);
        assert_eq!(
            amount.resolve(variant, 0, &flags(&[("StartingHpReduction", 6)])),
            6
        );
    }

    #[test]
    fn an_if_ascension_amount_switches_at_its_level() {
        // `SewerClam.AfterAddedToRoom`: `GetValueIfAscension(ToughEnemies, 9, 8)`.
        let (m, _, _) = data();
        let variant = m.get("SEWER_CLAM").unwrap().variant(0);
        let plating = Amount::IfAscension {
            from_ascension: 8,
            then: 9,
            otherwise: 8,
        };
        let none = Flags::new();
        assert_eq!(plating.resolve(variant, 0, &none), 8);
        assert_eq!(plating.resolve(variant, 7, &none), 8);
        assert_eq!(plating.resolve(variant, 8, &none), 9);
        assert_eq!(plating.resolve(variant, 10, &none), 9);
        let toml = r#"setup = [ { op = "block", amount = { from_ascension = 8, then = 9, otherwise = 8 } } ]"#;
        assert!(load(&inklet(toml)).is_ok());
    }

    #[test]
    fn conditions_follow_the_encounters_flags() {
        assert!(MonsterCond::Front.holds(true, false, None));
        assert!(!MonsterCond::Front.holds(false, false, None));
        assert!(MonsterCond::NotFront.holds(false, false, None));
        assert!(MonsterCond::Alone.holds(false, true, None));
        assert!(MonsterCond::Always.holds(false, false, None));
    }

    #[test]
    fn a_slot_condition_holds_only_for_the_named_slot() {
        let first = MonsterCond::Slot("first".to_string());
        assert!(first.holds(false, false, Some("first")));
        assert!(!first.holds(false, false, Some("second")));
        assert!(!first.holds(true, true, None), "no slot names no match");
    }

    #[test]
    fn a_slot_condition_loads_from_the_toml_and_a_bad_shape_is_refused() {
        let slots = r#"conditions = { INIT_MOVE = [{ slot = "first" }, { slot = "second" }] }"#;
        let db = load(&nibbit(NIBBIT_MOVES, slots)).unwrap();
        assert_eq!(
            db.program("NIBBIT").unwrap().conditions["INIT_MOVE"],
            [
                MonsterCond::Slot("first".to_string()),
                MonsterCond::Slot("second".to_string())
            ]
        );
        let bad = r#"conditions = { INIT_MOVE = [{ slot = 1 }, "front"] }"#;
        assert!(load(&nibbit(NIBBIT_MOVES, bad)).is_err());
        let unknown = r#"conditions = { INIT_MOVE = [{ place = "first" }, "front"] }"#;
        assert!(load(&nibbit(NIBBIT_MOVES, unknown)).is_err());
    }

    #[test]
    fn a_power_condition_reads_the_powers_the_monster_holds() {
        let has = MonsterCond::HasPower("ASLEEP_POWER".to_string());
        let lacks = MonsterCond::LacksPower("ASLEEP_POWER".to_string());
        let asleep = ["ASLEEP_POWER".to_string()];
        assert!(has.holds_with(false, false, None, &asleep));
        assert!(!lacks.holds_with(false, false, None, &asleep));
        assert!(!has.holds_with(false, false, None, &[]));
        assert!(lacks.holds_with(false, false, None, &[]));
    }

    #[test]
    fn a_power_condition_loads_from_the_toml_and_an_unknown_power_is_refused() {
        let ok = r#"conditions = { INIT_MOVE = [{ has_power = "SLIPPERY_POWER" }, { lacks_power = "SLIPPERY_POWER" }] }"#;
        let db = load(&nibbit(NIBBIT_MOVES, ok)).unwrap();
        assert_eq!(
            db.program("NIBBIT").unwrap().conditions["INIT_MOVE"],
            [
                MonsterCond::HasPower("SLIPPERY_POWER".to_string()),
                MonsterCond::LacksPower("SLIPPERY_POWER".to_string())
            ]
        );
        let unknown = r#"conditions = { INIT_MOVE = [{ has_power = "NO_SUCH_POWER" }, "front"] }"#;
        assert!(load(&nibbit(NIBBIT_MOVES, unknown)).is_err());
    }

    #[test]
    fn amounts_resolve_from_the_variant_or_the_literal() {
        let (m, _, _) = data();
        let def = m.get("NIBBIT").unwrap();
        let number = Amount::Number("ButtDamage".to_string());
        let none = Flags::new();
        assert_eq!(number.resolve(def.variant(0), 0, &none), 12);
        assert_eq!(number.resolve(def.variant(9), 9, &none), 13);
        assert_eq!(Amount::Literal(3).resolve(def.variant(0), 0, &none), 3);
        let negated = Amount::Negated {
            negated: "ButtDamage".to_string(),
        };
        assert_eq!(negated.resolve(def.variant(9), 9, &none), -13);
    }

    /// A Nibbit with a declared flag and the given extra lines, to test the flag machinery.
    fn nibbit_with_flag(extra: &str, moves: &str) -> String {
        nibbit(
            moves,
            &format!("{NIBBIT_COND}\nflags = [\"Counter\"]\n{extra}"),
        )
    }

    #[test]
    fn a_flag_default_resolves_from_the_variant_and_the_encounter_wins() {
        let text = nibbit_with_flag("defaults = { Counter = \"ButtDamage\" }", NIBBIT_MOVES);
        let db = load(&text).unwrap();
        let program = db.program("NIBBIT").unwrap();
        let (monsters, _, _) = data();
        let def = monsters.get("NIBBIT").unwrap();
        let none = Flags::new();
        assert_eq!(program.initial_flags(def, 0, &none)["Counter"], 12);
        assert_eq!(program.initial_flags(def, 9, &none)["Counter"], 13);
        let mut set = Flags::new();
        set.insert("Counter".to_string(), -1);
        assert_eq!(program.initial_flags(def, 9, &set)["Counter"], -1);
    }

    #[test]
    fn a_default_for_an_undeclared_flag_or_one_that_reads_a_flag_is_an_error() {
        let undeclared = nibbit(
            NIBBIT_MOVES,
            &format!("{NIBBIT_COND}\ndefaults = {{ Counter = 1 }}"),
        );
        let err = load(&undeclared).unwrap_err().to_string();
        assert!(err.contains("undeclared flag Counter"), "{err}");
        let reads = nibbit_with_flag(
            "defaults = { Counter = { flag = \"Counter\" } }",
            NIBBIT_MOVES,
        );
        let err = load(&reads).unwrap_err().to_string();
        assert!(err.contains("reads a flag"), "{err}");
    }

    #[test]
    fn add_flag_and_raise_shared_flag_need_a_declared_flag() {
        let moves =
            |op: &str| NIBBIT_MOVES.replace("HISS_MOVE = [", &format!("HISS_MOVE = [ {op},"));
        for op in [
            r#"{ op = "add_flag", flag = "Counter", amount = -1 }"#,
            r#"{ op = "raise_shared_flag", flag = "Counter" }"#,
            r#"{ op = "spend_power_into_flag", power = "STRENGTH_POWER", flag = "Counter" }"#,
        ] {
            let err = load(&nibbit(&moves(op), NIBBIT_COND))
                .unwrap_err()
                .to_string();
            assert!(err.contains("undeclared flag"), "{err}");
            assert!(load(&nibbit_with_flag("", &moves(op))).is_ok());
        }
    }

    /// A Two-Tailed Rat entry with the given `weights` table, for the lambda-weight loader tests.
    fn rat(weights: &str) -> String {
        format!(
            r#"verified_against = "v0.111.1"
[monsters.TWO_TAILED_RAT]
source = "TwoTailedRat.GenerateMoveStateMachine"
{weights}
[monsters.TWO_TAILED_RAT.moves]
SCRATCH_MOVE = [ {{ op = "attack", damage = "ScratchDamage" }} ]
DISEASE_BITE_MOVE = [ {{ op = "attack", damage = "DiseaseBiteDamage" }} ]
SCREECH_MOVE = [ {{ op = "apply_power", power = "FRAIL_POWER", amount = 1, to = "player" }} ]
CALL_FOR_BACKUP_MOVE = [ {{ op = "summon", monster = "TWO_TAILED_RAT", slot = "last" }} ]
"#
        )
    }

    const LAMBDA: &str = r#"{ when = "can_summon", then = 0.083333336, otherwise = 1.0 }"#;
    const RAT_WEIGHTS: &str = r#"[monsters.TWO_TAILED_RAT.weights]
RAND = [
  { when = "can_summon", then = 0.083333336, otherwise = 1.0 },
  { when = "can_summon", then = 0.083333336, otherwise = 1.0 },
  { when = "can_summon", then = 0.083333336, otherwise = 1.0 },
  { when = "can_summon", then = 0.75, otherwise = 0.0 },
]"#;

    #[test]
    fn lambda_weights_load_and_the_env_answers_from_the_predicate() {
        let db = load(&rat(RAT_WEIGHTS)).unwrap();
        let program = db.program("TWO_TAILED_RAT").unwrap();
        let conditions = BTreeMap::new();
        let env = |can_summon| ProgramEnv {
            conditions: &conditions,
            front: false,
            alone: false,
            slot_name: None,
            powers: &[],
            weights: &program.weights,
            can_summon,
        };
        assert_eq!(env(true).weight("RAND", 3), Some(0.75));
        assert_eq!(env(false).weight("RAND", 3), Some(0.0));
        assert_eq!(env(false).weight("RAND", 0), Some(1.0));
        assert_eq!(env(true).weight("RAND", 4), None, "no fifth branch");
        assert_eq!(env(true).weight("OTHER", 0), None);
    }

    #[test]
    fn a_lambda_weight_without_a_weights_entry_is_an_error_naming_the_node() {
        let err = load(&rat("")).unwrap_err().to_string();
        assert!(
            err.contains("TWO_TAILED_RAT") && err.contains("RAND") && err.contains("lambda"),
            "{err}"
        );
    }

    #[test]
    fn a_weights_entry_of_the_wrong_length_or_for_a_fixed_node_is_an_error() {
        let short = format!("[monsters.TWO_TAILED_RAT.weights]\nRAND = [ {LAMBDA} ]");
        let err = load(&rat(&short)).unwrap_err().to_string();
        assert!(err.contains("4 branches but 1 weights"), "{err}");
        let fixed = format!("{RAT_WEIGHTS}\nSCRATCH_MOVE = [ {LAMBDA} ]");
        let err = load(&rat(&fixed)).unwrap_err().to_string();
        assert!(err.contains("not a random node"), "{err}");
        // A fixed random node (Leaf Slime S) takes none.
        let text = r#"verified_against = "v0.111.1"
[monsters.LEAF_SLIME_S]
source = "LeafSlimeS"
[monsters.LEAF_SLIME_S.weights]
RAND = [ { when = "can_summon", then = 1.0, otherwise = 1.0 } ]
[monsters.LEAF_SLIME_S.moves]
TACKLE_MOVE = [ { op = "attack", damage = "TackleDamage" } ]
GOOP_MOVE = [ { op = "apply_power", power = "FRAIL_POWER", amount = 1, to = "player" } ]
"#;
        let err = load(text).unwrap_err().to_string();
        assert!(err.contains("which has no lambda weight"), "{err}");
    }

    #[test]
    fn an_unknown_predicate_in_a_weight_is_an_error_not_a_guess() {
        let bad = RAT_WEIGHTS.replace("can_summon", "can_fly");
        assert!(load(&rat(&bad)).is_err());
    }

    #[test]
    fn set_flag_is_allowed_in_a_setup_and_needs_a_declared_flag() {
        let ok = nibbit_with_flag(
            r#"setup = [ { op = "set_flag", flag = "Counter", amount = "ButtDamage" } ]"#,
            NIBBIT_MOVES,
        );
        assert!(load(&ok).is_ok());
        let undeclared = nibbit(
            NIBBIT_MOVES,
            &format!(
                "{NIBBIT_COND}\nsetup = [ {{ op = \"set_flag\", flag = \"Nope\", amount = 1 }} ]"
            ),
        );
        let err = load(&undeclared).unwrap_err().to_string();
        assert!(err.contains("undeclared flag"), "{err}");
    }

    #[test]
    fn heal_and_spend_power_into_flag_check_their_numbers_and_powers() {
        let moves = r#"
BUTT_MOVE = [ { op = "heal", amount = "ButtDamage" }, { op = "spend_power_into_flag", power = "STRENGTH_POWER", flag = "Counter" } ]
SLICE_MOVE = [ { op = "block", amount = "SliceBlock" } ]
HISS_MOVE = [ { op = "block", amount = "SliceBlock" } ]
"#;
        assert!(load(&nibbit_with_flag("", moves)).is_ok());
        let bad_power = moves.replace("STRENGTH_POWER", "NOPE_POWER");
        assert!(load(&nibbit_with_flag("", &bad_power)).is_err());
        let bad_number = moves.replace("ButtDamage", "Nope");
        assert!(load(&nibbit_with_flag("", &bad_number)).is_err());
    }

    const FLAG_ATTACK_MOVES: &str = r#"
BUTT_MOVE = [ { op = "attack", damage = { flag = "Counter" } } ]
SLICE_MOVE = [ { op = "block", amount = "SliceBlock" } ]
HISS_MOVE = [ { op = "block", amount = "SliceBlock" } ]
"#;

    #[test]
    fn a_flag_damage_attack_needs_intent_damage() {
        let err = load(&nibbit_with_flag("", FLAG_ATTACK_MOVES))
            .unwrap_err()
            .to_string();
        assert!(err.contains("has no intent_damage"), "{err}");
        let db = load(&nibbit_with_flag(
            "intent_damage = { BUTT_MOVE = { flag = \"Counter\" } }",
            FLAG_ATTACK_MOVES,
        ))
        .unwrap();
        let program = db.program("NIBBIT").unwrap();
        assert!(program.intent_damage.contains_key("BUTT_MOVE"));
    }

    #[test]
    fn intent_damage_names_a_move_of_the_graph() {
        let err = load(&nibbit_with_flag(
            "intent_damage = { NOPE_MOVE = 5 }",
            NIBBIT_MOVES,
        ))
        .unwrap_err()
        .to_string();
        assert!(err.contains("not a move of the graph"), "{err}");
    }

    #[test]
    fn a_setup_may_not_change_a_flag() {
        for op in [
            r#"{ op = "add_flag", flag = "Counter", amount = 1 }"#,
            r#"{ op = "raise_shared_flag", flag = "Counter" }"#,
        ] {
            let text = nibbit_with_flag(&format!("setup = [ {op} ]"), NIBBIT_MOVES);
            let err = load(&text).unwrap_err().to_string();
            assert!(err.contains("setup may not change a flag"), "{err}");
        }
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn the_committed_monsters_toml_loads_against_the_committed_data() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let data = root.join("../data/v0.111.1");
        let monsters = MonsterDb::load(&data.join("monsters.json")).unwrap();
        let cards = CardDb::load(&data.join("cards.json")).unwrap();
        let powers = PowerDb::load(&data.join("powers.json")).unwrap();
        let db = MonsterEffectDb::load(
            &root.join("effects/monsters.toml"),
            &monsters,
            &cards,
            &powers,
        )
        .unwrap();
        assert_eq!(db.status("NIBBIT"), MonsterStatus::Simulated);
    }
}
