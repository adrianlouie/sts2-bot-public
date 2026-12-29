//! The combat core: piles, energy, drawing, discarding, exhausting and the turn loop.
//!
//! Sits at the centre of the simulator. It owns the five piles of one player, the player and the
//! enemies as creatures, and the seeded combat RNG streams, and steps through turns. With an
//! `EffectDb` a played card runs its effect program (`effect`, step 4.2a); without one it only
//! spends energy and moves to its result pile, which the 4.1 turn scripts rely on. A play is a
//! stack of frames so a card can stop to ask the player for a pick (`PlayOutcome::NeedsChoice`,
//! answered with `Combat::choose`) and carry on, and so a card can auto-play others (step 4.2c).
//! Cards can also make cards (step 4.2d): clones, random cards of the character's pool drawn on the
//! `combat_card_generation` stream, and a transform, with a free-this-turn cost kept by uid.
//! Powers (step 4.3a, `combat/hooks.rs`) change damage and block, hurt and heal at turn start and
//! wear off at the end of the enemy turn; five cards react to hooks (`combat/card_hooks.rs`), and a
//! card's cost is its base through local modifiers. Every power an Ironclad card applies acts (4.3b),
//! including the play count and the auto-play powers (4.3b3); the end of the player's turn is a
//! stack of frames too, so a Stampede auto-play can stop for a choice. Relics and potions (4.3d)
//! and monsters (4.4) plug in later: the enemy side's turn only clears its block and wears debuffs
//! off.
//!
//! One player is modelled. The game's `shuffle` stream belongs to the run, not the player
//! (`RunState.Rng.Shuffle`), so in multiplayer all players would share it.
//!
//! Rules are copied from the decompiled game (`MegaCrit.Sts2.Core.*`), cited per function.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use crate::card::{
    CardDb, CardDbError, CardIdx, CardInstance, CardType, Cost, Keyword, TargetType,
};
use crate::creature::Creature;
use crate::effect::{
    Amount, AnyHandChoice, Cond, EffectDb, GenPool, HandChoice, HandFilter, Op, PileChoice,
    Quantity, Target, calculated_extra_var,
};
use crate::enchantment::{Enchanted, EnchantmentDb, EnchantmentDbError, EnchantmentInstance};
use crate::monster::MonsterEffectDb;
use crate::pile::{MAX_HAND, Pile, PileKind};
use crate::potion::{PotionDb, PotionDbError, PotionEffectDb, PotionTarget, PotionUsage};
use crate::power::{PowerDb, PowerInstance};
use crate::relic::{RelicDb, RelicDbError, RelicInstance};
use crate::rng::{CombatRngs, Rng};
use card_hooks::CostMod;
pub use card_hooks::modelled_card_hooks;
use event_hooks::ResultPile;

mod card_hooks;
mod enchantment_hooks;
mod event_hooks;
mod hooks;
mod monster_hooks;
mod relic_hooks;

pub use monster_hooks::{MonsterSetupError, MonsterSpawn};

pub use hooks::ValueProp;

/// Cards drawn at the start of a turn (`CombatManager.baseHandDrawCount`, `CombatManager.cs:41`).
pub const BASE_HAND_DRAW: usize = 5;

/// Energy at the start of every turn for every character in v0.111.1 but two that are not
/// playable (`CharacterModel.MaxEnergy`, `CharacterModel.cs:97`). Pyre and Bread add to it.
pub const DEFAULT_MAX_ENERGY: u32 = 3;

/// The largest local cost [`Combat::match_shown_hand_costs`] tries to set.
const MAX_SHOWN_COST: i32 = 10;

/// One creature as a live state shows it, for [`Combat::resume_mid_fight`].
#[derive(Debug, Clone)]
pub struct CreatureState {
    /// Current HP.
    pub hp: u32,
    /// Maximum HP.
    pub max_hp: u32,
    /// Block.
    pub block: u32,
    /// Every power as `(id, amount)`, in the order the game holds them.
    pub powers: Vec<(String, i32)>,
}

/// What a live state shows of a fight in the player's play phase, for
/// [`Combat::resume_mid_fight`]. Piles are `(id, upgrade)`; the draw pile's order is not used.
#[derive(Debug, Clone)]
pub struct MidFight {
    /// `Battle.round`, which the sim also uses as its player turn count.
    pub round: u32,
    /// Energy left this turn.
    pub energy: u32,
    /// The player's maximum energy per turn, as the game shows it.
    pub max_energy: u32,
    /// The player.
    pub player: CreatureState,
    /// The enemies in the room, in the fight's enemy order.
    pub enemies: Vec<CreatureState>,
    /// The hand, in order.
    pub hand: Vec<(String, u8)>,
    /// The energy cost each hand card shows (`None` for X or no cost), in hand order; empty when
    /// the state does not show them. A card whose shown cost differs from the sim's gets a local
    /// cost modifier that makes them equal.
    pub hand_costs: Vec<Option<u32>>,
    /// The cards of the draw pile, in any order.
    pub draw: Vec<(String, u8)>,
    /// The discard pile, in order.
    pub discard: Vec<(String, u8)>,
    /// The exhaust pile, in order.
    pub exhaust: Vec<(String, u8)>,
}

/// Why a mid-fight state could not be put into a fight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MidFightError {
    /// A card id the card data lacks.
    UnknownCard(String),
    /// A power id the power data lacks.
    UnknownPower(String),
    /// The state shows another number of enemies than the fight was built with.
    EnemyCount {
        /// Enemies in the state.
        state: usize,
        /// Enemies in the fight.
        fight: usize,
    },
}

impl std::fmt::Display for MidFightError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MidFightError::UnknownCard(id) => write!(f, "unknown card {id}"),
            MidFightError::UnknownPower(id) => write!(f, "unknown power {id}"),
            MidFightError::EnemyCount { state, fight } => {
                write!(f, "the state has {state} enemies, the fight {fight}")
            }
        }
    }
}

impl std::error::Error for MidFightError {}

/// Where the player's turn is (`PlayerTurnPhase`, `PlayerTurnPhase.cs`). Unceasing Top reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnPhase {
    /// The enemy's turn, or no turn yet.
    None,
    /// The turn is starting: energy, hand draw and the start-of-turn hooks.
    Start,
    /// The start of the play-capable phase, before the player may act.
    AutoPrePlay,
    /// The player plays cards.
    Play,
    /// The turn is ending and the end-of-turn auto-plays run (Stampede, Howl from Beyond).
    AutoPostPlay,
    /// The turn-end hooks and the hand flush.
    End,
}

/// Whose turn it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The player acts.
    Player,
    /// The monsters act (a stub until step 4.4).
    Enemy,
}

/// Why a card could not be played or moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayError {
    /// It is not the player's turn.
    NotPlayerTurn,
    /// No card at that hand index.
    NotInHand,
    /// The card has the `Unplayable` keyword (`CardModel.CanPlay`).
    Unplayable,
    /// Another card in the fight forbids the play (`Hook.ShouldPlay`: Normality after three plays,
    /// Enthralled until it is played).
    BlockedByHook,
    /// The card is aimed at one enemy and no target was given.
    NeedsTarget,
    /// The target is not a living enemy, or the card takes no target.
    InvalidTarget,
    /// The card has no effect program yet (`EffectDb::status`), so playing it would be a guess.
    Unimplemented(String),
    /// A card asked the player to choose and the choice is still open ([`Combat::choose`]).
    ChoicePending,
    /// The pick is not one of the offered cards, or not exactly one card.
    InvalidChoice,
    /// [`Combat::choose`] was called with no choice open.
    NoChoicePending,
    /// No potion in that belt slot ([`Combat::use_potion`]).
    NoPotion,
    /// The potion cannot be used by hand (`PotionUsage::Automatic`: Fairy in a Bottle).
    NotUsable,
    /// The card costs more than the energy left.
    NotEnoughEnergy {
        /// What the card costs.
        cost: u32,
        /// What the player has.
        energy: u32,
    },
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayError::NotPlayerTurn => write!(f, "not the player's turn"),
            PlayError::NotInHand => write!(f, "no card at that hand index"),
            PlayError::Unplayable => write!(f, "the card is unplayable"),
            PlayError::BlockedByHook => write!(f, "another card stops this play"),
            PlayError::NeedsTarget => write!(f, "the card needs a target"),
            PlayError::InvalidTarget => write!(f, "not a valid target for this card"),
            PlayError::Unimplemented(id) => write!(f, "card {id} has no effect program"),
            PlayError::ChoicePending => write!(f, "a choice is waiting for an answer"),
            PlayError::InvalidChoice => write!(f, "not one of the offered cards"),
            PlayError::NoChoicePending => write!(f, "no choice is waiting"),
            PlayError::NoPotion => write!(f, "no potion in that slot"),
            PlayError::NotUsable => write!(f, "the potion cannot be used by hand"),
            PlayError::NotEnoughEnergy { cost, energy } => {
                write!(f, "card costs {cost} but only {energy} energy is left")
            }
        }
    }
}

impl std::error::Error for PlayError {}

/// Why a potion was not added to the belt (`PotionProcureFailureReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcureFailure {
    /// A relic vetoed it (Sozu).
    NotAllowed,
    /// Every slot holds a potion.
    TooFull,
}

/// What a play left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayOutcome {
    /// The card finished.
    Done,
    /// The card stopped to ask the player to pick a card; answer with [`Combat::choose`].
    NeedsChoice(Choice),
}

/// What a pending pick is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceKind {
    /// Exhaust a hand card (`CardSelectCmd.FromHand`: Brand, Burning Pact, upgraded True Grit).
    ExhaustFromHand,
    /// Upgrade a hand card (`CardSelectCmd.FromHandForUpgrade`: Armaments).
    UpgradeFromHand,
    /// Move a discard-pile card to the top of the draw pile (`CardSelectCmd.FromCombatPile`:
    /// Headbutt).
    DiscardToDrawTop,
    /// Discard any number of hand cards, none included, and draw as many (`CardSelectCmd.FromHandForDiscard`
    /// then `CardCmd.DiscardAndDraw`: Gambling Chip). The only kind that takes other than one pick.
    DiscardAndDrawFromHand,
    /// Add one of the cards the fight just generated to the hand, and drop the others
    /// (`CardSelectCmd.FromChooseACardScreen`: Toolbox). The cards are
    /// [`Combat::offered_cards`], held outside every pile until one is picked.
    ChooseGeneratedCard,
    /// Add one of the cards the potion just rolled to the hand, free this turn, or none
    /// (`FromChooseACardScreen(canSkip: true)`: Attack, Skill, Power and Colorless Potion). The
    /// cards are [`Combat::offered_cards`]; the answer is one card or an empty pick.
    ChooseFreeGeneratedCard,
    /// Move a discard-pile card to the hand, free this turn (`FromCombatPile` then
    /// `SetToFreeThisTurn` and `CardPileCmd.Add(Hand)`: Liquid Memories).
    DiscardToHandFree,
    /// Move a draw-pile card to the hand (`FromCombatPile` then `CardPileCmd.Add(Hand)`: Droplet of
    /// Precognition). The options are sorted by rarity and id, not in draw order.
    DrawToHand,
    /// A hand card costs 0 for the rest of the fight (`SetToFreeThisCombat`: Touch of Insanity).
    FreeThisCombatFromHand,
    /// Exhaust any number of hand cards (`FromHand` with `min 0`, `CardCmd.Exhaust`: Ashwater).
    ExhaustAnyFromHand,
    /// Move up to this many discard-pile cards to the hand, in the order picked (`FromCombatPile`
    /// with `min 0`, then `CardPileCmd.Add(Hand)`: Neow's Fury).
    DiscardUpToToHand(usize),
}

impl ChoiceKind {
    /// How many cards an answer holds: exactly one for most kinds, none or one when the player may
    /// skip, and any number for Gambling Chip's discard.
    fn pick_count(self) -> std::ops::RangeInclusive<usize> {
        match self {
            ChoiceKind::DiscardAndDrawFromHand | ChoiceKind::ExhaustAnyFromHand => 0..=usize::MAX,
            ChoiceKind::DiscardUpToToHand(most) => 0..=most,
            ChoiceKind::ChooseFreeGeneratedCard => 0..=1,
            _ => 1..=1,
        }
    }
}

impl Choice {
    /// Whether the answer holds at most one card, so that marking another card on the screen swaps
    /// the mark instead of adding one (the game's `NSimpleCardSelectScreen` with one pick).
    pub fn single_pick(&self) -> bool {
        *self.kind.pick_count().end() == 1
    }
}

/// A pick the player owes. A card's selection is of exactly one card, and the game does not ask when
/// there is only one candidate, so `options` holds two or more cards. A relic's selection can ask
/// about any number of cards (Gambling Chip) or one of a single offer (Toolbox).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// What the picked card undergoes.
    pub kind: ChoiceKind,
    /// The uids of the cards that may be picked, in pile order.
    pub options: Vec<u32>,
    /// The uid of the card that asks, or `None` when a relic or a potion asks.
    pub source: Option<u32>,
}

/// How the fight stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FightState {
    /// Both sides are alive.
    Ongoing,
    /// Every enemy is dead.
    Won,
    /// The player is dead.
    Lost,
}

/// One enemy at the start of a fight. Monsters with moves arrive in step 4.4; until then an
/// enemy is HP and block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnemySetup {
    /// Starting (and maximum) HP.
    pub hp: u32,
}

/// What a fight starts from.
#[derive(Debug, Clone)]
pub struct CombatSetup<'a> {
    /// `(card id, upgrade level)` in deck order.
    pub deck: &'a [(&'a str, u8)],
    /// The player's HP (and max HP).
    pub player_hp: u32,
    /// The enemies, in the game's slot order.
    pub enemies: Vec<EnemySetup>,
    /// The player character's card pool, e.g. `IRONCLAD_CARD_POOL`: what generation effects draw
    /// from (`Owner.Character.CardPool`), whatever pool the card that generates belongs to.
    pub card_pool: &'a str,
    /// Cards of that pool the profile has not unlocked yet (the game's epoch filter,
    /// `IroncladCardPool.FilterThroughEpochs`); they are never generated. Empty means everything is
    /// unlocked, which is what the bot's profile has (`unlock all`, settled by step 4.5c2).
    pub locked_cards: &'a [&'a str],
}

impl<'a> CombatSetup<'a> {
    /// A deck against one 1000 HP dummy, for tests that only care about cards. The player has the
    /// Ironclad's 80 HP.
    pub fn with_dummy_enemy(deck: &'a [(&'a str, u8)]) -> Self {
        CombatSetup {
            deck,
            player_hp: 80,
            enemies: vec![EnemySetup { hp: 1000 }],
            card_pool: "IRONCLAD_CARD_POOL",
            locked_cards: &[],
        }
    }
}

/// Who an op reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Player,
    Enemy(usize),
}

/// What a play is: a card, or a potion (`PotionModel.OnUse` runs the same ops as a card's
/// `OnPlay`). A potion has no uid, so the game gives its damage, block and powers no card source.
#[derive(Debug, Clone)]
enum PlaySource {
    /// A card from the hand, or auto-played.
    Card(CardInstance),
    /// A potion, by id.
    Potion(String),
}

/// What an op needs to know about the card being played, and what the play has done so far.
#[derive(Debug, Clone)]
struct PlayCtx {
    /// Which play this is, so block gained during it can be told from block gained in another
    /// (`CardPlay` identity in `UnmovablePower`).
    play_id: u32,
    /// What is being played: a card as it was when the play began (its vars and per-card state,
    /// Rampage's by uid, are read through it), or a potion.
    source: PlaySource,
    target: Option<usize>,
    ally_target: bool,
    /// The X of an X-cost card, 0 for any other.
    x: u32,
    /// `CardPlay.Resources.EnergyValue`: what the card costs (all the energy for an X card), also
    /// for an auto-play that spends none (`CardCmd.AutoPlay`, `GetAmountToSpend`). Intimidating
    /// Helmet reads it (`BeforeCardPlayed`); it is the same for every pass of a replay.
    energy_value: u32,
    /// Whether the last attack of this play killed a target (`AttackCommand.Results`).
    killed: bool,
    /// Cards this play has exhausted so far.
    exhausted: u32,
    /// Where the card goes when the play finishes, fixed when the play starts
    /// (`OnPlayWrapper`, `CardModel.cs:1879`); Havoc's `ExhaustOnNextPlay` is part of it.
    result: ResultPile,
    /// Which pass of the play this is, from 0 (`CardPlay.PlayIndex`).
    play_index: u32,
    /// How many passes the play has (`CardPlay.PlayCount`), fixed when the play starts.
    play_count: u32,
    /// Whether the card was auto-played (`CardPlay.IsAutoPlay`); Brilliant Scarf counts only the
    /// plays the player makes.
    auto: bool,
}

impl PlayCtx {
    /// The card of a card play. Ops that act on the card itself (Rampage's growth, Anger's clone)
    /// are loaded only from card programs, so a potion never reaches them.
    fn card(&self) -> &CardInstance {
        match &self.source {
            PlaySource::Card(card) => card,
            PlaySource::Potion(id) => unreachable!("potion {id} ran an op that needs a card"),
        }
    }

    /// The props of what a play deals or gains: a card's are `Move` (so Dexterity and Strength
    /// apply), a potion's are `Unpowered` alone (`BlockVar(12, ValueProp.Unpowered)`).
    fn props(&self) -> ValueProp {
        match &self.source {
            PlaySource::Card(_) => ValueProp::MOVE,
            PlaySource::Potion(_) => ValueProp::UNPOWERED,
        }
    }

    /// The uid that block, damage and powers cite as their `cardSource`; none for a potion.
    fn card_uid(&self) -> Option<u32> {
        match &self.source {
            PlaySource::Card(card) => Some(card.uid),
            PlaySource::Potion(_) => None,
        }
    }
}

/// A play that has not finished. The stack lets a card stop for a choice, or for the cards it
/// auto-plays, and carry on where it stopped.
#[derive(Debug, Clone)]
enum Frame {
    /// A card running its program; `pc` is the next op.
    Card { ctx: PlayCtx, pc: usize },
    /// A potion running its program (`PotionModel.OnUse`); `pc` is the next op.
    Potion { ctx: PlayCtx, pc: usize },
    /// Cards taken off the draw pile that still have to be auto-played, in order.
    Queue {
        cards: VecDeque<CardInstance>,
        force_exhaust: bool,
    },
    /// A step of ending the player's turn that can stop for a choice, because the cards it
    /// auto-plays can ask for one (`CombatManager.EndPlayerTurnPhaseOneInternal`).
    TurnEnd(TurnEndStep),
    /// A step of starting the player's turn that can stop for a choice, because a relic can ask
    /// (`Hook.BeforeHandDraw`, `Hook.AfterPlayerTurnStart`).
    TurnStart(TurnStartStep),
}

/// The steps of starting the player's turn that follow the energy reset, in the order they run
/// (`CombatManager.SetupPlayerTurn`). A step that stops for a choice goes back on the stack with
/// the relic to carry on from.
#[derive(Debug, Clone)]
enum TurnStartStep {
    /// `Hook.BeforeHandDraw` for the relics from this index of the held list on.
    BeforeHandDraw { next: usize },
    /// The hand draw and the powers' `AfterPlayerTurnStart`.
    HandDraw,
    /// `Hook.AfterPlayerTurnStart` for the relics from this index on.
    AfterTurnStart { next: usize },
    /// The late hooks and the side's start; then the fight may be decided, and the
    /// auto-pre-play phase starts (`Hook.AfterAutoPrePlayPhaseEntered`).
    Finish,
    /// The Imbued cards that still have to auto-play on the first turn, by uid
    /// (`Imbued.AfterAutoPrePlayPhaseEntered`).
    Imbued { uids: VecDeque<u32> },
    /// Whispering Earring's loop (`AfterAutoPrePlayPhaseEnteredLate`): Vakuu plays the first hand
    /// card that can be played, `played` cards in so far.
    Vakuu { played: u32 },
    /// The auto-pre-play phase is over, so the player may act (`PlayerTurnPhase.Play`).
    PlayPhase,
}

/// The most cards Vakuu plays in one turn (`WhisperingEarring.maxCardsToPlay`).
const VAKUU_MAX_PLAYS: u32 = 13;

/// What Vakuu fixes about an auto-play that `CardCmd.AutoPlay` would otherwise roll or capture:
/// the target, the X (captured when the energy was spent, `skipXCapture`) and the cost reported.
#[derive(Debug, Clone, Copy)]
struct VakuuPlay {
    target: Option<usize>,
    x: u32,
    energy_value: u32,
}

/// The steps of ending the player's turn, in the order they run
/// (`Hook.AfterAutoPostPlayPhaseEntered`, then the rest of the turn end).
#[derive(Debug, Clone)]
enum TurnEndStep {
    /// Stampede: `left` more random Attacks from the hand are auto-played.
    Stampede { left: i32 },
    /// Howl from Beyond: these exhaust-pile cards (a snapshot taken when the turn ended) are
    /// auto-played one after the other.
    Howls { uids: VecDeque<u32> },
    /// Everything after the post-play phase: the flush, the enemy side and the next turn's start.
    Finish,
}

/// What a top-level op did to the play.
enum Flow {
    /// Carry on with the next op.
    Next,
    /// Stop and ask the player.
    Ask(Choice),
    /// Stop and play these cards first.
    Auto(Frame),
}

/// Something that happened in the fight that a later card asks about. The game keeps the same
/// list (`CombatHistory`, `CombatHistoryEntry`); only the two kinds a card reads are kept here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryKind {
    /// The player lost HP past block (`DamageReceivedEntry` with `UnblockedDamage > 0`).
    PlayerLostHp,
    /// The player's card was exhausted (`CardExhaustedEntry`).
    CardExhausted,
    /// The play of any of the player's cards started, after `BeforeCardPlayed`
    /// (`CardPlayStartedEntry`; Normality counts them).
    CardPlayStarted,
    /// The play of one of the player's Attack cards started, after `BeforeCardPlayed`
    /// (`CardPlayStartedEntry`; Juggling counts them).
    AttackPlayStarted,
    /// The play of one of the player's Skill cards started, after `BeforeCardPlayed`
    /// (`CardPlayStartedEntry`; Smoggy reads it for a card that enters combat).
    SkillPlayStarted,
    /// The play of one of the player's Attack cards finished (`CardPlayFinishedEntry`).
    AttackPlayed,
    /// The play of any card the player played by hand finished, not an auto-play
    /// (`CardPlayFinishedEntry` with `!IsAutoPlay`; Pael's Eye reads it).
    ManualPlayFinished,
}

/// One entry of the combat history, stamped with the round and side it happened in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HistoryEntry {
    kind: HistoryKind,
    round: u32,
    side: Side,
    /// The player's turn number (`CombatHistoryEntry._playerTurnNumbers`), which History Course
    /// reads (`HappenedLastPlayerTurn`); the round number stays put in an extra turn.
    turn: u32,
    /// The card the entry is about, as it was when the entry was made (`CardPlay.Card`).
    card: Option<CardInstance>,
}

/// Block the player gained from a card play (`BlockGainedEntry` with a `CardPlay`), which Unmovable
/// counts. Block from a power or a relic has no card play and is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CardBlockGain {
    round: u32,
    /// The player turn number, which an extra turn moves while the round stays.
    turn: u32,
    side: Side,
    /// The play it came from ([`PlayCtx::play_id`]).
    play_id: u32,
}

/// The kind of room a fight is in. A few relics act in one kind only (Sling of Courage in an
/// Elite room, Pantograph before a Boss fight); the run sets it with [`Combat::with_room`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoomKind {
    /// An ordinary monster room, and the default.
    #[default]
    Monster,
    /// An Elite room (`RoomType.Elite`).
    Elite,
    /// A Boss room (`RoomType.Boss`).
    Boss,
}

/// The state of one fight.
#[derive(Debug, Clone)]
pub struct Combat {
    db: Arc<CardDb>,
    effects: Option<Arc<EffectDb>>,
    /// Power data; without it powers are stack counts and change nothing (`Combat::with_powers`).
    powers: Option<Arc<PowerDb>>,
    /// Relic data; without it held relics do nothing (`Combat::with_relics`).
    relic_db: Option<Arc<RelicDb>>,
    /// The programs of the monsters, once [`Combat::with_monsters`] ran.
    monster_fx: Option<Arc<MonsterEffectDb>>,
    /// A fielded monster per enemy, parallel to `enemies`; empty for a fight of dummies.
    monsters: Vec<Option<monster_hooks::MonsterSlot>>,
    /// The Ascension the monsters' numbers were read at (`Combat::with_monsters`).
    ascension: u8,
    /// The enchantment data, once [`Combat::with_enchantments`] ran.
    enchantment_db: Option<Arc<EnchantmentDb>>,
    /// The enchantment each enchanted card holds, by uid (`CardModel.Enchantment`). A side table
    /// like `cost_mods`, because `CardInstance` gains no field; a clone keeps its entry.
    enchantments: BTreeMap<u32, EnchantmentInstance>,
    /// The affliction each afflicted card holds, by uid (`CardModel.Affliction`): a side table like
    /// `enchantments`; a clone keeps its entry and a transformed card loses it. Only Entangled
    /// (Tangled's) exists so far.
    afflictions: BTreeMap<u32, card_hooks::Affliction>,
    /// The potion data and the programs of the potions the sim can drink, set by
    /// [`Combat::with_potions`].
    potion_db: Option<Arc<PotionDb>>,
    potion_fx: Option<Arc<PotionEffectDb>>,
    /// The character's potion pool and the potions of it the profile has not unlocked, which random
    /// potion generation reads (`Combat::with_potion_pool`).
    potion_pool: String,
    locked_potions: Vec<String>,
    /// What a random potion roll draws from, in the game's order; `None` when the data has no
    /// `pool_index` (an older dump) or no potion data was given.
    potion_options: Option<Arc<[String]>>,
    /// How many ops are running (`IsExecutingCardOrPotionEffect`): the empty-hand check waits
    /// while any is.
    running_ops: u32,
    /// The potion belt: one entry per slot, `None` for an empty one (`Player._potionSlots`). Empty
    /// without [`Combat::with_potions`], so no potion can be held.
    belt: Vec<Option<String>>,
    /// The relics the player holds, in the order obtained, with their cross-fight state.
    relics: Vec<RelicInstance>,
    /// The kind of room the fight is in (`Combat::with_room`).
    room: RoomKind,
    /// Cards of the character's pool the profile has not unlocked, as the generation pools filter.
    locked: Vec<CardIdx>,
    /// The colorless cards Toolbox draws from, built by `with_relics` when it is held.
    colorless_pool: Arc<[CardIdx]>,
    /// Dazed, resolved by `with_relics` when Tea of Discourtesy or Blessed Antler is held.
    dazed: Option<CardIdx>,
    /// Soot, added to the draw pile by Biiig Hug at every shuffle.
    soot: Option<CardIdx>,
    /// Luminesce, resolved when Radiant Pearl is held (`RadiantPearl.BeforeHandDraw`).
    luminesce: Option<CardIdx>,
    /// The player's gold, which only Seal of Gold spends in a fight (`Combat::with_gold`).
    gold: u32,
    /// Whether the room is one Fur Coat marked (`Combat::with_marked_room`).
    marked_room: bool,
    /// The cards a relic generated and offered, waiting for a pick (`ChoiceKind::ChooseGeneratedCard`).
    offered: Vec<CardInstance>,
    /// The fight-start relic hooks have run (`Combat::start_turn`).
    combat_started: bool,
    /// `CombatManager.IsInProgress`: false while each creature's `AfterAddedToRoom` runs, true from
    /// then on (`CombatManager.cs:586-592`). `CreatureCmd.GainBlock` returns on `IsOverOrEnding`,
    /// which is `!IsInProgress` (`CreatureCmd.cs:670`, `CombatManager.cs:222`), so a Block a
    /// monster's setup gains (Cubex Construct's 13) never lands.
    in_progress: bool,
    /// The fight was decided and its end-of-combat hooks have run (`Combat::settle`).
    combat_ended: bool,
    /// Per-fight relic memory that no run keeps: Centennial Puzzle and Ruined Helmet used, Red
    /// Skull's Strength on, Demon Tongue triggered this turn.
    relic_used: BTreeSet<&'static str>,
    /// The Attack card whose damage Gigantification has locked onto while its attack runs
    /// (`GigantificationPower.Data.commandToModify`); none outside an attack.
    gigantified: Option<u32>,
    /// Per-fight relic counts: HP lost since the player's turn started (Beating Remnant).
    relic_counters: BTreeMap<&'static str, i32>,
    draw: Pile,
    hand: Pile,
    discard: Pile,
    exhaust: Pile,
    play: Pile,
    energy: u32,
    max_energy: u32,
    player: Creature,
    enemies: Vec<Creature>,
    /// The indices of the enemies in the room, in the game's `CombatState.Enemies` order: the
    /// encounter's slot order once monsters are fielded (`SortEnemiesBySlotName`), else position.
    /// `enemies` is append-only so an index never changes (`PowerInstance::applier`, a play's
    /// target and the bot's calls all hold one); a monster that leaves the fight drops out of this
    /// list but keeps its place there. Every loop that the game runs over `Enemies` runs over this.
    enemy_order: Vec<usize>,
    /// Gold a monster stole this fight (`ThieveryPower.Steal`, `PlayerCmd.LoseGold` with
    /// `GoldLossType.Stolen`), which run step 6.2 turns into the lost gold and the gold reward.
    gold_stolen: u32,
    /// Gold a killed monster handed back (`HeistPower.BeforeDeath`), as an extra reward: it is not
    /// added to `gold` here, because the game pays it after the fight.
    gold_returned: u32,
    /// The enemies that left alive (`CreatureCmd.Escape`, `CombatState.EscapedCreatures`), in the
    /// order they left. They keep their place in `enemies`, leave `enemy_order`, and never died.
    escaped: Vec<usize>,
    /// `EncounterModel.Slots`, set by `with_encounter_slots`.
    encounter_slots: Vec<String>,
    turn: u32,
    round: u32,
    side: Side,
    phase: TurnPhase,
    rngs: CombatRngs,
    last_x: u32,
    next_uid: u32,
    history: Vec<HistoryEntry>,
    /// Block gained from card plays, in order (`CombatHistory.BlockGained`).
    block_gains: Vec<CardBlockGain>,
    /// The id the next play gets ([`PlayCtx::play_id`]).
    next_play_id: u32,
    /// Per-card growth of a var, by (card uid, var name): Rampage's damage.
    card_bonus: BTreeMap<(u32, String), f64>,
    /// Local cost modifiers by card uid, in the order they were added (`card_hooks`). A side table
    /// so `CardInstance`, which the reshuffle sorts, gains no field.
    cost_mods: BTreeMap<u32, Vec<CostMod>>,
    /// Keywords a card gained in this fight, by uid (`CardCmd.ApplyKeyword`, Ghost Seed's
    /// Ethereal). A side table like `cost_mods`, because `CardInstance` gains no field; a clone
    /// keeps them (`CardModel.DeepCloneFields` copies the local keywords).
    added_keywords: BTreeMap<u32, Vec<Keyword>>,
    /// The uids of dupes (`CardModel.IsDupe`): copies made to be played once, which leave combat
    /// instead of going to a pile and are not copied again. History Course makes them.
    dupes: BTreeSet<u32>,
    /// `CardModel.BaseReplayCount` by uid: how many extra times a card plays (Soldier's Stew). A side
    /// table like `cost_mods`, because `CardInstance` gains no field; a clone keeps it.
    replay_bonus: BTreeMap<u32, u32>,
    /// Whether Vakuu is playing the turn, so a card's choices are answered with the first options
    /// (`VakuuCardSelector`, pushed by `WhisperingEarring` for the length of its loop).
    vakuu: bool,
    /// What generation effects draw from, in the game's draw order (`CardDb::generation_pool`).
    generation_pool: Arc<[CardIdx]>,
    /// Plays in progress, innermost last. Empty unless a play is waiting for a choice.
    stack: Vec<Frame>,
    /// The choice the top frame waits for.
    pending: Option<Choice>,
    /// Ids of cards an auto-play reached that have no effect program, so they moved to their result
    /// pile unplayed. Non-empty means the fight left the modelled rules.
    unmodelled: Vec<String>,
    /// How many cards each Regret in the hand counted when the turn began to end, by card uid
    /// (`Regret.BeforeSideTurnEnd`); read and cleared when its turn-end effect runs.
    regret_counts: BTreeMap<u32, i32>,
}

impl Combat {
    /// Starts a fight: clones the deck into the draw pile in deck order, then shuffles it with the
    /// run's `shuffle` stream, without sorting first, so the result depends on deck order
    /// (`Player.PopulateCombatState`, `Player.cs:806-815`; `CardPile.RandomizeOrderInternal`,
    /// `CardPile.cs:75-80`). Call [`Combat::start_turn`] to begin turn 1.
    ///
    /// The deck is `setup.deck`; an unknown card id, locked card or card pool is an error naming it,
    /// and so is data without the pool order generation needs (`CardDb::generation_pool`).
    pub fn new(
        db: Arc<CardDb>,
        setup: CombatSetup<'_>,
        mut rngs: CombatRngs,
    ) -> Result<Self, CardDbError> {
        let locked = setup
            .locked_cards
            .iter()
            .map(|id| db.idx(id))
            .collect::<Result<Vec<_>, _>>()?;
        let generation_pool: Arc<[CardIdx]> = db.generation_pool(setup.card_pool, &locked)?.into();
        let mut draw = Pile::new();
        for (uid, (id, upgrade)) in setup.deck.iter().enumerate() {
            draw.push_bottom(CardInstance {
                def: db.idx(id)?,
                upgrade: *upgrade,
                uid: uid as u32,
            });
        }
        rngs.shuffle.unstable_shuffle(draw.cards_mut());
        Ok(Combat {
            db,
            effects: None,
            monster_fx: None,
            monsters: Vec::new(),
            ascension: 0,
            powers: None,
            relic_db: None,
            enchantment_db: None,
            enchantments: BTreeMap::new(),
            afflictions: BTreeMap::new(),
            potion_pool: "IRONCLAD_POTION_POOL".to_string(),
            locked_potions: Vec::new(),
            potion_options: None,
            running_ops: 0,
            potion_db: None,
            potion_fx: None,
            belt: Vec::new(),
            relics: Vec::new(),
            room: RoomKind::Monster,
            locked,
            colorless_pool: Arc::from([]),
            offered: Vec::new(),
            combat_started: false,
            in_progress: false,
            combat_ended: false,
            dazed: None,
            soot: None,
            luminesce: None,
            gold: 0,
            marked_room: false,
            relic_used: BTreeSet::new(),
            gigantified: None,
            relic_counters: BTreeMap::new(),
            draw,
            hand: Pile::new(),
            discard: Pile::new(),
            exhaust: Pile::new(),
            play: Pile::new(),
            energy: 0,
            max_energy: DEFAULT_MAX_ENERGY,
            player: Creature::new(setup.player_hp),
            enemies: setup.enemies.iter().map(|e| Creature::new(e.hp)).collect(),
            enemy_order: (0..setup.enemies.len()).collect(),
            gold_stolen: 0,
            gold_returned: 0,
            escaped: Vec::new(),
            encounter_slots: Vec::new(),
            turn: 1,
            round: 1,
            side: Side::Player,
            phase: TurnPhase::None,
            rngs,
            last_x: 0,
            next_uid: setup.deck.len() as u32,
            history: Vec::new(),
            block_gains: Vec::new(),
            next_play_id: 0,
            card_bonus: BTreeMap::new(),
            cost_mods: BTreeMap::new(),
            replay_bonus: BTreeMap::new(),
            added_keywords: BTreeMap::new(),
            dupes: BTreeSet::new(),
            vakuu: false,
            generation_pool,
            stack: Vec::new(),
            pending: None,
            unmodelled: Vec::new(),
            regret_counts: BTreeMap::new(),
        })
    }

    /// Gives the fight its card effects. Without them a played card only spends energy and moves
    /// to its result pile, which is what the turn-loop scripts of step 4.1 rely on.
    pub fn with_effects(mut self, effects: Arc<EffectDb>) -> Self {
        self.effects = Some(effects);
        self
    }

    /// Sets which potions random generation draws from: the character's pool (default
    /// `IRONCLAD_POTION_POOL`) and the potions of it the profile has not unlocked (the epoch filter,
    /// `IroncladPotionPool.GetUnlockedPotions`; default none; the bot's profile ran `unlock all`). Call before [`Combat::with_potions`].
    pub fn with_potion_pool(mut self, pool: &str, locked: &[&str]) -> Self {
        self.potion_pool = pool.to_string();
        self.locked_potions = locked.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Gives the fight its potion belt: one entry per slot, `None` for an empty slot (3 slots in
    /// a new run, `Player.initialMaxPotionSlotCount`). Call after [`Combat::with_powers`] and before
    /// [`Combat::with_relics`]: an id the data lacks, or a power a program applies that the power
    /// data lacks, is an error here, not a silent skip in the middle of a fight.
    pub fn with_potions(
        mut self,
        db: Arc<PotionDb>,
        fx: Arc<PotionEffectDb>,
        slots: Vec<Option<String>>,
    ) -> Result<Self, PotionDbError> {
        for id in slots.iter().flatten() {
            db.get(id)?;
        }
        for power in fx.referenced_powers() {
            match &self.powers {
                Some(powers) => powers
                    .get(&power)
                    .map(drop)
                    .map_err(|e| PotionDbError::Parse(e.to_string()))?,
                None => {
                    return Err(PotionDbError::Parse(format!(
                        "a potion applies {power} but the fight has no power data"
                    )));
                }
            }
        }
        let locked: Vec<&str> = self.locked_potions.iter().map(String::as_str).collect();
        self.potion_options = match db.generation_options(&self.potion_pool, &locked) {
            Ok(options) => Some(options.into()),
            // An older dump: only a fight that generates potions needs the order.
            Err(PotionDbError::MissingPoolOrder(_)) => None,
            Err(e) => return Err(e),
        };
        if self.potion_options.is_none() && slots.iter().flatten().any(|id| id == "ENTROPIC_BREW") {
            return Err(PotionDbError::MissingPoolOrder("ENTROPIC_BREW".to_string()));
        }
        self.potion_db = Some(db);
        self.potion_fx = Some(fx);
        self.belt = slots;
        Ok(self)
    }

    /// The potion belt, one entry per slot.
    pub fn belt(&self) -> &[Option<String>] {
        &self.belt
    }

    /// Gives the fight the relics the player holds, in the order obtained. Call after
    /// [`Combat::with_powers`]: an id the data lacks, or a power a relic applies that the power
    /// data lacks, is an error here, not a silent skip in the middle of a fight.
    pub fn with_relics(
        mut self,
        db: Arc<RelicDb>,
        held: Vec<RelicInstance>,
    ) -> Result<Self, RelicDbError> {
        for relic in &held {
            db.get(&relic.id)?;
            for power in relic_hooks::relic_powers(&relic.id) {
                match &self.powers {
                    Some(powers) => powers.get(power).map(drop).map_err(RelicDbError::Power)?,
                    None => {
                        return Err(RelicDbError::Power(
                            crate::power::PowerDbError::UnknownPower((*power).to_string()),
                        ));
                    }
                }
            }
        }
        if held.iter().any(|r| r.id == "TOOLBOX") {
            // `Toolbox.BeforeHandDraw`: the colorless pool's unlocked cards, filtered for combat.
            self.colorless_pool = self
                .db
                .generation_pool("COLORLESS_CARD_POOL", &self.locked)
                .map_err(RelicDbError::Cards)?
                .into();
        }
        if held
            .iter()
            .any(|r| r.id == "TEA_OF_DISCOURTESY" || r.id == "BLESSED_ANTLER")
        {
            // Both add Dazed to the draw pile (`CardPileCmd.AddToCombatAndPreview<Dazed>`).
            self.dazed = Some(self.db.idx("DAZED").map_err(RelicDbError::Cards)?);
        }
        if held.iter().any(|r| r.id == "PETRIFIED_TOAD") {
            // `PetrifiedToad.BeforeCombatStartLate` procures the Potion-Shaped Rock.
            let rock = self.potion_db.as_ref().map_or_else(
                || {
                    Err(PotionDbError::UnknownPotion(
                        "POTION_SHAPED_ROCK".to_string(),
                    ))
                },
                |db| db.get("POTION_SHAPED_ROCK").map(drop),
            );
            rock.map_err(RelicDbError::Potions)?;
        }
        if held.iter().any(|r| r.id == "DELICATE_FROND") && self.potion_options.is_none() {
            // `DelicateFrond.BeforeCombatStart` rolls potions in pool order; without the order (an
            // older dump) or without potion data the fight could not roll them.
            return Err(RelicDbError::Potions(PotionDbError::MissingPoolOrder(
                "DELICATE_FROND".to_string(),
            )));
        }
        if held.iter().any(|r| r.id == "BIIIG_HUG") {
            self.soot = Some(self.db.idx("SOOT").map_err(RelicDbError::Cards)?);
        }
        if held.iter().any(|r| r.id == "RADIANT_PEARL") {
            self.luminesce = Some(self.db.idx("LUMINESCE").map_err(RelicDbError::Cards)?);
        }
        self.relic_db = Some(db);
        self.relics = held;
        Ok(self)
    }

    /// Gives the fight the enchantments of the deck's cards. Call after [`Combat::with_powers`]
    /// (Inky's Weak must be in the power data) and before the first turn: the fight's cards are
    /// clones of the deck's, so every enchantment starts with fresh state. An unknown id, a uid that
    /// is not a deck card and two enchantments on one card are errors here, not silent skips.
    pub fn with_enchantments(
        mut self,
        db: Arc<EnchantmentDb>,
        enchanted: &[Enchanted],
    ) -> Result<Self, EnchantmentDbError> {
        let deck: BTreeSet<u32> = self.cards_in_combat().iter().map(|c| c.uid).collect();
        let mut table = BTreeMap::new();
        for e in enchanted {
            db.get(&e.id)?;
            if !deck.contains(&e.uid) {
                return Err(EnchantmentDbError::NotInDeck(e.uid));
            }
            let instance = EnchantmentInstance {
                id: e.id.clone(),
                amount: e.amount,
                disabled: false,
                extra: 0,
            };
            if table.insert(e.uid, instance).is_some() {
                return Err(EnchantmentDbError::Duplicate(e.uid));
            }
        }
        if enchanted.iter().any(|e| e.id == "INKY") {
            // `Inky.OnPlay` applies Weak: a missing power is an error here, not mid-fight.
            let weak = match &self.powers {
                Some(powers) => powers.get("WEAK_POWER").map(drop),
                None => Err(crate::power::PowerDbError::UnknownPower(
                    "WEAK_POWER".to_string(),
                )),
            };
            weak.map_err(EnchantmentDbError::Power)?;
        }
        self.enchantment_db = Some(db);
        self.enchantments = table;
        Ok(self)
    }

    /// The enchantment the card with this uid holds, with its state in this fight, if any.
    pub fn enchantment(&self, uid: u32) -> Option<&EnchantmentInstance> {
        self.enchantments.get(&uid)
    }

    /// The cards a relic generated and is offering, in offer order; empty unless a
    /// [`ChoiceKind::ChooseGeneratedCard`] is pending. Their uids are the choice's options.
    pub fn offered_cards(&self) -> &[CardInstance] {
        &self.offered
    }

    /// Sets the kind of room the fight is in; the default is a monster room.
    pub fn with_room(mut self, room: RoomKind) -> Self {
        self.room = room;
        self
    }

    /// Sets the player's gold. Seal of Gold pays gold for energy each turn, so a fight that holds it
    /// needs the run's gold; the default is 0.
    pub fn with_gold(mut self, gold: u32) -> Self {
        self.gold = gold;
        self
    }

    /// The player's gold, for the run to carry out of the fight.
    pub fn gold(&self) -> u32 {
        self.gold
    }

    /// The gold monsters stole this fight (`GoldLossType.Stolen`). It is already out of
    /// [`Combat::gold`].
    pub fn gold_stolen(&self) -> u32 {
        self.gold_stolen
    }

    /// The gold killed monsters handed back (`HeistPower.BeforeDeath`), an extra reward the run
    /// pays after the fight; [`Combat::gold`] does not include it.
    pub fn gold_returned(&self) -> u32 {
        self.gold_returned
    }

    /// Marks the room as one of Fur Coat's: its enemies start at 1 HP. Run step 6.2 decides this
    /// from the relic's saved map coordinates (`FurCoat.GetMarkedCoords`).
    pub fn with_marked_room(mut self, marked: bool) -> Self {
        self.marked_room = marked;
        self
    }

    /// The relics the player holds with their counters, for the run to carry to the next fight.
    pub fn relics(&self) -> &[RelicInstance] {
        &self.relics
    }

    /// Won once no primary enemy is alive, lost once the player is. A minion (`MINION_POWER`,
    /// `OwnerIsSecondaryEnemy`) does not keep the fight going (`CombatManager.IsCombatEnding`,
    /// `:417-436`); the death of the last primary kills the minions anyway
    /// (`Combat::enemy_leaves_room`). A creature in the room holding `SURPRISE_POWER` or
    /// `INFESTED_POWER` keeps it going too (`Hook.ShouldStopCombatFromEnding`,
    /// `SurprisePower.ShouldStopCombatFromEnding`, `InfestedPower.ShouldStopCombatFromEnding`): the
    /// Merc's death is not the end while its gremlins are still to come, nor the Phrog's while its
    /// Wrigglers are.
    pub fn state(&self) -> FightState {
        if self.player.is_dead() {
            FightState::Lost
        } else if self
            .enemy_order
            .iter()
            .all(|&i| self.enemies[i].is_dead() || self.enemies[i].power(hooks::id::MINION) > 0)
            && !self.enemy_order.iter().any(|&i| {
                hooks::STOPS_COMBAT_ENDING
                    .iter()
                    .any(|p| self.enemies[i].power(p) > 0)
            })
        {
            FightState::Won
        } else {
            FightState::Ongoing
        }
    }

    /// The card database this fight reads.
    pub fn db(&self) -> &CardDb {
        &self.db
    }

    /// One of the five piles.
    pub fn pile(&self, kind: PileKind) -> &Pile {
        match kind {
            PileKind::Draw => &self.draw,
            PileKind::Hand => &self.hand,
            PileKind::Discard => &self.discard,
            PileKind::Exhaust => &self.exhaust,
            PileKind::Play => &self.play,
        }
    }

    /// The game ids of a pile's cards, top first. Handy for tests and logs.
    pub fn pile_ids(&self, kind: PileKind) -> Vec<&str> {
        self.pile(kind)
            .cards()
            .iter()
            .map(|c| self.db.def(c.def).id.as_str())
            .collect()
    }

    /// Energy left this turn.
    pub fn energy(&self) -> u32 {
        self.energy
    }

    /// The player's block.
    pub fn block(&self) -> u32 {
        self.player.block
    }

    /// The player.
    pub fn player(&self) -> &Creature {
        &self.player
    }

    /// Every enemy that has been in the fight, by a stable index (a monster added mid-fight is
    /// appended; one that died or left stays at its place). `Combat::enemy_order` is the game's
    /// `Enemies`: the ones in the room, in slot order.
    pub fn enemies(&self) -> &[Creature] {
        &self.enemies
    }

    /// Fixture access for tests: the player, to set up HP or powers before a scenario.
    pub fn player_mut(&mut self) -> &mut Creature {
        &mut self.player
    }

    /// Fixture access for tests: the enemies, to set up HP or powers before a scenario.
    pub fn enemies_mut(&mut self) -> &mut [Creature] {
        &mut self.enemies
    }

    /// Sets the energy left this turn, for fixtures that need a particular amount.
    pub fn set_energy(&mut self, energy: u32) {
        self.energy = energy;
    }

    /// Rebuilds the fight as a live state shows it, in the middle of the player's play phase
    /// (plan step 4.6b). Call on a fight built with the relics, powers and monsters it has, before
    /// anything is played: it replaces the piles, the creatures' numbers, the energy and the round,
    /// and marks the fight as started so no start-of-fight hook runs again.
    ///
    /// The hand, discard and exhaust piles keep the order given. The draw pile is the hidden part:
    /// only its cards are known, so they are sorted by `(id, upgrade)` and shuffled on this fight's
    /// own `shuffle` stream, which makes the order a function of the caller's seed and never of the
    /// game's. Cards get fresh uids. Powers keep the order given and are plain stack counts: the
    /// per-power state a state does not show (`counter`, `skip_next_tick`, `applier`) starts at its
    /// default, as does the per-fight state of relics, cards and monsters.
    ///
    /// An unknown card or power is an error naming it, and so is a state with another number of
    /// enemies than the fight has.
    pub fn resume_mid_fight(&mut self, mid: &MidFight) -> Result<(), MidFightError> {
        if mid.enemies.len() != self.enemies.len() {
            return Err(MidFightError::EnemyCount {
                state: mid.enemies.len(),
                fight: self.enemies.len(),
            });
        }
        let mut next_uid = 0u32;
        let mut build =
            |db: &CardDb, cards: &[(String, u8)]| -> Result<Vec<CardInstance>, MidFightError> {
                cards
                    .iter()
                    .map(|(id, upgrade)| {
                        let def = db
                            .idx(id)
                            .map_err(|_| MidFightError::UnknownCard(id.clone()))?;
                        next_uid += 1;
                        Ok(CardInstance {
                            def,
                            upgrade: *upgrade,
                            uid: next_uid - 1,
                        })
                    })
                    .collect()
            };
        let hand = build(&self.db, &mid.hand)?;
        let mut sorted_draw = mid.draw.clone();
        sorted_draw.sort();
        let mut draw = build(&self.db, &sorted_draw)?;
        let discard = build(&self.db, &mid.discard)?;
        let exhaust = build(&self.db, &mid.exhaust)?;
        self.rngs.shuffle.unstable_shuffle(&mut draw);
        let powers_of = |state: &CreatureState| -> Result<Vec<PowerInstance>, MidFightError> {
            state
                .powers
                .iter()
                .map(|(id, amount)| {
                    if let Some(db) = &self.powers {
                        db.get(id)
                            .map_err(|_| MidFightError::UnknownPower(id.clone()))?;
                    }
                    Ok(PowerInstance {
                        id: id.clone(),
                        amount: *amount,
                        skip_next_tick: false,
                        self_damage: 0,
                        counter: 0,
                        pending_strength: Default::default(),
                        applier: None,
                    })
                })
                .collect()
        };
        let player_powers = powers_of(&mid.player)?;
        let enemy_powers = mid
            .enemies
            .iter()
            .map(powers_of)
            .collect::<Result<Vec<_>, _>>()?;
        for (pile, cards) in [
            (&mut self.hand, hand),
            (&mut self.draw, draw),
            (&mut self.discard, discard),
            (&mut self.exhaust, exhaust),
            (&mut self.play, Vec::new()),
        ] {
            *pile = Pile::new();
            for card in cards {
                pile.push_bottom(card);
            }
        }
        self.next_uid = next_uid;
        for (creature, state, powers) in
            std::iter::once((&mut self.player, &mid.player, player_powers)).chain(
                self.enemies
                    .iter_mut()
                    .zip(&mid.enemies)
                    .zip(enemy_powers)
                    .map(|((c, s), p)| (c, s, p)),
            )
        {
            creature.hp = state.hp;
            creature.max_hp = state.max_hp;
            creature.block = state.block;
            creature.powers = powers;
        }
        self.round = mid.round;
        self.turn = mid.round;
        self.side = Side::Player;
        self.phase = TurnPhase::Play;
        self.combat_started = true;
        self.in_progress = true;
        self.stack.clear();
        self.pending = None;
        self.energy = mid.energy;
        // The state's maximum counts what powers and relics add, so the base is what is left.
        let bonus = self.max_energy() - self.max_energy;
        self.max_energy = mid.max_energy.saturating_sub(bonus);
        self.match_shown_hand_costs(&mid.hand_costs);
        Ok(())
    }

    /// Gives each hand card whose shown cost differs from the sim's the local cost modifier that
    /// makes them equal (`LocalCostModifier`), because a state shows a cost the sim cannot derive
    /// (a card made free for the turn, a Snecko roll). The modifier is a `Set` that wears off at
    /// the end of the turn: a state does not say how long it lasts, and most such effects are
    /// this turn's. The set value is searched for, because powers and relics change the cost
    /// after the local modifiers.
    fn match_shown_hand_costs(&mut self, shown: &[Option<u32>]) {
        if shown.len() != self.hand.len() {
            return;
        }
        let cards: Vec<CardInstance> = self.hand.cards().to_vec();
        for (card, shown) in cards.iter().zip(shown) {
            let (Some(shown), Cost::Energy(sim)) = (*shown, self.cost(card)) else {
                continue;
            };
            if sim == shown {
                continue;
            }
            for set in 0..=MAX_SHOWN_COST {
                let modifier = CostMod {
                    kind: card_hooks::CostKind::Set,
                    amount: set,
                    end_of_turn: true,
                    when_played: false,
                };
                self.add_cost_mod(card.uid, modifier);
                if self.cost(card) == Cost::Energy(shown) {
                    break;
                }
                if let Some(mods) = self.cost_mods.get_mut(&card.uid) {
                    mods.pop();
                }
            }
        }
    }

    /// Replaces the `targets` stream, for tests that pin random targeting to game vectors.
    pub fn set_targets_rng(&mut self, rng: Rng) {
        self.rngs.targets = rng;
    }

    /// Replaces the `card_selection` stream, for tests that pin random pile picks to game vectors.
    pub fn set_card_selection_rng(&mut self, rng: Rng) {
        self.rngs.card_selection = rng;
    }

    /// Fixture access for tests: replaces a pile with `cards`, top first.
    pub fn replace_pile(&mut self, kind: PileKind, cards: Vec<CardInstance>) {
        let pile = match kind {
            PileKind::Draw => &mut self.draw,
            PileKind::Hand => &mut self.hand,
            PileKind::Discard => &mut self.discard,
            PileKind::Exhaust => &mut self.exhaust,
            PileKind::Play => &mut self.play,
        };
        *pile = Pile::new();
        for card in cards {
            pile.push_bottom(card);
        }
    }

    /// The choice a play is waiting for, if any.
    pub fn pending_choice(&self) -> Option<&Choice> {
        self.pending.as_ref()
    }

    /// Ids of cards that an auto-play moved to their result pile because the sim has no effect
    /// program for them. A search should treat a fight where this is not empty as unreliable.
    pub fn unmodelled(&self) -> &[String] {
        &self.unmodelled
    }

    /// Turn number of the player (1 on the first turn).
    pub fn turn(&self) -> u32 {
        self.turn
    }

    /// Round number (1 on the first round).
    pub fn round(&self) -> u32 {
        self.round
    }

    /// Whose turn it is.
    pub fn side(&self) -> Side {
        self.side
    }

    /// The X an X-cost card was last played with (`CapturedXValue`).
    pub fn last_x(&self) -> u32 {
        self.last_x
    }

    /// The shuffle stream, to compare its position in tests.
    pub fn shuffle_rng(&self) -> &Rng {
        &self.rngs.shuffle
    }

    /// The `combat_card_generation` stream, to compare its position in tests.
    pub fn card_generation_rng(&self) -> &Rng {
        &self.rngs.card_generation
    }

    /// The stream monsters roll their moves on (`monster_ai`), for tests that mirror a draw.
    pub fn monster_ai_rng(&self) -> &Rng {
        &self.rngs.monster_ai
    }

    /// The stream unique monster HP is drawn on (`niche`), for tests that mirror a draw.
    pub fn niche_rng(&self) -> &Rng {
        &self.rngs.niche
    }

    /// The `combat_potion_generation` stream, so a test can mirror a roll.
    pub fn potion_generation_rng(&self) -> &Rng {
        &self.rngs.potion_generation
    }

    /// Adds block to the player.
    pub fn gain_block(&mut self, amount: u32) {
        self.player.gain_block(amount);
    }

    /// Creates a new card that belongs to this fight, for cards generated in combat.
    pub fn make_card(&mut self, id: &str, upgrade: u8) -> Result<CardInstance, CardDbError> {
        let def: CardIdx = self.db.idx(id)?;
        Ok(self.new_instance(def, upgrade))
    }

    /// A new copy of a card with the next free uid.
    fn new_instance(&mut self, def: CardIdx, upgrade: u8) -> CardInstance {
        let uid = self.next_uid;
        self.next_uid += 1;
        CardInstance { def, upgrade, uid }
    }

    /// What the card costs to play now: its base cost through its local modifiers, never below 0
    /// (`CardEnergyCost.GetWithModifiers`, `CardEnergyCost.cs:94-120`). An X-cost card still
    /// spends all the energy, and a card with no cost has none to change.
    pub fn cost(&self, card: &CardInstance) -> Cost {
        match self.db.stats(card).cost {
            Cost::Energy(base) => {
                let base = self.enchanted_base_cost(card, base);
                let mods = self.cost_mods.get(&card.uid).map_or(&[][..], Vec::as_slice);
                let cost = mods.iter().fold(base as i32, |cost, m| m.apply(cost));
                let cost = self.modify_energy_cost(card, cost.max(0));
                let cost = self.relics_modify_energy_cost(card, cost);
                let cost = self.relics_modify_energy_cost_late(card, cost);
                Cost::Energy(cost.max(0) as u32)
            }
            cost => cost,
        }
    }

    /// Begins the player's current turn (`CombatManager.StartTurn` / `SetupPlayerTurn`,
    /// `CombatManager.cs:688-927`), in the game's order:
    /// 1. clear the player's block, except on turn 1 (`Creature.AfterTurnStart`, `Creature.cs:686-697`);
    /// 2. reset energy to the maximum, losing what was left over, unless Ice Cream keeps it
    ///    (then the maximum is added to what is left); then Venerable Tea Set and Pendulum's count;
    /// 3. the hand size is 5, plus what Bag of Preparation and Pendulum add;
    /// 4. on turn 1 only, move Innate cards to the top of the draw pile and draw at least as many
    ///    cards as there are Innate cards, at most 10;
    /// 5. draw the hand, then the turn-start hooks: powers before relics in each pass.
    ///
    /// Barricade and Blur skip the block clear, Pyre and Bread add to the energy, Aggression
    /// moves Attacks to the hand first and Demon Form and Plating act last (`CombatManager.cs:721`,
    /// `:892-926`, `:783`).
    pub fn start_turn(&mut self) {
        self.begin_turn(false);
        // A relic can stop the start of a turn to ask (Gambling Chip, Toolbox); the answer to
        // `pending_choice` carries it on (`Combat::choose`).
        let outcome = self.resume();
        debug_assert!(
            matches!(outcome, PlayOutcome::Done) == self.pending.is_none(),
            "a turn start that stops leaves a pending choice"
        );
    }

    /// The part of starting a turn that never asks, then the stack frame for the rest. The fight's
    /// own start (`AfterRoomEntered`, `BeforeCombatStart`) comes first on turn 1. A caller inside
    /// the frame loop (`finish_turn_end`) leaves the frame for the loop to run.
    /// `extra` is an extra turn (Pael's Eye), which keeps the monsters' intents.
    fn begin_turn(&mut self, extra: bool) {
        if !self.combat_started {
            // The fight's own start comes before its first turn: `AfterRoomEntered`, then
            // `BeforeCombatStart` (`CombatRoom.cs:228`, `CombatManager.cs:594`).
            self.combat_started = true;
            self.relics_after_room_entered();
            // Each monster's `AfterAddedToRoom` comes before `BeforeCombatStart`
            // (`CombatManager.cs:586-594`).
            self.monsters_after_added_to_room();
            self.in_progress = true;
            self.relics_before_combat_start();
            self.relics_before_combat_start_late();
            self.settle();
            if self.combat_ended {
                return;
            }
        }
        self.side = Side::Player;
        self.phase = TurnPhase::Start;
        self.before_player_turn_start();
        self.enemy_powers_before_player_turn_start();
        self.relics_before_player_turn_start();
        // `CombatManager.StartTurn` rolls every enemy's next move right after
        // `Hook.BeforeSideTurnStart` (`:741-745`), before the player's block clear and draw, unless
        // this is an extra turn. Turn 1 was rolled when the monsters joined the fight. A branch
        // that reads a power (Lagavulin Matriarch's `SLEEP_BRANCH`) sees what the hooks above did.
        if self.turn != 1 && !extra {
            self.roll_monster_moves();
        }
        if self.turn != 1 {
            self.clear_player_block_at_turn_start();
        }
        self.after_block_cleared();
        self.relics_after_block_cleared();
        // `SetupPlayerTurn` (`CombatManager.cs:892-905`): reset the energy, or add to what is
        // left when a relic (Ice Cream) refuses the reset; then the energy and hand-draw hooks.
        if self.relics_should_reset_energy() {
            self.energy = self.max_energy();
        } else {
            self.energy += self.max_energy();
        }
        self.powers_after_energy_reset();
        self.relics_after_energy_reset();
        self.stack
            .push(Frame::TurnStart(TurnStartStep::BeforeHandDraw { next: 0 }));
    }

    /// Runs the steps of a turn start from `step` until one asks for a choice, which it returns
    /// after putting itself back on the stack, or until the turn has started.
    fn run_turn_start_step(&mut self, mut step: TurnStartStep) -> Option<Choice> {
        loop {
            match step {
                TurnStartStep::BeforeHandDraw { next } => {
                    if let Some((at, choice)) = self.relics_before_hand_draw(next) {
                        self.stack
                            .push(Frame::TurnStart(TurnStartStep::BeforeHandDraw { next: at }));
                        return Some(choice);
                    }
                    step = TurnStartStep::HandDraw;
                }
                TurnStartStep::HandDraw => {
                    let mut hand_draw =
                        self.relics_modify_hand_draw(self.powers_modify_hand_draw(BASE_HAND_DRAW));
                    self.relics_after_modifying_hand_draw();
                    if self.turn == 1 {
                        // Imbued cards go to the bottom first and are left out of the Innate pass;
                        // each Innate card is moved to the top in draw-pile order, so the last
                        // one in the pile ends on top (`CombatManager.cs:908-923`).
                        let imbued = self.imbued_to_draw_bottom();
                        let innate: Vec<CardInstance> = self
                            .draw
                            .cards()
                            .iter()
                            .filter(|c| self.has_keyword(c, Keyword::Innate) && !imbued.contains(c))
                            .copied()
                            .collect();
                        for card in &innate {
                            if let Some(pos) = self.draw.cards().iter().position(|c| c == card) {
                                let moved = self.draw.remove_at(pos).expect("position is in range");
                                self.draw.push_top(moved);
                            }
                        }
                        hand_draw = hand_draw.max(innate.len()).min(MAX_HAND);
                    }
                    self.draw_cards(hand_draw, true);
                    self.after_player_turn_start();
                    step = TurnStartStep::AfterTurnStart { next: 0 };
                }
                TurnStartStep::AfterTurnStart { next } => {
                    if let Some((at, choice)) = self.relics_after_player_turn_start(next) {
                        self.stack
                            .push(Frame::TurnStart(TurnStartStep::AfterTurnStart { next: at }));
                        return Some(choice);
                    }
                    step = TurnStartStep::Finish;
                }
                TurnStartStep::Finish => {
                    self.relics_after_player_turn_start_late();
                    self.after_player_side_turn_start();
                    self.relics_after_side_turn_start();
                    self.settle();
                    // `RunAutoPrePlayPhase` (`CombatManager.cs:862-869`): one empty-hand check
                    // catches a hand draw that ended empty, then the relics may auto-play cards
                    // (History Course), and then the player may act. The frames run top first, so
                    // the cards the hook queues play before the phase ends.
                    if !self.over() {
                        self.phase = TurnPhase::AutoPrePlay;
                        self.check_empty_hand();
                        self.stack.push(Frame::TurnStart(TurnStartStep::PlayPhase));
                        // The Earring's hook is the Late pass, so it runs after History Course's
                        // (`Hook.AfterAutoPrePlayPhaseEntered`): the frame goes under that queue.
                        if self.turn == 1 && self.holds_relic("WHISPERING_EARRING") {
                            self.stack
                                .push(Frame::TurnStart(TurnStartStep::Vakuu { played: 0 }));
                        }
                        // The Imbued cards are cards' listeners, after the relics' pass and before
                        // the Late one: the frame goes under History Course's queue, over the Earring.
                        let imbued = self.imbued_to_auto_play();
                        if !imbued.is_empty() {
                            self.stack
                                .push(Frame::TurnStart(TurnStartStep::Imbued { uids: imbued }));
                        }
                        self.relics_after_auto_pre_play_phase_entered();
                    }
                    return None;
                }
                TurnStartStep::Imbued { uids } => {
                    self.run_imbued_step(uids);
                    return None;
                }
                TurnStartStep::Vakuu { played } => {
                    self.run_vakuu_step(played);
                    return None;
                }
                TurnStartStep::PlayPhase => {
                    if !self.over() {
                        self.phase = TurnPhase::Play;
                    }
                    return None;
                }
            }
        }
    }

    /// Draws up to `count` cards and returns how many arrived in the hand.
    ///
    /// One card at a time (`CardPileCmd.DrawInternal`, `CardPileCmd.cs:1007-1066`): stop on a full
    /// hand (the rest stay in the draw pile), stop when draw and discard are both empty, and
    /// reshuffle the discard pile into the draw pile whenever the draw pile is empty, checked
    /// before every card, not once per call.
    pub fn draw(&mut self, count: usize) -> usize {
        self.draw_cards(count, false)
    }

    /// [`Combat::draw`], told whether it is the hand draw at the start of the turn, which No Draw
    /// lets through (`Hook.ShouldDraw`).
    fn draw_cards(&mut self, count: usize, from_hand_draw: bool) -> usize {
        if !self.should_draw(from_hand_draw) {
            return 0;
        }
        let mut drawn = 0;
        for _ in 0..count {
            if self.draw_one(from_hand_draw).is_none() {
                break;
            }
            drawn += 1;
        }
        drawn
    }

    /// Draws one card into the hand and returns it, or `None` when a listener refuses the draw
    /// (`should_draw`), the hand is full or both piles
    /// are empty (`CardPileCmd.Draw`, the single-card overload Pillage loops on).
    fn draw_one(&mut self, from_hand_draw: bool) -> Option<CardInstance> {
        if !self.should_draw(from_hand_draw)
            || self.hand.len() >= MAX_HAND
            || (self.draw.is_empty() && self.discard.is_empty())
        {
            return None;
        }
        self.shuffle_if_necessary();
        let card = self.draw.take_top()?;
        self.hand.push_bottom(card);
        self.after_card_drawn_early(&card);
        self.after_card_drawn_powers(&card);
        self.after_card_drawn(&card);
        Some(card)
    }

    /// Shuffles the discard pile (and any draw cards) into the draw pile when the draw pile is
    /// empty and the discard pile is not (`CardPileCmd.ShuffleIfNecessary`, `:1186-1195`;
    /// `Shuffle`, `:1073-1133`), as [`Combat::shuffle_piles`] describes.
    fn shuffle_if_necessary(&mut self) {
        if !self.draw.is_empty() || self.discard.is_empty() {
            return;
        }
        self.shuffle_piles();
    }

    /// Puts the discard pile and the draw pile in one shuffled draw pile (`CardPileCmd.Shuffle`,
    /// `:1073-1133`), then runs the after-shuffle hooks. The list is the discard pile, then the
    /// draw pile, sorted by (id, upgrade) as `CardModel.CompareTo` does and shuffled
    /// (`StableShuffle`). Copies that tie keep the game's order from `List.Sort` (pile order up to
    /// 16 cards, an introsort's above), not uid order: a Strike with an enchantment is told from
    /// the others only by where the sort leaves it (found by step 4.5c2 in 3 recorded fights).
    fn shuffle_piles(&mut self) {
        let perfect_fit = self.perfect_fit_uids();
        let mut cards = self.discard.take_all();
        cards.extend(self.draw.take_all());
        self.rngs.shuffle.stable_shuffle_by(&mut cards, |a, b| {
            (a.def, a.upgrade).cmp(&(b.def, b.upgrade))
        });
        // `Hook.ModifyShuffleOrder`, which the initial shuffle of the fight does not run.
        Combat::apply_perfect_fit(&mut cards, &perfect_fit);
        for card in cards {
            self.draw.push_bottom(card);
        }
        self.relics_after_shuffle();
    }

    /// `CombatManager.CheckForEmptyHand`, after a card play ends (`CardModel.OnPlayWrapper`,
    /// `CardModel.cs:2006`) and once at the start of the play-capable phase: `Hook.AfterHandEmptied`
    /// when the hand is empty and the fight is on.
    fn check_empty_hand(&mut self) {
        if !self.over() && self.hand.is_empty() {
            self.relics_after_hand_emptied();
        }
    }

    /// The check that ends a card play, only for the outermost one: a card played from inside
    /// another card's effects (an auto-play, or Hellraiser from a draw) is still
    /// `IsExecutingCardOrPotionEffect`, so the check waits for the outer play.
    fn card_play_ended(&mut self, nested: bool) {
        // A potion's own effect counts too (`IsExecutingCardOrPotionEffect`): the cards Distilled
        // Chaos auto-plays must not fire the empty-hand check in the middle of the potion.
        // A card's own frame is popped while its ops run, so `running_ops` covers what the stack
        // cannot see: a death inside an op that a Fairy in a Bottle undoes.
        let inside_a_card = self.running_ops > 0
            || self
                .stack
                .iter()
                .any(|f| matches!(f, Frame::Card { .. } | Frame::Potion { .. }));
        if !nested && !inside_a_card {
            self.check_empty_hand();
        }
    }

    /// Uses the potion in a belt slot, aimed at `target` (an enemy index) when it takes one.
    ///
    /// Refuses without changing anything when a choice is open, it is not the player's turn or
    /// the fight is decided (`NPotionPopup.RefreshButtons`), the slot is empty, the potion is
    /// `Automatic`, it has no program, or the target is missing or wrong. Otherwise
    /// (`PotionModel.OnUseWrapper`, `:297-354`):
    /// 1. the slot is emptied first, so the potion never hears its own hooks;
    /// 2. its program runs;
    /// 3. if the player is alive, the after-use hooks run and then `CheckForEmptyHand`, which fires
    ///    the hand-emptied hooks only once no card or potion effect is still running.
    pub fn use_potion(
        &mut self,
        slot: usize,
        target: Option<usize>,
    ) -> Result<PlayOutcome, PlayError> {
        if self.pending.is_some() {
            return Err(PlayError::ChoicePending);
        }
        if self.side != Side::Player || self.over() {
            return Err(PlayError::NotPlayerTurn);
        }
        let id = self
            .belt
            .get(slot)
            .and_then(Clone::clone)
            .ok_or(PlayError::NoPotion)?;
        let (db, fx) = self
            .potion_db
            .clone()
            .zip(self.potion_fx.clone())
            .ok_or(PlayError::NoPotion)?;
        let def = db.get(&id).map_err(|_| PlayError::NoPotion)?;
        if def.usage == PotionUsage::Automatic {
            return Err(PlayError::NotUsable);
        }
        if fx.program(&id).is_none() {
            return Err(PlayError::Unimplemented(id));
        }
        self.check_potion_target(def.target, target)?;
        self.belt[slot] = None;
        let ctx = self.potion_ctx(id, target);
        self.stack.push(Frame::Potion { ctx, pc: 0 });
        let outcome = self.resume();
        self.settle();
        Ok(outcome)
    }

    /// The play context of a potion's program: no card, no X, one pass.
    fn potion_ctx(&mut self, id: String, target: Option<usize>) -> PlayCtx {
        PlayCtx {
            play_id: self.new_play_id(),
            source: PlaySource::Potion(id),
            target,
            ally_target: false,
            x: 0,
            energy_value: 0,
            killed: false,
            exhausted: 0,
            result: ResultPile::Discard,
            play_index: 0,
            play_count: 1,
            auto: false,
        }
    }

    /// A potion thrown at one enemy needs a living one; every other potion takes no target.
    fn check_potion_target(
        &self,
        kind: PotionTarget,
        target: Option<usize>,
    ) -> Result<(), PlayError> {
        match (kind, target) {
            (PotionTarget::AnyEnemy, None) => Err(PlayError::NeedsTarget),
            (PotionTarget::AnyEnemy, Some(i)) if self.targetable(i) => Ok(()),
            (PotionTarget::AnyEnemy, Some(_)) => Err(PlayError::InvalidTarget),
            (_, None) => Ok(()),
            (_, Some(_)) => Err(PlayError::InvalidTarget),
        }
    }

    /// What follows a potion's program (`PotionModel.OnUseWrapper`, `:345-351`): nothing if the
    /// player died, else the after-use hooks and the empty-hand check.
    fn potion_used(&mut self) {
        if self.player.is_dead() {
            return;
        }
        self.relics_after_potion_used();
        self.card_play_ended(false);
    }

    /// Throws the potion in a belt slot away (`PotionCmd.Discard`: the slot empties, then
    /// `AfterPotionDiscarded`). The game allows it on the player's turn only, like using one
    /// (`DiscardPotionGameAction` is `CombatPlayPhaseOnly`).
    pub fn discard_potion(&mut self, slot: usize) -> Result<(), PlayError> {
        if self.pending.is_some() {
            return Err(PlayError::ChoicePending);
        }
        if self.side != Side::Player || self.over() {
            return Err(PlayError::NotPlayerTurn);
        }
        match self.belt.get_mut(slot) {
            Some(held @ Some(_)) => *held = None,
            _ => return Err(PlayError::NoPotion),
        }
        self.relics_after_potion_discarded();
        Ok(())
    }

    /// Fills the empty belt slots with random potions (`EntropicBrew.OnUse`,
    /// `DelicateFrond.BeforeCombatStart`): roll, procure, and stop at the first refusal, which is
    /// Sozu's veto (the roll is drawn before the procure, so it is spent). A fight with no
    /// generation options (an older dump) rolls nothing.
    fn fill_belt_with_random_potions(&mut self) {
        let (Some(db), Some(options)) = (self.potion_db.clone(), self.potion_options.clone())
        else {
            return;
        };
        while self.belt.iter().any(Option::is_none) {
            let Some(id) = db.roll_potion(&options, &mut self.rngs.potion_generation) else {
                break;
            };
            if self.try_to_procure(&id).is_err() {
                break;
            }
        }
    }

    /// Fairy in a Bottle's `AfterPreventingDeath` (`FairyInABottle.AfterPreventingDeath`, which
    /// calls `OnUseWrapper`): the slot empties, the potion's program heals the player, and, the
    /// player being alive again, the after-use hooks and the empty-hand check follow. The program
    /// is run directly rather than as a frame, because this runs in the middle of whatever killed
    /// the player. `BeforePotionUsed` has no modelled listener (Surrounded is 4.4/4.7).
    pub(super) fn use_fairy_in_a_bottle(&mut self, slot: usize) {
        let id = self.belt[slot].take().expect("the caller found it there");
        let fx = self
            .potion_fx
            .clone()
            .expect("a belt only holds potions in a fight with potion data");
        let program = fx.program(&id).expect("Fairy in a Bottle has a program");
        let mut ctx = self.potion_ctx(id, None);
        for op in program {
            let flow = self.run_op(op, &mut ctx);
            debug_assert!(matches!(flow, Flow::Next), "Fairy's program must not pause");
        }
        if !self.player.is_dead() {
            self.relics_after_potion_used();
            self.card_play_ended(false);
        }
    }

    /// Puts a potion in the first empty slot (`PotionCmd.TryToProcure`, `:28-53`). A relic can veto
    /// it (Sozu, `Hook.ShouldProcurePotion`); a full belt loses the potion
    /// (`PotionProcureFailureReason.TooFull`); otherwise `AfterPotionProcured` runs. Returns the
    /// slot it went to.
    pub fn try_to_procure(&mut self, id: &str) -> Result<usize, ProcureFailure> {
        if !self.relics_should_procure_potion() {
            return Err(ProcureFailure::NotAllowed);
        }
        let slot = self
            .belt
            .iter()
            .position(Option::is_none)
            .ok_or(ProcureFailure::TooFull)?;
        self.belt[slot] = Some(id.to_string());
        self.relics_after_potion_procured();
        Ok(slot)
    }

    /// Plays the card at a hand index, aimed at `target` (an enemy index) when the card takes one.
    ///
    /// Refuses without changing anything when it is not the player's turn, the index is empty, the
    /// card is `Unplayable` or costs more than the energy left (`CardModel.CanPlay`), the target is
    /// missing or wrong, or, in a fight with effects, the card has no effect program. Otherwise
    /// (`CardModel.SpendResources` and `OnPlayWrapper`, `CardModel.cs:1807-2019`):
    /// 1. spend the energy; an X-cost card spends all of it and records X;
    /// 2. move the card to the play pile and run its effect there;
    /// 3. move it to its result pile (`GetResultLocationForCardPlay`, `:2084-2096`): a Power
    ///    leaves combat, an Exhaust card is exhausted, anything else is discarded.
    ///
    /// Once the fight is decided, an op that the game guards with `CombatManager.IsOverOrEnding`
    /// does nothing (an attack, `GainBlock`, drawing and every pile move; `CreatureCmd.cs:670`,
    /// `CardPileCmd.cs:226,1009`), while the others still run: Feed's max HP is gained for the
    /// kill that ends the fight (`CreatureCmd.GainMaxHp` has no such guard).
    pub fn play(
        &mut self,
        hand_index: usize,
        target: Option<usize>,
    ) -> Result<PlayOutcome, PlayError> {
        if self.pending.is_some() {
            return Err(PlayError::ChoicePending);
        }
        if self.side != Side::Player {
            return Err(PlayError::NotPlayerTurn);
        }
        let card = *self
            .hand
            .cards()
            .get(hand_index)
            .ok_or(PlayError::NotInHand)?;
        let db = Arc::clone(&self.db);
        let stats = db.stats(&card);
        if stats.keywords.contains(&Keyword::Unplayable) {
            return Err(PlayError::Unplayable);
        }
        if !self.card_should_play(&card, false) {
            return Err(PlayError::BlockedByHook);
        }
        let effects = self.effects.clone();
        if let Some(fx) = &effects {
            if fx.program(card.def, card.upgrade).is_none() {
                return Err(PlayError::Unimplemented(db.def(card.def).id.clone()));
            }
            self.check_target(db.def(card.def).target, target)?;
        }
        let mut x = 0;
        let spend = match self.cost(&card) {
            Cost::Energy(c) if c > self.energy => {
                return Err(PlayError::NotEnoughEnergy {
                    cost: c,
                    energy: self.energy,
                });
            }
            Cost::Energy(c) => c,
            Cost::X => {
                self.last_x = self.energy;
                x = self.relics_modify_x_value(self.energy);
                self.energy
            }
            Cost::None => 0,
        };
        self.energy -= spend;
        let card = self.hand.remove_at(hand_index).expect("index was checked");
        self.play.push_bottom(card);
        let result = self.result_pile(&card, false);
        let play_count = if effects.is_some() {
            self.card_play_count(&card)
        } else {
            1
        };
        self.before_card_played(&card, spend);
        if effects.is_some() {
            let ally_target = db.def(card.def).target == TargetType::AnyAlly;
            let play_id = self.new_play_id();
            self.stack.push(Frame::Card {
                ctx: PlayCtx {
                    play_id,
                    source: PlaySource::Card(card),
                    target,
                    ally_target,
                    x,
                    energy_value: spend,
                    killed: false,
                    exhausted: 0,
                    result,
                    play_index: 0,
                    play_count,
                    auto: false,
                },
                pc: 0,
            });
            let outcome = self.resume();
            self.settle();
            Ok(outcome)
        } else {
            self.after_card_play_finished(&card, false);
            self.finish_card(card, result);
            self.card_play_ended(false);
            self.settle();
            Ok(PlayOutcome::Done)
        }
    }

    /// Answers the pending choice with the uid of the picked card and carries the play on, which
    /// can finish it or stop at the next choice. Refuses, changing nothing, when no choice is open
    /// or the pick is not exactly one of the offered cards.
    pub fn choose(&mut self, picks: &[u32]) -> Result<PlayOutcome, PlayError> {
        let choice = self.pending.as_ref().ok_or(PlayError::NoChoicePending)?;
        // A card's pick is exactly one option; Gambling Chip's is any number, each at most once.
        let right_count = choice.kind.pick_count().contains(&picks.len());
        let all_options = picks.iter().all(|p| choice.options.contains(p));
        let distinct = picks
            .iter()
            .enumerate()
            .all(|(i, p)| !picks[..i].contains(p));
        if !right_count || !all_options || !distinct {
            return Err(PlayError::InvalidChoice);
        }
        let choice = self.pending.take().expect("checked above");
        self.apply_choice(choice.kind, picks);
        let outcome = self.resume();
        self.settle();
        Ok(outcome)
    }

    /// Carries the plays on the stack forward until they all finish or one asks for a choice.
    ///
    /// An auto-play queue is played card by card, and the queue is dropped once the fight is
    /// decided, leaving its remaining cards in the play pile as the game does (`CardCmd.AutoPlay`
    /// returns on `IsOverOrEnding`, `CardCmd.cs:53`). `TODO(4.7b1a)`: confirm that against a live log.
    fn resume(&mut self) -> PlayOutcome {
        self.resume_until(0, false)
    }

    /// [`Combat::resume`] for the frames above `floor` only. A hook that plays a card from inside
    /// another op (Hellraiser, from a draw) pushes its frames and runs them to `floor` before the
    /// op that drew carries on. Such a `nested` run cannot wait for the player: a play that would
    /// ask is recorded in `unmodelled` and sent to its result pile
    /// (`no_strike_card_program_can_pause` keeps Hellraiser clear of that).
    fn resume_until(&mut self, floor: usize, nested: bool) -> PlayOutcome {
        // Only a card frame needs the effects; a turn start runs in a fight without them.
        let effects = self.effects.clone();
        let fx_of = || {
            effects
                .clone()
                .expect("a card frame only exists in a fight with effects")
        };
        'frames: while self.stack.len() > floor {
            let frame = self.stack.pop().expect("the stack is above the floor");
            match frame {
                Frame::Queue {
                    mut cards,
                    force_exhaust,
                } => {
                    if self.over() {
                        continue;
                    }
                    let Some(card) = cards.pop_front() else {
                        continue;
                    };
                    if !cards.is_empty() {
                        self.stack.push(Frame::Queue {
                            cards,
                            force_exhaust,
                        });
                    }
                    if let Some(ctx) = self.start_auto_play(card, force_exhaust, &fx_of(), None) {
                        self.stack.push(Frame::Card { ctx, pc: 0 });
                    }
                }
                Frame::TurnEnd(step) => self.run_turn_end_step(step),
                Frame::TurnStart(step) => {
                    if let Some(choice) = self.run_turn_start_step(step) {
                        self.pending = Some(choice.clone());
                        return PlayOutcome::NeedsChoice(choice);
                    }
                }
                Frame::Potion { mut ctx, mut pc } => {
                    let fx = self
                        .potion_fx
                        .clone()
                        .expect("a potion frame only exists in a fight with potions");
                    let PlaySource::Potion(id) = &ctx.source else {
                        unreachable!("a potion frame holds a potion play");
                    };
                    let program = fx.program(id).expect("checked when the potion was used");
                    while pc < program.len() {
                        let op = &program[pc];
                        pc += 1;
                        match self.run_op(op, &mut ctx) {
                            Flow::Next => {}
                            Flow::Ask(choice) => {
                                self.pending = Some(choice.clone());
                                self.stack.push(Frame::Potion { ctx, pc });
                                return PlayOutcome::NeedsChoice(choice);
                            }
                            Flow::Auto(queue) => {
                                self.stack.push(Frame::Potion { ctx, pc });
                                self.stack.push(queue);
                                continue 'frames;
                            }
                        }
                    }
                    self.potion_used();
                }
                Frame::Card { mut ctx, mut pc } => {
                    let fx = fx_of();
                    let program = fx
                        .program(ctx.card().def, ctx.card().upgrade)
                        .expect("checked when the play started");
                    while pc < program.len() {
                        let op = &program[pc];
                        pc += 1;
                        match self.run_op(op, &mut ctx) {
                            Flow::Next => {}
                            // `VakuuCardSelector` answers every selection with the first options.
                            Flow::Ask(choice) if self.vakuu => {
                                let picks: Vec<u32> = if *choice.kind.pick_count().end() == 1 {
                                    choice.options[..1].to_vec()
                                } else {
                                    choice.options.clone()
                                };
                                self.apply_choice(choice.kind, &picks);
                            }
                            Flow::Ask(_) if nested => {
                                self.unmodelled.push(self.db.def(ctx.card().def).id.clone());
                                self.stack.truncate(floor);
                                self.finish_card(*ctx.card(), ctx.result);
                                return PlayOutcome::Done;
                            }
                            Flow::Ask(choice) => {
                                self.pending = Some(choice.clone());
                                self.stack.push(Frame::Card { ctx, pc });
                                return PlayOutcome::NeedsChoice(choice);
                            }
                            Flow::Auto(queue) => {
                                self.stack.push(Frame::Card { ctx, pc });
                                self.stack.push(queue);
                                continue 'frames;
                            }
                        }
                    }
                    // The enchantment's `OnPlay` follows the card's own (`OnPlayWrapper`).
                    self.enchantment_on_play(&mut ctx);
                    self.after_card_play_finished(ctx.card(), ctx.auto);
                    // The next pass of a replayed card (`OnPlayWrapper`'s loop, `CardModel.cs:1898`):
                    // a new `CardPlay`, so a new play id, with the same X and result pile. The loop
                    // stops once the fight is decided or the player is dead.
                    if ctx.play_index + 1 < ctx.play_count && !self.over() && !self.player.is_dead()
                    {
                        ctx.play_index += 1;
                        // A relic can have upgraded the card between passes (Razor Tooth).
                        if let Some(now) =
                            self.play.cards().iter().find(|c| c.uid == ctx.card().uid)
                        {
                            ctx.source = PlaySource::Card(*now);
                        }
                        ctx.play_id = self.new_play_id();
                        ctx.killed = false;
                        ctx.exhausted = 0;
                        self.before_card_played(ctx.card(), ctx.energy_value);
                        self.stack.push(Frame::Card { ctx, pc: 0 });
                        continue 'frames;
                    }
                    self.finish_card(*ctx.card(), ctx.result);
                    self.card_play_ended(nested);
                }
            }
        }
        PlayOutcome::Done
    }

    /// Whether the hand card could be played now (`CardModel.CanPlay`, `CardModel.cs:1725-1755`):
    /// not Unplayable, affordable, with a living ally to aim at if it needs one (never, in a
    /// one-player fight), and no hook that refuses it.
    fn can_play(&self, card: &CardInstance) -> bool {
        let db = &self.db;
        if db.stats(card).keywords.contains(&Keyword::Unplayable)
            || db.def(card.def).target == TargetType::AnyAlly
            || !self.card_should_play(card, false)
        {
            return false;
        }
        match self.cost(card) {
            Cost::Energy(c) => c <= self.energy,
            Cost::X | Cost::None => true,
        }
    }

    /// One pass of Whispering Earring's loop (`WhisperingEarring.AfterAutoPrePlayPhaseEnteredLate`):
    /// the first hand card that can be played is paid for, then auto-played at the first living
    /// enemy; the next pass goes back on the stack under it. The loop ends after
    /// [`VAKUU_MAX_PLAYS`] cards, once the fight is decided, or when nothing can be played.
    fn run_vakuu_step(&mut self, played: u32) {
        let first = self.hand.cards().iter().find(|c| self.can_play(c)).copied();
        let Some(card) = first.filter(|_| played < VAKUU_MAX_PLAYS && !self.over()) else {
            self.vakuu = false;
            return;
        };
        let Some(fx) = self.effects.clone() else {
            self.vakuu = false;
            return;
        };
        self.vakuu = true;
        self.stack.push(Frame::TurnStart(TurnStartStep::Vakuu {
            played: played + 1,
        }));
        // `SpendResources`: an X card's X is what was spent, and the cost it then reports is what
        // the energy is now (`EnergyCost.GetAmountToSpend`), which is 0.
        let (spent, energy_value) = match self.cost(&card) {
            Cost::Energy(c) => (c, c),
            Cost::X => (self.energy, 0),
            Cost::None => (0, 0),
        };
        let x = if self.db.stats(&card).cost == Cost::X {
            self.last_x = spent;
            self.relics_modify_x_value(spent)
        } else {
            0
        };
        self.energy -= spent;
        let pos = self
            .hand
            .cards()
            .iter()
            .position(|c| c.uid == card.uid)
            .expect("the card was found in the hand");
        let card = self.hand.remove_at(pos).expect("position is in range");
        self.play.push_bottom(card);
        let target = self
            .enemy_order
            .clone()
            .into_iter()
            .find(|i| !self.enemies[*i].is_dead());
        let vakuu = VakuuPlay {
            target,
            x,
            energy_value,
        };
        if let Some(ctx) = self.start_auto_play(card, false, &fx, Some(vakuu)) {
            self.stack.push(Frame::Card { ctx, pc: 0 });
        }
    }

    /// Sends a played card to its result pile (`CardModel.OnPlayWrapper`, `CardModel.cs:1985-2000`,
    /// and `MoveToResultPileWithoutPlaying`, `:2103-2121`): a Power leaves combat, an exhausted card
    /// goes to the exhaust pile, anything else is discarded.
    fn finish_card(&mut self, card: CardInstance, result: ResultPile) {
        // The free cost wears off once the play is over (`CardModel.cs:2007`,
        // `AfterCardPlayedCleanup`), after the card's effects, so a clone made by them is free too.
        self.played_cost_cleanup(card.uid);
        // The card that leaves the play pile is the one that was played through, which a relic
        // can have upgraded since the play began (Razor Tooth), not the copy the play started with.
        let mut card = card;
        if let Some(pos) = self.play.cards().iter().position(|c| c.uid == card.uid) {
            card = self.play.remove_at(pos).expect("position is in range");
        }
        match result {
            // Removed from combat, not exhausted (`ResultLocation PileType.None`).
            ResultPile::Remove => {}
            ResultPile::Exhaust => self.exhaust_card(card, false),
            ResultPile::Discard => self.discard.push_bottom(card),
        }
    }

    /// Starts the auto-play of a card that is already in the play pile (`CardCmd.AutoPlay`,
    /// `CardCmd.cs:51-131`) and returns the play to run, or `None` when the card goes to its result
    /// pile unplayed: it is Unplayable, aimed at an ally (a one-player fight has none), has no
    /// living enemy to aim at, or has no effect program (recorded in `unmodelled`).
    ///
    /// No energy is spent. An `AnyEnemy` card draws its target from the `targets` stream, and an
    /// X-cost card takes the energy left as X without spending it.
    fn start_auto_play(
        &mut self,
        card: CardInstance,
        force_exhaust: bool,
        fx: &EffectDb,
        vakuu: Option<VakuuPlay>,
    ) -> Option<PlayCtx> {
        let db = Arc::clone(&self.db);
        let def = db.def(card.def);
        let stats = db.stats(&card);
        if stats.keywords.contains(&Keyword::Unplayable) {
            self.finish_card(card, self.plain_result_pile(&card, force_exhaust));
            return None;
        }
        if !self.card_should_play(&card, true) {
            self.finish_card(card, self.plain_result_pile(&card, force_exhaust));
            return None;
        }
        if fx.program(card.def, card.upgrade).is_none() {
            self.unmodelled.push(def.id.clone());
            self.finish_card(card, self.plain_result_pile(&card, force_exhaust));
            return None;
        }
        let mut target = vakuu.and_then(|v| v.target);
        match def.target {
            _ if vakuu.is_some() => {}
            TargetType::AnyEnemy => {
                let living: Vec<usize> = self
                    .enemy_order
                    .clone()
                    .into_iter()
                    .filter(|i| !self.enemies[*i].is_dead())
                    .collect();
                match self.rngs.targets.next_item_index(living.len()) {
                    Some(pick) => target = Some(living[pick]),
                    None => {
                        self.finish_card(card, self.plain_result_pile(&card, force_exhaust));
                        return None;
                    }
                }
            }
            TargetType::AnyAlly => {
                self.finish_card(card, self.plain_result_pile(&card, force_exhaust));
                return None;
            }
            _ => {}
        }
        let mut x = 0;
        if stats.cost == Cost::X && vakuu.is_none() {
            self.last_x = self.energy;
            x = self.relics_modify_x_value(self.energy);
        }
        // An auto-play spends nothing but still reports the cost (`CardCmd.AutoPlay`).
        let mut energy_value = match self.cost(&card) {
            Cost::Energy(c) => c,
            Cost::X => self.energy,
            Cost::None => 0,
        };
        if let Some(v) = vakuu {
            x = v.x;
            energy_value = v.energy_value;
        }
        let result = self.result_pile(&card, force_exhaust);
        let play_count = self.card_play_count(&card);
        self.before_card_played(&card, energy_value);
        let play_id = self.new_play_id();
        Some(PlayCtx {
            play_id,
            source: PlaySource::Card(card),
            target,
            ally_target: false,
            x,
            energy_value,
            killed: false,
            exhausted: 0,
            result,
            play_index: 0,
            play_count,
            auto: true,
        })
    }

    /// Asks for a pick among `options`, or settles it without asking: no candidate does nothing and
    /// a single candidate is taken, as the game does when a selection has as many candidates as
    /// it must pick (`CardSelectCmd.FromHand`, `:836-840`).
    fn ask(&mut self, kind: ChoiceKind, options: Vec<u32>, source: Option<u32>) -> Flow {
        match options.as_slice() {
            [] => Flow::Next,
            [only] => {
                self.apply_choice(kind, &[*only]);
                Flow::Next
            }
            _ => Flow::Ask(Choice {
                kind,
                options,
                source,
            }),
        }
    }

    /// Does what a pick was for to the card with this uid.
    fn apply_choice(&mut self, kind: ChoiceKind, picks: &[u32]) {
        match kind {
            ChoiceKind::ExhaustFromHand => {
                if let Some(pos) = self.hand.cards().iter().position(|c| c.uid == picks[0]) {
                    let card = self.hand.remove_at(pos).expect("position is in range");
                    self.exhaust_card(card, false);
                }
            }
            ChoiceKind::UpgradeFromHand => self.upgrade_card(picks[0]),
            ChoiceKind::DiscardToDrawTop => {
                if let Some(pos) = self.discard.cards().iter().position(|c| c.uid == picks[0]) {
                    let card = self.discard.remove_at(pos).expect("position is in range");
                    self.draw.push_top(card);
                }
            }
            // `CardCmd.DiscardAndDraw`: every pick goes to the discard pile, then that many are
            // drawn; nothing happens once the fight is over or when nothing was picked.
            ChoiceKind::DiscardAndDrawFromHand => {
                if self.over() || picks.is_empty() {
                    return;
                }
                for uid in picks {
                    if let Some(pos) = self.hand.cards().iter().position(|c| c.uid == *uid) {
                        let card = self.hand.remove_at(pos).expect("position is in range");
                        self.discard.push_bottom(card);
                    }
                }
                self.draw(picks.len());
            }
            // The chosen card joins the hand as a card entering combat; the rest are dropped.
            ChoiceKind::ChooseGeneratedCard => {
                let offered = std::mem::take(&mut self.offered);
                if let Some(card) = offered.into_iter().find(|c| c.uid == picks[0]) {
                    self.add_to_hand(card);
                }
            }
            ChoiceKind::DiscardToHandFree => {
                if let Some(pos) = self.discard.cards().iter().position(|c| c.uid == picks[0]) {
                    let card = self.discard.remove_at(pos).expect("position is in range");
                    self.add_cost_mod(card.uid, CostMod::FREE_THIS_TURN);
                    self.move_to_hand(card);
                }
            }
            ChoiceKind::DiscardUpToToHand(_) => {
                for &uid in picks {
                    if let Some(pos) = self.discard.cards().iter().position(|c| c.uid == uid) {
                        let card = self.discard.remove_at(pos).expect("position is in range");
                        self.move_to_hand(card);
                    }
                }
            }
            ChoiceKind::DrawToHand => {
                if let Some(pos) = self.draw.cards().iter().position(|c| c.uid == picks[0]) {
                    let card = self.draw.remove_at(pos).expect("position is in range");
                    self.move_to_hand(card);
                }
            }
            ChoiceKind::FreeThisCombatFromHand => {
                self.add_cost_mod(picks[0], CostMod::set_this_combat(0));
            }
            // In hand order, whatever order the picks came in.
            ChoiceKind::ExhaustAnyFromHand => {
                let uids: Vec<u32> = self
                    .hand
                    .cards()
                    .iter()
                    .map(|c| c.uid)
                    .filter(|uid| picks.contains(uid))
                    .collect();
                for uid in uids {
                    if let Some(pos) = self.hand.cards().iter().position(|c| c.uid == uid) {
                        let card = self.hand.remove_at(pos).expect("position is in range");
                        self.exhaust_card(card, false);
                    }
                }
            }
            // The unchosen cards are dropped; the pick is free this turn and, like any generated
            // card, is lost once the fight is decided (`AddGeneratedCardsToCombat`).
            ChoiceKind::ChooseFreeGeneratedCard => {
                let offered = std::mem::take(&mut self.offered);
                let pick = picks.first().copied();
                if let Some(card) = offered.into_iter().find(|c| Some(c.uid) == pick)
                    && !self.over()
                {
                    self.add_cost_mod(card.uid, CostMod::FREE_THIS_TURN);
                    self.add_to_hand(card);
                }
            }
        }
    }

    /// Moves a card that is already in combat into the hand, or to the discard pile when the hand
    /// is full (`CardPileCmd.Add`, `:484-488`). It is not a card entering combat, so no
    /// `AfterCardEnteredCombat` hook runs.
    fn move_to_hand(&mut self, card: CardInstance) {
        if self.hand.len() >= MAX_HAND {
            self.discard.push_bottom(card);
        } else {
            self.hand.push_bottom(card);
        }
    }

    /// The cost of a card through its own modifiers only, not the global ones
    /// (`CardEnergyCost.GetWithModifiers(CostModifiers.Local)`); 0 for an X card or one with no cost.
    fn local_cost(&self, card: &CardInstance) -> i32 {
        match self.db.stats(card).cost {
            Cost::Energy(base) => {
                let base = self.enchanted_base_cost(card, base);
                let mods = self.cost_mods.get(&card.uid).map_or(&[][..], Vec::as_slice);
                mods.iter()
                    .fold(base as i32, |cost, m| m.apply(cost))
                    .max(0)
            }
            Cost::X | Cost::None => 0,
        }
    }

    /// Whether a card costs energy now, with or without the global modifiers
    /// (`CardModel.CostsEnergyOrStars(false)` or `(true)`); star costs are `TODO(4.7f1)`.
    fn costs_energy(&self, card: &CardInstance) -> bool {
        self.local_cost(card) > 0 || matches!(self.cost(card), Cost::Energy(c) if c > 0)
    }

    /// Whether a card can still be upgraded (`CardModel.IsUpgradable`, `CardModel.cs:786`): it has
    /// an upgraded form and is not at it yet.
    fn upgradable(&self, card: &CardInstance) -> bool {
        card.upgrade == 0 && self.db.def(card.def).upgraded.is_some()
    }

    /// An exact copy of a card with a new uid: the same upgrade, what it has grown by and a free
    /// cost (`CardModel.CreateClone`, `CardModel.cs:2182`).
    fn clone_card(&mut self, card: &CardInstance) -> CardInstance {
        let copy = self.new_instance(card.def, card.upgrade);
        let grown: Vec<(String, f64)> = self
            .card_bonus
            .iter()
            .filter(|((uid, _), _)| *uid == card.uid)
            .map(|((_, var), by)| (var.clone(), *by))
            .collect();
        for (var, by) in grown {
            self.card_bonus.insert((copy.uid, var), by);
        }
        if let Some(mods) = self.cost_mods.get(&card.uid).cloned() {
            self.cost_mods.insert(copy.uid, mods);
        }
        if let Some(keywords) = self.added_keywords.get(&card.uid).cloned() {
            self.added_keywords.insert(copy.uid, keywords);
        }
        if let Some(extra) = self.replay_bonus.get(&card.uid).copied() {
            self.replay_bonus.insert(copy.uid, extra);
        }
        self.copy_enchantment(card.uid, copy.uid);
        // `CardModel.AfterCloned` keeps the affliction (`CardModel.cs:1211-1216`).
        if let Some(a) = self.afflictions.get(&card.uid).copied() {
            self.afflictions.insert(copy.uid, a);
        }
        copy
    }

    /// Upgrades the card with this uid, wherever it is, if it can be (`CardCmd.Upgrade` skips the
    /// others, `CardCmd.cs:275`). Its place in its pile does not change.
    fn upgrade_card(&mut self, uid: u32) {
        let db = Arc::clone(&self.db);
        for pile in [
            &mut self.hand,
            &mut self.play,
            &mut self.draw,
            &mut self.discard,
            &mut self.exhaust,
        ] {
            if let Some(card) = pile.cards_mut().iter_mut().find(|c| c.uid == uid) {
                if card.upgrade == 0 && db.def(card.def).upgraded.is_some() {
                    card.upgrade = 1;
                }
                return;
            }
        }
    }

    /// A card aimed at one enemy needs a living one; every other card takes no target.
    fn check_target(&self, kind: TargetType, target: Option<usize>) -> Result<(), PlayError> {
        match (kind, target) {
            (TargetType::AnyEnemy, None) => Err(PlayError::NeedsTarget),
            (TargetType::AnyEnemy, Some(i)) if self.targetable(i) => Ok(()),
            (TargetType::AnyEnemy, Some(_)) => Err(PlayError::InvalidTarget),
            (_, None) => Ok(()),
            (_, Some(_)) => Err(PlayError::InvalidTarget),
        }
    }

    /// Runs a card's ops in order. An op that must stop once the fight is decided checks for
    /// itself (`over`), because the game guards some commands and not others.
    /// Only ops nested in another op come here, and the loader refuses a pausing op there.
    fn run_ops(&mut self, ops: &[Op], ctx: &mut PlayCtx) {
        for op in ops {
            let flow = self.run_op(op, ctx);
            debug_assert!(matches!(flow, Flow::Next), "a nested op paused the play");
        }
    }

    /// True once the fight is decided (`CombatManager.IsOverOrEnding`).
    fn over(&self) -> bool {
        self.state() != FightState::Ongoing
    }

    /// A var of the card being played at its upgrade level, plus what this card has grown by
    /// (Rampage).
    fn var(&self, name: &str, ctx: &PlayCtx) -> f64 {
        if let PlaySource::Potion(id) = &ctx.source {
            let db = self
                .potion_db
                .as_ref()
                .expect("a potion play has potion data");
            return db.var(id, name).expect("the loader checked the vars");
        }
        let grown = self
            .card_bonus
            .get(&(ctx.card().uid, name.to_string()))
            .copied()
            .unwrap_or(0.0);
        self.db.stats(ctx.card()).vars[name] + grown
    }

    /// An amount that keeps its fraction: the game holds card numbers as decimals, and a card that
    /// grew by a fractional amount (Thrash) deals it. Only vars and calculated vars can have one.
    fn amount_f64(&self, amount: &Amount, ctx: &PlayCtx) -> f64 {
        match amount {
            Amount::Var(name) => self.var(name, ctx),
            Amount::Calculated {
                calculated,
                multiplier,
            } => {
                let extra = self.var(calculated_extra_var(calculated), ctx);
                let times = f64::from(self.quantity(multiplier, ctx));
                self.var("CalculationBase", ctx) + extra * times
            }
            other => f64::from(self.amount(other, ctx)),
        }
    }

    fn amount(&self, amount: &Amount, ctx: &PlayCtx) -> i32 {
        match amount {
            Amount::Literal(n) => *n,
            Amount::Var(name) => self.var(name, ctx) as i32,
            Amount::Calculated {
                calculated,
                multiplier,
            } => {
                let extra = self.var(calculated_extra_var(calculated), ctx);
                let times = f64::from(self.quantity(multiplier, ctx));
                (self.var("CalculationBase", ctx) + extra * times) as i32
            }
            Amount::Read { read } => self.quantity(read, ctx),
            Amount::Negated { negate } => -self.amount(negate, ctx),
            Amount::Sum { sum } => sum.iter().map(|a| self.amount(a, ctx)).sum(),
            Amount::If {
                when,
                then,
                otherwise,
            } => {
                if self.cond(when, ctx) {
                    self.amount(then, ctx)
                } else {
                    self.amount(otherwise, ctx)
                }
            }
        }
    }

    fn target_creature(&self, ctx: &PlayCtx) -> Option<&Creature> {
        ctx.target.and_then(|i| self.enemies.get(i))
    }

    fn quantity(&self, quantity: &Quantity, ctx: &PlayCtx) -> i32 {
        match quantity {
            Quantity::X => ctx.x as i32,
            Quantity::ExhaustPileSize => self.exhaust.len() as i32,
            Quantity::PlayerBlock => self.player.block as i32,
            Quantity::PlayerPower { power, floor_zero } => {
                let stacks = self.player.power(power);
                if *floor_zero { stacks.max(0) } else { stacks }
            }
            Quantity::TargetPower { power } => {
                self.target_creature(ctx).map_or(0, |e| e.power(power))
            }
            Quantity::CardsWithTagInCombat { tag } => [
                &self.draw,
                &self.hand,
                &self.discard,
                &self.exhaust,
                &self.play,
            ]
            .iter()
            .flat_map(|pile| pile.cards())
            .filter(|c| self.db.def(c.def).tags.contains(tag))
            .count() as i32,
            Quantity::OnePlusUnblockedHitsTaken => {
                1 + self
                    .history
                    .iter()
                    .filter(|e| e.kind == HistoryKind::PlayerLostHp)
                    .count() as i32
            }
            Quantity::ExhaustedByThisPlay => ctx.exhausted as i32,
        }
    }

    fn cond(&self, cond: &Cond, ctx: &PlayCtx) -> bool {
        match cond {
            Cond::TargetAlive => self.target_creature(ctx).is_some_and(|e| !e.is_dead()),
            Cond::TargetHasPower { power } => self
                .target_creature(ctx)
                .is_some_and(|e| e.power(power) > 0),
            Cond::LostHpThisTurn => self.happened_this_turn(HistoryKind::PlayerLostHp),
            Cond::CardExhaustedThisTurn => self.happened_this_turn(HistoryKind::CardExhausted),
            Cond::AtLeast { left, right } => self.quantity(left, ctx) >= self.amount(right, ctx),
            Cond::LastAttackKilled => ctx.killed,
            Cond::All { conds } => conds.iter().all(|c| self.cond(c, ctx)),
        }
    }

    /// Runs one top-level op. The ops that can stop the play ask for a choice or queue auto-plays;
    /// every other op is run by [`Combat::run_plain`].
    fn run_op(&mut self, op: &Op, ctx: &mut PlayCtx) -> Flow {
        self.running_ops += 1;
        let flow = self.run_op_inner(op, ctx);
        self.running_ops -= 1;
        flow
    }

    fn run_op_inner(&mut self, op: &Op, ctx: &mut PlayCtx) -> Flow {
        match op {
            Op::ChooseFromHand { then } => {
                if self.over() {
                    return Flow::Next;
                }
                let (kind, options) = match then {
                    HandChoice::Exhaust => (
                        ChoiceKind::ExhaustFromHand,
                        self.hand.cards().iter().map(|c| c.uid).collect(),
                    ),
                    HandChoice::FreeThisCombat => (
                        ChoiceKind::FreeThisCombatFromHand,
                        self.hand
                            .cards()
                            .iter()
                            .filter(|c| self.costs_energy(c))
                            .map(|c| c.uid)
                            .collect(),
                    ),
                    HandChoice::Upgrade => (
                        ChoiceKind::UpgradeFromHand,
                        self.hand
                            .cards()
                            .iter()
                            .filter(|c| self.upgradable(c))
                            .map(|c| c.uid)
                            .collect(),
                    ),
                };
                self.ask(kind, options, ctx.card_uid())
            }
            Op::ChooseFromDiscardToDrawTop => {
                if self.over() {
                    return Flow::Next;
                }
                let options = self.discard.cards().iter().map(|c| c.uid).collect();
                self.ask(ChoiceKind::DiscardToDrawTop, options, ctx.card_uid())
            }
            Op::ChooseFromPile { pile } => {
                if self.over() {
                    return Flow::Next;
                }
                let (kind, options) = match pile {
                    PileChoice::DiscardFree => (
                        ChoiceKind::DiscardToHandFree,
                        self.discard.cards().iter().map(|c| c.uid).collect(),
                    ),
                    PileChoice::Draw => {
                        // `FromCombatPile` sorts a draw pile by rarity, then id (an ordinal string
                        // compare), so the offer does not show the draw order.
                        let mut cards: Vec<CardInstance> = self.draw.cards().to_vec();
                        cards.sort_by(|a, b| {
                            let (a, b) = (self.db.def(a.def), self.db.def(b.def));
                            (a.rarity.order(), &a.id).cmp(&(b.rarity.order(), &b.id))
                        });
                        (
                            ChoiceKind::DrawToHand,
                            cards.iter().map(|c| c.uid).collect(),
                        )
                    }
                };
                self.ask(kind, options, ctx.card_uid())
            }
            Op::ChooseUpToFromDiscard { count } => {
                // `NeowsFury.OnPlay`: `Min(Cards, MaxCardsInHand - hand size)` is read after the
                // attack; `FromCombatPile` returns at once for an ending fight or an empty pile.
                let room = MAX_HAND.saturating_sub(self.hand.len());
                let most = (self.amount(count, ctx).max(0) as usize).min(room);
                if self.over() || most == 0 || self.discard.is_empty() {
                    return Flow::Next;
                }
                Flow::Ask(Choice {
                    kind: ChoiceKind::DiscardUpToToHand(most),
                    options: self.discard.cards().iter().map(|c| c.uid).collect(),
                    source: ctx.card_uid(),
                })
            }
            Op::ChooseAnyFromHand { then } => {
                // `FromHand` returns at once for a decided fight, and for an empty hand; with
                // `min 0` it never skips the question for a single card.
                if self.over() || self.hand.is_empty() {
                    return Flow::Next;
                }
                let kind = match then {
                    AnyHandChoice::Exhaust => ChoiceKind::ExhaustAnyFromHand,
                    AnyHandChoice::DiscardAndDraw => ChoiceKind::DiscardAndDrawFromHand,
                };
                Flow::Ask(Choice {
                    kind,
                    options: self.hand.cards().iter().map(|c| c.uid).collect(),
                    source: ctx.card_uid(),
                })
            }
            Op::ChooseGeneratedCard {
                pool,
                card_type,
                count,
            } => {
                let count = self.amount(count, ctx).max(0) as usize;
                let db = Arc::clone(&self.db);
                let cards: Vec<CardIdx> = match pool {
                    GenPool::Character => self.generation_pool.to_vec(),
                    // Not cached: only Colorless Potion and Toolbox read it, and a card list
                    // without the pool must not fail every fight.
                    GenPool::Colorless => db
                        .generation_pool("COLORLESS_CARD_POOL", &self.locked)
                        .unwrap_or_default(),
                };
                let cards: Vec<CardIdx> = cards
                    .into_iter()
                    .filter(|i| card_type.is_none_or(|t| db.def(*i).card_type == t))
                    .collect();
                // The cards exist even if none is picked, so they take uids, like the game's
                // `CreateCard` in `GetDistinctForCombat`.
                let rolled = self.roll_distinct(cards, count);
                let offered: Vec<CardInstance> = rolled
                    .into_iter()
                    .map(|def| self.new_instance(def, 0))
                    .collect();
                if offered.is_empty() {
                    return Flow::Next;
                }
                let options = offered.iter().map(|c| c.uid).collect();
                self.offered = offered;
                Flow::Ask(Choice {
                    kind: ChoiceKind::ChooseFreeGeneratedCard,
                    options,
                    source: ctx.card_uid(),
                })
            }
            Op::AutoPlayFromDraw {
                count,
                force_exhaust,
            } => {
                let count = self.amount(count, ctx).max(0);
                if self.over() {
                    return Flow::Next;
                }
                // Every card is taken before any is played (`AutoPlayFromDrawPile`), and each take
                // reshuffles the discard pile in when the draw pile is empty.
                let mut cards = VecDeque::new();
                for _ in 0..count {
                    self.shuffle_if_necessary();
                    let Some(card) = self.draw.take_top() else {
                        break;
                    };
                    self.play.push_bottom(card);
                    cards.push_back(card);
                }
                if cards.is_empty() {
                    Flow::Next
                } else {
                    Flow::Auto(Frame::Queue {
                        cards,
                        force_exhaust: *force_exhaust,
                    })
                }
            }
            _ => {
                self.run_plain(op, ctx);
                Flow::Next
            }
        }
    }

    fn run_plain(&mut self, op: &Op, ctx: &mut PlayCtx) {
        match op {
            Op::ChooseFromHand { .. }
            | Op::ChooseFromDiscardToDrawTop
            | Op::ChooseGeneratedCard { .. }
            | Op::ChooseFromPile { .. }
            | Op::ChooseUpToFromDiscard { .. }
            | Op::ChooseAnyFromHand { .. }
            | Op::AutoPlayFromDraw { .. } => unreachable!("`run_op` handles the pausing ops"),
            Op::HandToDrawBottom => {
                if self.over() {
                    return;
                }
                for card in self.hand.take_all() {
                    self.draw.push_bottom(card);
                }
            }
            Op::FillBeltWithRandomPotions => self.fill_belt_with_random_potions(),
            Op::Shuffle => {
                if self.over() {
                    return;
                }
                self.shuffle_piles();
            }
            Op::RandomizeHandCosts => {
                let uids: Vec<u32> = self
                    .hand
                    .cards()
                    .iter()
                    .filter(|c| matches!(self.db.stats(c).cost, Cost::Energy(_)))
                    .map(|c| c.uid)
                    .collect();
                for uid in uids {
                    let cost = self.rngs.energy_costs.next_int(4);
                    self.add_cost_mod(uid, CostMod::set_this_turn_or_until_played(cost));
                }
            }
            Op::AddReplayToTagged { tag } => {
                for card in self.cards_in_combat() {
                    if self.db.def(card.def).tags.contains(tag) {
                        *self.replay_bonus.entry(card.uid).or_insert(0) += 1;
                    }
                }
            }
            Op::UpgradeHand => {
                if self.over() {
                    return;
                }
                let uids: Vec<u32> = self
                    .hand
                    .cards()
                    .iter()
                    .filter(|c| self.upgradable(c))
                    .map(|c| c.uid)
                    .collect();
                for uid in uids {
                    self.upgrade_card(uid);
                }
            }
            Op::Damage {
                amount,
                hits,
                target,
            } => {
                let dmg = self.amount_f64(amount, ctx).max(0.0);
                let hits = hits.as_ref().map_or(1, |h| self.amount(h, ctx)).max(0);
                ctx.killed = match ctx.source {
                    PlaySource::Card(_) => self.attack(dmg, hits, *target, ctx),
                    PlaySource::Potion(_) => self.potion_damage(dmg, *target, ctx),
                };
            }
            Op::Block { amount } => {
                let n = self.amount(amount, ctx).max(0) as u32;
                let source = ctx.card_uid().map(|card_uid| hooks::BlockSource {
                    play_id: ctx.play_id,
                    card_uid,
                });
                self.gain_block_to(Slot::Player, n, ctx.props(), source);
            }
            Op::Draw { amount } => {
                let n = self.amount(amount, ctx).max(0) as usize;
                if !self.over() {
                    self.draw(n);
                }
            }
            Op::GainEnergy { amount } => {
                self.energy += self.amount(amount, ctx).max(0) as u32;
            }
            Op::LoseHp { amount } => {
                let n = self.amount(amount, ctx).max(0) as u32;
                self.lose_hp_from(n, ctx.card_uid());
            }
            Op::Heal { amount } => {
                let n = self.amount(amount, ctx).max(0) as u32;
                self.heal_player(n);
            }
            Op::HealPercentMaxHp {
                percent,
                at_least_one,
            } => {
                let pct = self.amount(percent, ctx).max(0) as u32;
                let heal = self.player.max_hp * pct / 100;
                self.heal_player(if *at_least_one { heal.max(1) } else { heal });
            }
            Op::GainMaxHp { amount } => {
                let n = self.amount(amount, ctx).max(0) as u32;
                self.player.gain_max_hp(n);
                // `GainMaxHp` heals by the same amount (`CreatureCmd.cs:853`), which calls the hook.
                if n > 0 {
                    self.relics_after_current_hp_changed();
                }
            }
            Op::ApplyPower {
                power,
                amount,
                target,
                increment_self_damage,
            } => {
                let n = self.amount(amount, ctx);
                for creature in self.creatures_of(*target, ctx) {
                    self.apply_power_from(creature, power, n, Some(Slot::Player), ctx.card_uid());
                    if let Some(p) = self
                        .creature_mut(creature)
                        .power_instance_mut(power)
                        .filter(|_| *increment_self_damage)
                    {
                        p.self_damage += 1;
                    }
                }
            }
            Op::If { when, then } => {
                if self.cond(when, ctx) {
                    self.run_ops(then, ctx);
                }
            }
            Op::Repeat { times, ops } => {
                for _ in 0..self.amount(times, ctx).max(0) {
                    self.run_ops(ops, ctx);
                }
            }
            Op::ExhaustRandomFromHand => {
                if self.over() {
                    return;
                }
                if let Some(i) = self.rngs.card_selection.next_item_index(self.hand.len()) {
                    let card = self.hand.remove_at(i).expect("index is in range");
                    self.exhaust_card(card, false);
                    ctx.exhausted += 1;
                }
            }
            Op::ExhaustRandomAttackAddDamageToSelf => {
                // The pick is drawn whatever the fight's state; only the effects are guarded.
                let attacks: Vec<usize> = (0..self.hand.len())
                    .filter(|&i| {
                        self.db.def(self.hand.cards()[i].def).card_type == CardType::Attack
                    })
                    .collect();
                let Some(pick) = self.rngs.card_selection.next_item_index(attacks.len()) else {
                    return;
                };
                if self.over() {
                    return;
                }
                // The card stays in the hand while its damage is previewed: the game exhausts it
                // last (`Thrash.OnPlay`), and the modifiers look it up as the card source.
                let card = self.hand.cards()[attacks[pick]];
                let vars = &self.db.stats(&card).vars;
                let base = if vars.contains_key("CalculatedDamage") {
                    // The formula of a calculated attack is a lambda of the game; Thrash adds what
                    // it would deal with no target, which the sim does not work out.
                    self.unmodelled.push(self.db.def(card.def).id.clone());
                    0.0
                } else {
                    let grown = self
                        .card_bonus
                        .get(&(card.uid, "Damage".to_string()))
                        .copied()
                        .unwrap_or(0.0);
                    vars.get("Damage").copied().unwrap_or(0.0) + grown
                };
                // `Hook.ModifyDamage(.., dealer: Owner, amount, Move, cardSource: the exhausted card)`:
                // Strike Dummy and an enchantment on that card count.
                let modified = self.modify_damage(
                    Some(Slot::Player),
                    None,
                    base,
                    ValueProp::MOVE,
                    Some(card.uid),
                );
                *self
                    .card_bonus
                    .entry((ctx.card().uid, "Damage".to_string()))
                    .or_insert(0.0) += modified;
                let card = self
                    .hand
                    .remove_at(attacks[pick])
                    .expect("index is in range");
                self.exhaust_card(card, false);
            }
            Op::ExhaustHand { filter, each } => {
                if self.over() {
                    return;
                }
                // A snapshot, as the game's `.ToList()`: what each op adds is not exhausted too.
                let uids: Vec<u32> = self
                    .hand
                    .cards()
                    .iter()
                    .filter(|c| match filter {
                        HandFilter::All => true,
                        HandFilter::NonAttack => self.db.def(c.def).card_type != CardType::Attack,
                    })
                    .map(|c| c.uid)
                    .collect();
                for uid in uids {
                    let pos = self.hand.cards().iter().position(|c| c.uid == uid);
                    if let Some(card) = pos.and_then(|p| self.hand.remove_at(p)) {
                        self.exhaust_card(card, false);
                        ctx.exhausted += 1;
                        self.run_ops(each, ctx);
                    }
                }
            }
            Op::DrawWhileType { card_type } => {
                if self.over() {
                    return;
                }
                while let Some(card) = self.draw_one(false) {
                    let again =
                        self.db.def(card.def).card_type == *card_type && self.hand.len() < MAX_HAND;
                    if !again {
                        break;
                    }
                }
            }
            Op::CloneSelfToDiscard => {
                if self.over() {
                    return;
                }
                let clone = self.clone_card(ctx.card());
                self.discard.push_bottom(clone);
            }
            Op::GenerateFromPool {
                count,
                card_type,
                distinct,
                upgraded,
                free_this_turn,
            } => {
                let count = self.amount(count, ctx).max(0) as usize;
                let db = Arc::clone(&self.db);
                let pool: Vec<CardIdx> = self
                    .generation_pool
                    .iter()
                    .copied()
                    .filter(|i| card_type.is_none_or(|t| db.def(*i).card_type == t))
                    .collect();
                // The picks are drawn even when the fight is over: the game rolls the cards, then
                // `AddGeneratedCardsToCombat` drops them.
                let picks: Vec<CardIdx> = if *distinct {
                    self.roll_distinct(pool, count)
                } else {
                    let rng = &mut self.rngs.card_generation;
                    (0..count)
                        .map_while(|_| rng.next_item_index(pool.len()).map(|at| pool[at]))
                        .collect()
                };
                let cards: Vec<CardInstance> = picks
                    .into_iter()
                    .map(|def| {
                        let up = u8::from(*upgraded && db.def(def).upgraded.is_some());
                        self.new_instance(def, up)
                    })
                    .collect();
                if self.over() {
                    return;
                }
                for card in cards {
                    if *free_this_turn {
                        self.add_cost_mod(card.uid, CostMod::FREE_THIS_TURN);
                    }
                    self.add_to_hand(card);
                }
            }
            Op::TransformHand {
                card_type,
                into,
                upgraded,
            } => {
                if self.over() {
                    return;
                }
                let db = Arc::clone(&self.db);
                let into = db.idx(into).expect("the loader checked the target card");
                let up = u8::from(*upgraded && db.def(into).upgraded.is_some());
                let at: Vec<usize> = (0..self.hand.len())
                    .filter(|&i| db.def(self.hand.cards()[i].def).card_type == *card_type)
                    .collect();
                for i in at {
                    let new = self.new_instance(into, up);
                    let old = std::mem::replace(&mut self.hand.cards_mut()[i], new);
                    self.cost_mods.remove(&old.uid);
                    // The new card is a fresh one: it has none of the old card's enchantment.
                    self.enchantments.remove(&old.uid);
                    self.afflictions.remove(&old.uid);
                    let entered = self.hand.cards()[i];
                    self.after_card_entered_combat(&entered);
                }
            }
            Op::AddToOwnVar { var, amount } => {
                let n = f64::from(self.amount(amount, ctx));
                *self
                    .card_bonus
                    .entry((ctx.card().uid, var.clone()))
                    .or_insert(0.0) += n;
            }
        }
    }

    /// The living creatures an op with this target reaches. A card aimed at an ally hits the
    /// player in a one-player fight.
    fn creatures_of(&self, target: Target, ctx: &PlayCtx) -> Vec<Slot> {
        let alive = |i: &usize| self.targetable(*i);
        match target {
            Target::Player => vec![Slot::Player],
            Target::Chosen if ctx.ally_target => vec![Slot::Player],
            Target::Chosen => ctx
                .target
                .into_iter()
                .filter(alive)
                .map(Slot::Enemy)
                .collect(),
            Target::AllEnemies => self
                .enemy_order
                .clone()
                .into_iter()
                .filter(alive)
                .map(Slot::Enemy)
                .collect(),
            Target::RandomEnemy => Vec::new(),
            Target::AllCreatures => std::iter::once(Slot::Player)
                .chain(
                    self.enemy_order
                        .clone()
                        .into_iter()
                        .filter(alive)
                        .map(Slot::Enemy),
                )
                .collect(),
        }
    }

    /// A potion's damage (`CreatureCmd.Damage(.., Unpowered, dealer: player, cardSource: null)`): one
    /// hit on each living target, with no attack around it, so Strength, Vigor and Vulnerable leave
    /// it alone. Returns whether any hit killed.
    fn potion_damage(&mut self, dmg: f64, target: Target, ctx: &PlayCtx) -> bool {
        let mut killed = false;
        for slot in self.creatures_of(target, ctx) {
            killed |= self
                .deal_damage(Some(Slot::Player), slot, dmg, ctx.props(), None)
                .killed;
        }
        killed
    }

    /// One attack of `hits` hits of `dmg` each (`AttackCommand.Execute`, `AttackCommand.cs:497-624`).
    /// Before every hit the living targets are worked out again, and the attack stops when none
    /// are left, so a hit count of 0 or less hits nothing. A random attack picks one of them per
    /// hit with the `targets` stream, drawing even when only one is left. Returns whether any hit
    /// killed (`DamageResult.WasTargetKilled`). Each hit goes through the power modifiers
    /// (`hooks::deal_damage`).
    fn attack(&mut self, dmg: f64, hits: i32, target: Target, ctx: &PlayCtx) -> bool {
        // Vigor locks onto the attack when it starts and takes back that many stacks when the
        // attack ends, so stacks gained meanwhile stay (`VigorPower.BeforeAttack`/`AfterAttack`).
        let vigor = self.player.power(hooks::id::VIGOR);
        // Gigantification locks onto the first powered attack of an Attack card, and takes a
        // stack when that attack ends (`GigantificationPower.BeforeAttack`/`AfterAttack`).
        let locks = self.powers.is_some()
            && self.player.power(hooks::id::GIGANTIFICATION) > 0
            && self.gigantified.is_none()
            && match &ctx.source {
                PlaySource::Card(card) => self.db.def(card.def).card_type == CardType::Attack,
                PlaySource::Potion(_) => false,
            };
        if locks {
            self.gigantified = ctx.card_uid();
        }
        let mut killed = false;
        // The first result each enemy got, for Skittish (`SkittishPower.AfterAttack`).
        let mut first_hp_lost: Vec<(usize, u32)> = Vec::new();
        for _ in 0..hits {
            let valid: Vec<usize> = match target {
                Target::Chosen => ctx
                    .target
                    .into_iter()
                    .filter(|i| self.targetable(*i))
                    .collect(),
                Target::AllEnemies | Target::RandomEnemy => self
                    .enemy_order
                    .clone()
                    .into_iter()
                    .filter(|i| !self.enemies[*i].is_dead())
                    .collect(),
                // Refused when a card program loads (`Op::needs_potion`).
                Target::Player | Target::AllCreatures => Vec::new(),
            };
            if valid.is_empty() {
                break;
            }
            let hit: Vec<usize> = if target == Target::RandomEnemy {
                let pick = self
                    .rngs
                    .targets
                    .next_item_index(valid.len())
                    .expect("valid is not empty");
                vec![valid[pick]]
            } else {
                valid
            };
            for i in hit {
                let result = self.deal_damage(
                    Some(Slot::Player),
                    Slot::Enemy(i),
                    dmg,
                    ValueProp::MOVE,
                    ctx.card_uid(),
                );
                // `MinionPower.ShouldOwnerDeathTriggerFatal` is false: killing a minion is not a
                // Fatal kill for Feed (`Feed.OnPlay`). Minion stays on the dead creature.
                killed |= result.killed && self.enemies[i].power(hooks::id::MINION) <= 0;
                if !first_hp_lost.iter().any(|(j, _)| *j == i) {
                    first_hp_lost.push((i, result.hp_lost));
                }
            }
        }
        if matches!(ctx.source, PlaySource::Card(_)) {
            self.skittish_after_card_attack(&first_hp_lost);
        }
        if vigor > 0 {
            self.apply_power_to(Slot::Player, hooks::id::VIGOR, -vigor, None);
        }
        if locks {
            self.gigantified = None;
            self.apply_power_to(Slot::Player, hooks::id::GIGANTIFICATION, -1, None);
        }
        killed
    }

    /// Moves the card at a hand index to the discard pile, as a discard effect does
    /// (`CardCmd.Discard`, `CardCmd.cs:147-205`). `TODO(4.7d2)`: Sly cards play when discarded.
    pub fn discard(&mut self, hand_index: usize) -> Result<(), PlayError> {
        if self.pending.is_some() {
            return Err(PlayError::ChoicePending);
        }
        let card = self
            .hand
            .remove_at(hand_index)
            .ok_or(PlayError::NotInHand)?;
        self.discard.push_bottom(card);
        Ok(())
    }

    /// Moves the card at a hand index to the exhaust pile (`CardCmd.Exhaust`, `CardCmd.cs:237-248`).
    pub fn exhaust(&mut self, hand_index: usize) -> Result<(), PlayError> {
        if self.pending.is_some() {
            return Err(PlayError::ChoicePending);
        }
        let card = self
            .hand
            .remove_at(hand_index)
            .ok_or(PlayError::NotInHand)?;
        self.exhaust_card(card, false);
        Ok(())
    }

    /// Puts a card that already left its pile on the exhaust pile and records it
    /// (`CardCmd.Exhaust` then `CombatHistory.CardExhausted`, `CombatHistory.cs:63`), so every
    /// exhaust, whatever caused it, is visible to "exhausted this turn" checks.
    fn exhaust_card(&mut self, card: CardInstance, caused_by_ethereal: bool) {
        self.exhaust.push_bottom(card);
        self.record(HistoryKind::CardExhausted);
        self.after_card_exhausted(card, caused_by_ethereal);
    }

    /// A fresh id for a card play.
    fn new_play_id(&mut self) -> u32 {
        self.next_play_id += 1;
        self.next_play_id
    }

    /// Adds a history entry stamped with the current round and side.
    fn record(&mut self, kind: HistoryKind) {
        self.history.push(HistoryEntry {
            kind,
            round: self.round,
            side: self.side,
            turn: self.turn,
            card: None,
        });
    }

    /// [`Combat::record`] for an entry that is about a card.
    fn record_card(&mut self, kind: HistoryKind, card: CardInstance) {
        self.record(kind);
        self.history.last_mut().expect("just pushed").card = Some(card);
    }

    /// The player loses HP directly, past block, and a loss that took HP is recorded
    /// (`CreatureCmd.Damage` calls `CombatHistory.DamageReceived` for every result,
    /// `CreatureCmd.cs:320`). Returns the HP lost.
    pub fn lose_hp(&mut self, amount: u32) -> u32 {
        let lost = self.lose_hp_from(amount, None);
        self.settle();
        lost
    }

    /// [`Combat::lose_hp`] for HP a card costs: the card is the damage's source, which Rupture
    /// tells from HP lost to anything else (`cardSource`).
    fn lose_hp_from(&mut self, amount: u32, card_source: Option<u32>) -> u32 {
        let props = ValueProp::UNBLOCKABLE | ValueProp::UNPOWERED | ValueProp::MOVE;
        self.deal_damage(
            Some(Slot::Player),
            Slot::Player,
            f64::from(amount),
            props,
            card_source,
        )
        .hp_lost
    }

    fn happened_this_turn(&self, kind: HistoryKind) -> bool {
        self.history.iter().any(|e| {
            e.kind == kind && e.round == self.round && e.turn == self.turn && e.side == self.side
        })
    }

    /// Puts a generated card in the hand, or in the discard pile when the hand is full
    /// (`CardPileCmd.Add`, `CardPileCmd.cs:484-488`).
    pub fn add_to_hand(&mut self, card: CardInstance) {
        if self.hand.len() >= MAX_HAND {
            self.discard.push_bottom(card);
        } else {
            self.hand.push_bottom(card);
        }
        self.after_card_entered_combat(&card);
    }

    /// An enemy attacks the player: `hits` hits of `damage` each, as a monster move does
    /// (`AttackCommand` from a monster, powered `Move` damage), and returns the HP the player lost.
    /// A dead enemy attacks nothing, and the attack stops once the player is dead. A monster's
    /// `attack` op calls this, and tests do to reach what an attack triggers (Flame Barrier, Tank,
    /// Colossus). It does not check whose turn it is.
    pub fn enemy_attack(&mut self, enemy: usize, damage: u32, hits: u32) -> u32 {
        // Vigor locks onto the monster's attack when it starts (`VigorPower.BeforeAttack`: a
        // `FromMonster` attack has no model source, so nothing excludes it) and takes back that
        // many stacks when it ends, so what the move itself applies (Terror Eel's Thrash) is kept
        // for the next attack. `modify_damage` adds the stacks to every hit.
        let vigor = self.enemies[enemy].power(hooks::id::VIGOR);
        let mut lost = 0;
        let mut landed = 0;
        for _ in 0..hits {
            if self.player.is_dead() || self.enemies[enemy].is_dead() {
                break;
            }
            let hp_lost = self
                .deal_damage(
                    Some(Slot::Enemy(enemy)),
                    Slot::Player,
                    f64::from(damage),
                    ValueProp::MOVE,
                    None,
                )
                .hp_lost;
            lost += hp_lost;
            landed += i32::from(hp_lost > 0);
        }
        // `SuckPower.AfterAttack`: once the attack is over, its owner gains its stacks as Strength
        // for each hit that took HP from the player (a powered attack on the other side).
        let suck = self.enemies[enemy].power(hooks::id::SUCK);
        if self.powers.is_some() && suck > 0 && landed > 0 && !self.enemies[enemy].is_dead() {
            let slot = Slot::Enemy(enemy);
            self.apply_power_to(slot, hooks::id::STRENGTH, suck * landed, Some(slot));
        }
        if vigor > 0 {
            self.apply_power_to(Slot::Enemy(enemy), hooks::id::VIGOR, -vigor, None);
        }
        self.settle();
        lost
    }

    /// Ends the player's turn, runs the enemy side, and starts the next player turn. The post-play
    /// phase auto-plays cards (Stampede, Howl from Beyond) and one of them can ask for a pick: the
    /// outcome is then `NeedsChoice`, and [`Combat::choose`] carries the turn end on.
    ///
    /// Player side (`CombatManager.EndPlayerTurnPhaseOneInternal` and `FlushPlayerHand`,
    /// `CombatManager.cs:1518-1814`): the turn-end step runs first (Ethereal cards are exhausted,
    /// then each status or curse with a turn-end effect, such as Burn, takes effect and is
    /// discarded; see `finish_turn_end`), then the rest of the hand is discarded except Retain
    /// cards. A card that is both Ethereal and Retain is exhausted, because the Ethereal step
    /// comes first.
    ///
    /// Enemy side: its block is cleared at the start of its turn, then each living monster performs
    /// its move in slot order (`Combat::with_monsters`; a fight of dummies has none), and a win
    /// ends the turn there. `SwitchSides` then adds 1 to the round and the turn number
    /// (`CombatManager.cs:1852-1890`), and every monster rolls its next move
    /// (`Creature.PrepareForNextTurn`).
    pub fn end_turn(&mut self) -> Result<PlayOutcome, PlayError> {
        if self.pending.is_some() {
            return Err(PlayError::ChoicePending);
        }
        if self.side != Side::Player {
            return Err(PlayError::NotPlayerTurn);
        }
        if self.effects.is_none() {
            self.finish_turn_end();
            let outcome = self.resume();
            self.settle();
            return Ok(outcome);
        }
        // The frames run top first: Stampede, then the Howls from Beyond (powers listen before
        // cards), then the rest of the turn end.
        self.phase = TurnPhase::AutoPostPlay;
        self.stack.push(Frame::TurnEnd(TurnEndStep::Finish));
        let uids = self.howl_uids();
        self.stack.push(Frame::TurnEnd(TurnEndStep::Howls { uids }));
        if self.powers.is_some() {
            let left = self.player.power(hooks::id::STAMPEDE);
            if left > 0 {
                self.stack
                    .push(Frame::TurnEnd(TurnEndStep::Stampede { left }));
            }
        }
        let outcome = self.resume();
        self.settle();
        Ok(outcome)
    }

    /// One step of ending the turn (`TurnEndStep`); see `end_turn`.
    fn run_turn_end_step(&mut self, step: TurnEndStep) {
        match step {
            TurnEndStep::Stampede { left } => {
                // The picks go on one at a time, because an auto-played card can change the hand
                // (`StampedePower`'s loop awaits each `CardCmd.AutoPlay`). Once the fight is
                // decided the rest do nothing.
                if left <= 0 || self.over() {
                    return;
                }
                if left > 1 {
                    self.stack
                        .push(Frame::TurnEnd(TurnEndStep::Stampede { left: left - 1 }));
                }
                let attacks: Vec<u32> = self
                    .hand
                    .cards()
                    .iter()
                    .filter(|c| {
                        self.db.def(c.def).card_type == CardType::Attack
                            && !self.db.has(c, Keyword::Unplayable)
                    })
                    .map(|c| c.uid)
                    .collect();
                if let Some(pick) = self.rngs.shuffle.next_item_index(attacks.len()) {
                    self.auto_play_from_hand(attacks[pick]);
                }
            }
            TurnEndStep::Howls { mut uids } => {
                let Some(uid) = uids.pop_front() else {
                    return;
                };
                if !uids.is_empty() {
                    self.stack.push(Frame::TurnEnd(TurnEndStep::Howls { uids }));
                }
                let Some(pos) = self.exhaust.cards().iter().position(|c| c.uid == uid) else {
                    return;
                };
                let card = self.exhaust.remove_at(pos).expect("position is in range");
                self.play.push_bottom(card);
                self.stack.push(Frame::Queue {
                    cards: VecDeque::from([card]),
                    force_exhaust: false,
                });
            }
            TurnEndStep::Finish => self.finish_turn_end(),
        }
    }

    /// Moves a hand card to the play pile and queues its auto-play (`CardCmd.AutoPlay`).
    fn auto_play_from_hand(&mut self, uid: u32) {
        let Some(pos) = self.hand.cards().iter().position(|c| c.uid == uid) else {
            return;
        };
        let card = self.hand.remove_at(pos).expect("position is in range");
        self.play.push_bottom(card);
        self.stack.push(Frame::Queue {
            cards: VecDeque::from([card]),
            force_exhaust: false,
        });
    }

    /// The rest of the turn end, once the post-play phase is over (`CombatManager.cs:1559-1813`):
    /// `BeforeSideTurnEndEarly` and `BeforeSideTurnEnd`, then a win check; the turn-end step
    /// (`DoTurnEnd`) and a second win check; then the hand flush, the enemy side and the start of
    /// the next turn. A fight decided by one of the checks ends the turn there.
    fn finish_turn_end(&mut self) {
        self.phase = TurnPhase::End;
        self.relics_before_side_turn_end_very_early();
        self.before_player_turn_end_early();
        self.relics_before_side_turn_end_early();
        self.before_player_side_turn_end();
        if self.over() {
            return;
        }
        self.do_turn_end();
        if self.over() {
            return;
        }
        self.enchantments_before_flush();
        let flush = self.powers_should_flush() && self.relics_should_flush();
        let hand = self.hand.take_all();
        let mut kept = Vec::new();
        for card in hand {
            // `CombatManager.cs:1794-1800`: with `ShouldFlush` false every card is retained.
            if !flush || self.has_keyword(&card, Keyword::Retain) {
                kept.push(card);
            } else {
                self.discard.push_bottom(card);
            }
        }
        for card in kept {
            self.hand.push_bottom(card);
        }
        // `PlayerCombatState.EndOfTurnCleanup` after the flush (`CombatManager.cs:1813`).
        self.end_of_turn_cost_cleanup();
        self.after_player_turn_end();
        self.relics_after_side_turn_end();
        if self.over() {
            return;
        }
        // `SwitchFromPlayerToEnemySide` (`CombatManager.cs:1820-1850`): a relic that asks for an
        // extra turn keeps the side and moves the player's turn number but not the round, and the
        // enemy side is skipped (no block clear, no `AfterSideTurnEnd`, no monster turn).
        // The enemies keep their intents, since `PrepareForNextTurn` is skipped
        // (`CombatManager.cs:739-745`, `isExtraPlayerTurn`).
        // `Hook.ShouldTakeExtraTurn` is true when any listener says so (powers, then relics), and
        // `Hook.AfterTakingExtraTurn` then reaches every listener, so Ambergris and a ready
        // Pael's Eye both pay for the one extra turn.
        if self.powers_should_take_extra_turn() || self.relics_should_take_extra_turn() {
            self.turn += 1;
            self.powers_after_taking_extra_turn();
            self.relics_after_taking_extra_turn();
            self.begin_turn(true);
            return;
        }
        self.side = Side::Enemy;
        self.phase = TurnPhase::None;
        for i in self.enemy_order.clone() {
            if self.should_clear_block(Slot::Enemy(i)) {
                self.enemies[i].block = 0;
            }
        }
        // `Hook.BeforeSideTurnStart` for the enemy side, after the block clear.
        self.enemy_powers_before_side_turn_start();
        // `Hook.AfterSideTurnStart` for the enemy side, after the block clear and before any move.
        self.enemy_powers_after_side_turn_start();
        // `ExecuteEnemyTurn`: a decided fight skips `EndEnemyTurn` (`CombatManager.cs:1405-1438`).
        self.run_enemy_moves();
        if self.over() {
            return;
        }
        self.enemy_powers_before_side_turn_end_early();
        // `EndEnemyTurnInternal` ends with `Hook.AfterSideTurnEnd` (`CombatManager.cs:1699`).
        self.after_enemy_turn_end();
        // Demise can kill the last enemy at the end of its side's turn.
        if self.over() {
            return;
        }
        self.round += 1;
        self.turn += 1;
        self.begin_turn(false);
    }
}
