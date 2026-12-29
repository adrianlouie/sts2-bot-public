//! The card effect DSL: what a card does when played, as data.
//!
//! Sits between `card` (what a card *is*, from `data/<version>/cards.json`) and `combat` (which
//! runs the ops). A card's effect is code in the game (`CardModel.OnPlay`), so the shape of each
//! effect is hand-written in `sim/effects/<character>.toml`, read from the decompiled method, while
//! every number stays in the extracted vars: an op names the var it reads (`amount = "Damage"`),
//! so a patch that buffs a card needs no change here.
//!
//! A number is an `Amount`: a literal, a var, a calculated var (`CalculationBase + extra *
//! multiplier`, where only the multiplier is code, a `Quantity`), a reading of the fight, or one of
//! two amounts chosen by a `Cond`. Both lists are closed: a card that needs another reading stays
//! unimplemented until one is added, so the sim never guesses a rule.
//!
//! Four ops can pause a play: `choose_from_hand`, `choose_from_discard_to_draw_top` (the player
//! picks a card) and `auto_play_from_draw` (the cards it plays may ask in turn). A paused play is a
//! frame the combat resumes, remembering only the index of the op it stopped at, so these ops must
//! sit at the top level of a program, never inside `if`, `repeat` or `each`; the loader refuses a
//! program that nests one.
//!
//! Three ops make cards (step 4.2d), none of which pauses: `clone_self_to_discard` (Anger, Outrage),
//! `generate_from_pool` (Stoke, Infernal Blade: random cards of the character's pool) and
//! `transform_hand` (Primal Force: every Attack in the hand becomes another card).
//!
//! Step 4.3a adds `apply_power` with `increment_self_damage` (Crimson Mantle, Inferno) and
//! `exhaust_random_attack_add_damage_to_self` (Thrash). A hook a card's class overrides besides
//! `OnPlay` is code in `combat/card_hooks.rs` keyed by the card id, and the entry lists it in
//! `acknowledged_hooks`.
//!
//! A card entry has either `effects` (and optionally `upgraded_effects` for the upgraded card) or
//! `unimplemented = "<reason>"`. A card with no entry is unimplemented too. Anything the loader
//! does not understand is an error naming the card, never a guess: an unknown op, a var the card
//! does not have, a card the data does not know, or a file verified against another game version.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;

use serde::Deserialize;

use crate::card::{CardDb, CardIdx, CardTag, CardType};

/// Whom an op affects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// The enemy the player chose when playing the card.
    Chosen,
    /// Every living enemy.
    AllEnemies,
    /// An enemy picked by the `targets` stream, once per hit.
    RandomEnemy,
    /// The player.
    #[serde(rename = "self")]
    Player,
    /// The player first, then every living enemy (`CombatState.Creatures` is the allies then the
    /// enemies; Foul Potion hits all of them). Only a potion's damage op takes it.
    AllCreatures,
}

/// A reading of the fight's state, the one piece of a calculated amount or condition that is code
/// in the game (the `WithMultiplier` lambda of a `CalculatedVar`, or a check inside `OnPlay`).
/// A closed list: a card that needs another reading is unimplemented until one is added.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "of", rename_all = "snake_case", deny_unknown_fields)]
pub enum Quantity {
    /// The X an X-cost card was played with (`ResolveEnergyXValue`).
    X,
    /// Cards in the exhaust pile (`PileType.Exhaust.GetPile(owner).Cards.Count`).
    ExhaustPileSize,
    /// The player's block (`Owner.Creature.Block`).
    PlayerBlock,
    /// Stacks of a power on the player (`GetPowerAmount<T>`); `floor_zero` is `Math.Max(0, ..)`.
    PlayerPower {
        /// The power's id, e.g. `STRENGTH_POWER`.
        power: String,
        /// Read a negative stack count as 0.
        #[serde(default)]
        floor_zero: bool,
    },
    /// Stacks of a power on the chosen target, 0 without one (`Target?.GetPowerAmount<T>() ?? 0`).
    TargetPower {
        /// The power's id, e.g. `VULNERABLE_POWER`.
        power: String,
    },
    /// Cards carrying a tag in every pile of the fight, the play pile included
    /// (`PlayerCombatState.AllCards`), so the card being played counts itself.
    CardsWithTagInCombat {
        /// The tag, e.g. `Strike`.
        tag: CardTag,
    },
    /// 1 plus the times the player lost HP past block this combat (Tear Asunder's
    /// `CalculatedHits`: `1 + DamageReceivedEntry.Count(UnblockedDamage > 0)`).
    OnePlusUnblockedHitsTaken,
    /// Cards the current play has exhausted so far (Fiend Fire's `cardCount`).
    ExhaustedByThisPlay,
}

/// A condition an op or an amount depends on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "cond", rename_all = "snake_case", deny_unknown_fields)]
pub enum Cond {
    /// The chosen target is alive (`Target.IsAlive`).
    TargetAlive,
    /// The chosen target has more than 0 stacks of a power (`HasPower<T>`).
    TargetHasPower {
        /// The power's id.
        power: String,
    },
    /// The player lost HP past block earlier this turn (Spite's `LostHpThisTurn`).
    LostHpThisTurn,
    /// A card was exhausted earlier this turn (Evil Eye's `WasCardExhaustedThisTurn`).
    CardExhaustedThisTurn,
    /// `left` is at least `right` (Pact's End's `CanDealDamage`).
    AtLeast {
        /// The reading.
        left: Quantity,
        /// What it is compared with.
        right: Amount,
    },
    /// The last attack of this play killed a target (Feed's `WasTargetKilled`).
    LastAttackKilled,
    /// Every condition holds.
    All {
        /// The conditions.
        conds: Vec<Cond>,
    },
}

/// A number an op reads.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Amount {
    /// A literal, for the numbers the game hard-codes in `OnPlay` (Barricade applies 1).
    Literal(i32),
    /// A var of the card by name (`Damage`, `Cards`, ...), at the card's upgrade level.
    Var(String),
    /// `CalculatedVar.Calculate`: `CalculationBase + extra * multiplier` (`CalculatedVar.cs:62-70`).
    /// The base and the extra are the card's own vars; `ExtraDamage` for `CalculatedDamage`,
    /// `CalculationExtra` for every other calculated var (`CalculatedDamageVar.GetExtraVar`).
    Calculated {
        /// The calculated var, e.g. `CalculatedDamage`.
        calculated: String,
        /// The part that is code in the game.
        multiplier: Quantity,
    },
    /// A reading of the fight's state used as a number.
    Read {
        /// The reading.
        read: Quantity,
    },
    /// An amount with its sign flipped (Friendship's `-StrengthPower`).
    Negated {
        /// The amount to negate.
        negate: Box<Amount>,
    },
    /// The sum of amounts (Cascade's `X + 1` when upgraded).
    Sum {
        /// The amounts added together.
        sum: Vec<Amount>,
    },
    /// One amount or another (Dismantle's `hitCount`).
    If {
        /// The condition.
        when: Box<Cond>,
        /// The amount when it holds.
        then: Box<Amount>,
        /// The amount when it does not.
        otherwise: Box<Amount>,
    },
}

/// Which hand cards an `exhaust_hand` op takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandFilter {
    /// Every card (Fiend Fire).
    All,
    /// Every card that is not an Attack (Second Wind).
    NonAttack,
}

/// What a chosen hand card undergoes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandChoice {
    /// It is exhausted (Brand, Burning Pact, upgraded True Grit): `CardSelectCmd.FromHand`.
    Exhaust,
    /// It is upgraded (Armaments): `CardSelectCmd.FromHandForUpgrade`, which only offers cards
    /// that can still be upgraded.
    Upgrade,
    /// It costs 0 for the rest of the fight (`CardModel.SetToFreeThisCombat`, Touch of Insanity).
    /// Only a card that costs energy or stars can be picked (`CostsEnergyOrStars`): an X card, a
    /// card that is already free and a card with no cost are not offered.
    FreeThisCombat,
}

/// What `choose_any_from_hand` does with the cards picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnyHandChoice {
    /// Each is exhausted (`CardCmd.Exhaust`, Ashwater).
    Exhaust,
    /// They are discarded and as many cards are drawn (`CardCmd.DiscardAndDraw`, Gambler's Brew).
    DiscardAndDraw,
}

/// Which pile a `choose_from_pile` op picks from, and what the card does on its way to the hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PileChoice {
    /// The discard pile; the card is free this turn (Liquid Memories).
    DiscardFree,
    /// The draw pile, offered sorted by rarity and id so the draw order stays hidden; the card
    /// keeps its cost (Droplet of Precognition).
    Draw,
}

/// Which card pool a `choose_generated_card` op rolls from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenPool {
    /// The player character's pool (`Owner.Character.CardPool`), as `generate_from_pool` uses.
    Character,
    /// The colorless pool (`ModelDb.CardPool<ColorlessCardPool>()`, Colorless Potion).
    Colorless,
}

/// One step of a card's effect, in the order the game's `OnPlay` runs it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// `DamageCmd.Attack(amount).WithHitCount(hits).Targeting(..)`.
    Damage {
        /// Damage per hit.
        amount: Amount,
        /// Number of hits; 1 when absent.
        #[serde(default)]
        hits: Option<Amount>,
        /// Who is hit.
        target: Target,
    },
    /// `CreatureCmd.GainBlock(player, amount)`.
    Block {
        /// Block gained.
        amount: Amount,
    },
    /// `CardPileCmd.Draw(player, n)`.
    Draw {
        /// Cards to draw.
        amount: Amount,
    },
    /// `PlayerCmd.GainEnergy(amount)`.
    GainEnergy {
        /// Energy gained.
        amount: Amount,
    },
    /// `CreatureCmd.Damage(player, amount, Unblockable | Unpowered | Move)`: the player loses HP,
    /// block does not help.
    LoseHp {
        /// HP lost.
        amount: Amount,
    },
    /// `CreatureCmd.Heal(player, amount)`.
    Heal {
        /// HP restored, up to max HP.
        amount: Amount,
    },
    /// `CreatureCmd.Heal(player, MaxHp * percent / 100)` (Blood Potion). The game adds the decimal to
    /// the HP and truncates the sum (`Creature.SetCurrentHpInternal`), so the heal is the integer
    /// part.
    HealPercentMaxHp {
        /// The percentage of max HP restored.
        percent: Amount,
        /// Heals at least 1 HP (`Math.Max(MaxHp * 0.3m, 1m)`, Fairy in a Bottle).
        #[serde(default)]
        at_least_one: bool,
    },
    /// `CreatureCmd.GainMaxHp(player, amount)`.
    GainMaxHp {
        /// Max HP (and HP) gained.
        amount: Amount,
    },
    /// `PowerCmd.Apply<T>(target, amount)`.
    ApplyPower {
        /// The power's id in `data/<version>/powers.json`, e.g. `VULNERABLE_POWER`.
        power: String,
        /// Stacks added.
        amount: Amount,
        /// Who gets the power (`random_enemy` is not allowed).
        target: Target,
        /// Calls `IncrementSelfDamage` on the power afterwards (Crimson Mantle, Inferno): its
        /// self-damage grows by 1 with every play, whatever the stacks.
        #[serde(default)]
        increment_self_damage: bool,
    },
    /// An `if` around ops.
    If {
        /// The condition.
        when: Cond,
        /// The ops that run when it holds.
        then: Vec<Op>,
    },
    /// A `for` loop around ops, e.g. Evil Eye's block gained once or twice.
    Repeat {
        /// How many times.
        times: Amount,
        /// The ops of one round.
        ops: Vec<Op>,
    },
    /// `rng.CombatCardSelection.NextItem(hand)` then `CardCmd.Exhaust` (Cinder); nothing happens
    /// (and nothing is drawn from the stream) when the hand is empty.
    ExhaustRandomFromHand,
    /// Thrash: picks a random Attack in the hand with `rng.CombatCardSelection`, adds that card's
    /// damage, as the modifiers change it for the player, to this card's own `Damage` for the rest
    /// of the fight, and exhausts it. Nothing happens, and nothing is drawn, with no Attack in hand.
    ExhaustRandomAttackAddDamageToSelf,
    /// Exhausts a snapshot of the hand, running `each` after every card (Fiend Fire, Second Wind).
    ExhaustHand {
        /// Which cards.
        filter: HandFilter,
        /// Ops run after each exhaust, e.g. the block of Second Wind.
        #[serde(default)]
        each: Vec<Op>,
    },
    /// Draws one card at a time while it is of this type and the hand has room (Pillage's
    /// `do { Draw } while (..)`); the first draw is unconditional.
    DrawWhileType {
        /// The type that keeps the loop going.
        card_type: CardType,
    },
    /// The player picks one card from the hand and it is exhausted or upgraded. Nothing is asked
    /// when there is no candidate, and the only candidate is taken without asking, as the game does
    /// for a selection of exactly one (`CardSelectCmd.FromHand`, `:817-870`). Pauses the play.
    ChooseFromHand {
        /// What happens to the chosen card.
        then: HandChoice,
    },
    /// Upgrades every upgradable card in the hand (upgraded Armaments, `CardCmd.Upgrade`).
    UpgradeHand,
    /// The player picks a discard-pile card and it goes on top of the draw pile (Headbutt,
    /// `CardSelectCmd.FromCombatPile`, `:449-528`). Pauses the play.
    ChooseFromDiscardToDrawTop,
    /// Takes `count` cards off the top of the draw pile, reshuffling the discard pile in when it
    /// runs dry, then plays each for free at random targets (`CardPileCmd.AutoPlayFromDrawPile`,
    /// `:1145-1180`). `force_exhaust` exhausts every one afterwards (Havoc). Pauses the play.
    AutoPlayFromDraw {
        /// How many cards.
        count: Amount,
        /// Exhaust the cards after they play.
        #[serde(default)]
        force_exhaust: bool,
    },
    /// The player picks one card of a combat pile and it goes to the hand, or to the discard pile
    /// when the hand is full (`CardSelectCmd.FromCombatPile` with one pick, then
    /// `CardPileCmd.Add(Hand)`). Nothing is asked for an empty pile, and a single card is taken
    /// without asking. A move between piles is not a card entering combat. Pauses the play.
    ChooseFromPile {
        /// The pile, and what the card undergoes.
        pile: PileChoice,
    },
    /// The player picks up to `count` cards of the discard pile, none included, and they go to the
    /// hand, as many as fit (`CardSelectCmd.FromCombatPile` with `min 0`, then
    /// `CardPileCmd.Add(Hand)`: Neow's Fury). The count is capped by the room in the hand first and
    /// nothing is asked for 0. With `min 0` the game asks even for one card. Pauses the play.
    ChooseUpToFromDiscard {
        /// The most cards that may be picked.
        count: Amount,
    },
    /// The player picks any number of hand cards, none included, and `then` happens to them
    /// (`CardSelectCmd.FromHand` with `min 0`: the game asks whenever the hand is not empty, even
    /// for one card). Pauses the play.
    ChooseAnyFromHand {
        /// What happens to the picked cards.
        then: AnyHandChoice,
    },
    /// Rolls `count` distinct cards of a pool (optionally one type) on the `combat_card_generation`
    /// stream and offers them: the player adds one to the hand, free this turn, or skips
    /// (`CardSelectCmd.FromChooseACardScreen(canSkip: true)`, then `SetToFreeThisTurn` and
    /// `AddGeneratedCardToCombat`; Attack, Skill, Power and Colorless Potion). It always asks, even
    /// for one card, and asks nothing when the pool is empty. Pauses the play.
    ChooseGeneratedCard {
        /// Where the cards come from.
        pool: GenPool,
        /// Only cards of this type.
        #[serde(default)]
        card_type: Option<CardType>,
        /// How many cards are offered (3).
        count: Amount,
    },
    /// Moves every hand card to the bottom of the draw pile, in hand order
    /// (`CardPileCmd.Add(hand cards, Draw)`, Bottled Potential). Nothing moves once the fight is
    /// ending (`CardPileCmd.Add` refuses a combat pile then).
    HandToDrawBottom,
    /// Fills every empty belt slot with a random potion, one roll and one procure at a time, and
    /// stops at the first refusal (`EntropicBrew.OnUse`, `DelicateFrond.BeforeCombatStart`). Each
    /// roll is `PotionFactory.CreateRandomPotionOutOfCombat` on `combat_potion_generation`.
    FillBeltWithRandomPotions,
    /// Shuffles the discard pile and the draw pile into one draw pile, whether or not the draw pile
    /// is empty (`CardPileCmd.Shuffle`, Bottled Potential). It draws from the `shuffle` stream and
    /// does nothing once the fight is decided.
    Shuffle,
    /// Gives every hand card that has an energy cost, X cards and cards with no cost excepted, a
    /// cost of `combat_energy_costs.NextInt(4)` until it is played or the turn ends, one roll per
    /// card in hand order (`SneckoOil.OnUse`).
    RandomizeHandCosts,
    /// Every card in the fight with this tag plays one more time from now on
    /// (`CardModel.BaseReplayCount++`, Soldier's Stew). Cards made later do not have it; a clone of
    /// a card that has it does.
    AddReplayToTagged {
        /// The tag, e.g. `Strike`.
        tag: CardTag,
    },
    /// Adds an exact copy of the played card to the bottom of the discard pile (Anger; Outrage
    /// makes one per living player, which is one in a one-player fight). The copy keeps the
    /// upgrade, what the card has grown by and a free-this-turn cost (`CardModel.CreateClone`,
    /// `CardModel.cs:2182`). Nothing is added once the fight is decided
    /// (`CardPileCmd.AddGeneratedCardsToCombat`, `:281-313`).
    CloneSelfToDiscard,
    /// Adds random cards of the character's pool to the hand, or to the discard pile when the hand
    /// is full (`CardFactory.GetForCombat` and `GetDistinctForCombat`, `CardFactory.cs:119-145`),
    /// drawing on the `combat_card_generation` stream.
    GenerateFromPool {
        /// How many cards.
        count: Amount,
        /// Only cards of this type (Infernal Blade: Attacks).
        #[serde(default)]
        card_type: Option<CardType>,
        /// Distinct cards, by shuffling the whole list and taking the first `count`
        /// (`TakeRandom`); otherwise one independent pick per card, repeats allowed.
        #[serde(default)]
        distinct: bool,
        /// Upgrade the new cards that can be upgraded (upgraded Stoke).
        #[serde(default)]
        upgraded: bool,
        /// Make each card cost 0 until it is played or the turn ends (`SetToFreeThisTurn`).
        #[serde(default)]
        free_this_turn: bool,
    },
    /// Replaces every card of this type in the hand with a new `into`, at the same hand index
    /// (Primal Force, `CardCmd.Transform`, `CardCmd.cs:371-511`). It draws no RNG and does not
    /// check the hand size, because nothing is added to it.
    TransformHand {
        /// Which hand cards are replaced.
        card_type: CardType,
        /// The card id they become (Giant Rock); the loader checks it exists.
        into: String,
        /// Upgrade the new cards (upgraded Primal Force).
        #[serde(default)]
        upgraded: bool,
    },
    /// Adds to a var of this very card for the rest of the fight (Rampage's `Damage += Increase`).
    AddToOwnVar {
        /// The var that grows.
        var: String,
        /// How much it grows by.
        amount: Amount,
    },
}

/// The var a calculated var multiplies: `ExtraDamage` for `CalculatedDamage`, `CalculationExtra`
/// for every other (`CalculatedDamageVar.GetExtraVar`, `CalculatedVar.GetExtraVar`).
pub fn calculated_extra_var(calculated: &str) -> &'static str {
    if calculated == "CalculatedDamage" {
        "ExtraDamage"
    } else {
        "CalculationExtra"
    }
}

impl Quantity {
    fn power_ids(&self) -> Vec<&str> {
        match self {
            Quantity::PlayerPower { power, .. } | Quantity::TargetPower { power } => {
                vec![power.as_str()]
            }
            _ => vec![],
        }
    }
}

impl Cond {
    fn collect(&self, vars: &mut Vec<String>, powers: &mut Vec<String>) {
        match self {
            Cond::TargetHasPower { power } => powers.push(power.clone()),
            Cond::AtLeast { left, right } => {
                powers.extend(left.power_ids().into_iter().map(str::to_string));
                right.collect(vars, powers);
            }
            Cond::All { conds } => conds.iter().for_each(|c| c.collect(vars, powers)),
            Cond::TargetAlive
            | Cond::LostHpThisTurn
            | Cond::CardExhaustedThisTurn
            | Cond::LastAttackKilled => {}
        }
    }
}

impl Amount {
    /// The card vars this amount reads and the power ids it mentions.
    fn collect(&self, vars: &mut Vec<String>, powers: &mut Vec<String>) {
        match self {
            Amount::Literal(_) => {}
            Amount::Var(name) => vars.push(name.clone()),
            Amount::Calculated {
                calculated,
                multiplier,
            } => {
                vars.push(calculated.clone());
                vars.push("CalculationBase".to_string());
                vars.push(calculated_extra_var(calculated).to_string());
                powers.extend(multiplier.power_ids().into_iter().map(str::to_string));
            }
            Amount::Read { read } => {
                powers.extend(read.power_ids().into_iter().map(str::to_string));
            }
            Amount::Negated { negate } => negate.collect(vars, powers),
            Amount::Sum { sum } => sum.iter().for_each(|a| a.collect(vars, powers)),
            Amount::If {
                when,
                then,
                otherwise,
            } => {
                when.collect(vars, powers);
                then.collect(vars, powers);
                otherwise.collect(vars, powers);
            }
        }
    }
}

impl Op {
    /// The amounts this op reads directly (not those of nested ops).
    fn amounts(&self) -> Vec<&Amount> {
        match self {
            Op::Damage { amount, hits, .. } => std::iter::once(amount).chain(hits.iter()).collect(),
            Op::Block { amount }
            | Op::Draw { amount }
            | Op::GainEnergy { amount }
            | Op::LoseHp { amount }
            | Op::Heal { amount }
            | Op::HealPercentMaxHp {
                percent: amount, ..
            }
            | Op::GainMaxHp { amount }
            | Op::ApplyPower { amount, .. }
            | Op::AddToOwnVar { amount, .. } => vec![amount],
            Op::Repeat { times, .. } => vec![times],
            Op::AutoPlayFromDraw { count, .. }
            | Op::GenerateFromPool { count, .. }
            | Op::ChooseGeneratedCard { count, .. }
            | Op::ChooseUpToFromDiscard { count } => vec![count],
            Op::If { .. }
            | Op::ChooseFromHand { .. }
            | Op::ChooseFromPile { .. }
            | Op::ChooseAnyFromHand { .. }
            | Op::HandToDrawBottom
            | Op::Shuffle
            | Op::FillBeltWithRandomPotions
            | Op::RandomizeHandCosts
            | Op::AddReplayToTagged { .. }
            | Op::UpgradeHand
            | Op::ChooseFromDiscardToDrawTop
            | Op::ExhaustRandomFromHand
            | Op::ExhaustRandomAttackAddDamageToSelf
            | Op::ExhaustHand { .. }
            | Op::DrawWhileType { .. }
            | Op::CloneSelfToDiscard
            | Op::TransformHand { .. } => vec![],
        }
    }

    /// The ops nested inside this one.
    fn children(&self) -> &[Op] {
        match self {
            Op::If { then, .. } => then,
            Op::Repeat { ops, .. } => ops,
            Op::ExhaustHand { each, .. } => each,
            _ => &[],
        }
    }

    /// This op and every op nested in it, in order.
    pub(crate) fn walk<'a>(&'a self, out: &mut Vec<&'a Op>) {
        out.push(self);
        for child in self.children() {
            child.walk(out);
        }
    }

    /// The vars read by this op and the ops nested in it, and every power id it names.
    pub(crate) fn collect_all(&self) -> (Vec<String>, Vec<String>) {
        let mut ops = Vec::new();
        self.walk(&mut ops);
        let (mut vars, mut powers) = (Vec::new(), Vec::new());
        for op in ops {
            for amount in op.amounts() {
                amount.collect(&mut vars, &mut powers);
            }
            match op {
                Op::ApplyPower { power, .. } => powers.push(power.clone()),
                Op::If { when, .. } => when.collect(&mut vars, &mut powers),
                Op::AddToOwnVar { var, .. } => vars.push(var.clone()),
                _ => {}
            }
        }
        (vars, powers)
    }

    /// Whether this op can stop a play and wait (a choice, or auto-played cards that may ask).
    pub fn pauses(&self) -> bool {
        matches!(
            self,
            Op::ChooseFromHand { .. }
                | Op::ChooseFromDiscardToDrawTop
                | Op::ChooseGeneratedCard { .. }
                | Op::ChooseFromPile { .. }
                | Op::ChooseUpToFromDiscard { .. }
                | Op::ChooseAnyFromHand { .. }
                | Op::AutoPlayFromDraw { .. }
        )
    }

    /// Whether this op acts on the card being played (Rampage's growth, Anger's clone). A potion
    /// has no card, so the potion loader refuses such an op instead of reaching `unreachable!` in
    /// `PlayCtx::card` when the potion is used.
    pub(crate) fn needs_card(&self) -> bool {
        matches!(
            self,
            Op::CloneSelfToDiscard
                | Op::AddToOwnVar { .. }
                | Op::ExhaustRandomAttackAddDamageToSelf
        )
    }

    /// Whether this op only makes sense in a potion program: it fills the belt, or hits the player
    /// too (Foul Potion). The card loader refuses it, so `Combat::attack` never sees it.
    pub(crate) fn needs_potion(&self) -> bool {
        matches!(
            self,
            Op::FillBeltWithRandomPotions
                | Op::Damage {
                    target: Target::AllCreatures,
                    ..
                }
        )
    }

    /// Whether an op nested inside this one can pause, which a frame cannot resume.
    fn nests_a_pause(&self) -> bool {
        self.children().iter().any(|child| {
            let mut ops = Vec::new();
            child.walk(&mut ops);
            ops.iter().any(|op| op.pauses())
        })
    }

    /// What is wrong with this op (or one nested in it) independent of any card, if anything.
    pub(crate) fn problem(&self) -> Option<&'static str> {
        if self.nests_a_pause() {
            return Some("an op that pauses the play must be at the top level of the program");
        }
        let mut ops = Vec::new();
        self.walk(&mut ops);
        ops.into_iter().find_map(|op| match op {
            Op::Damage {
                target: Target::Player,
                ..
            } => Some("`damage` cannot target `self`; use `lose_hp`"),
            Op::ApplyPower {
                target: Target::RandomEnemy,
                ..
            } => Some("`apply_power` cannot target `random_enemy`"),
            _ => None,
        })
    }
}

/// Whether the sim can play a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectStatus<'a> {
    /// The card has an effect program.
    Simulated,
    /// The card is not simulated, for this reason.
    Unimplemented(&'a str),
}

/// Why an effect file could not be used.
#[derive(Debug)]
pub enum EffectDbError {
    /// The file could not be read.
    Io(String),
    /// The file is not valid TOML of the expected shape (the text names the card when it can).
    Parse(String),
    /// The file was verified against another game version than the card data's.
    VersionMismatch {
        /// Version the file says it was read from.
        effects: String,
        /// Version of the card data.
        cards: String,
    },
    /// An entry names a card the data does not have.
    UnknownCard(String),
    /// Two effect files both define the card, so which one wins would be a guess.
    DuplicateCard(String),
    /// An op reads a var the card does not have at an upgrade level.
    UnknownVar {
        /// The card.
        card: String,
        /// The var.
        var: String,
        /// Upgrade level where it is missing.
        level: u8,
    },
    /// An entry is malformed: both `effects` and `unimplemented`, neither, or no `source`.
    BadEntry {
        /// The card.
        card: String,
        /// What is wrong.
        problem: String,
    },
}

impl fmt::Display for EffectDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EffectDbError::Io(e) => write!(f, "cannot read effect file: {e}"),
            EffectDbError::Parse(e) => write!(f, "cannot parse effect file: {e}"),
            EffectDbError::VersionMismatch { effects, cards } => write!(
                f,
                "effect file was verified against {effects} but the card data is {cards}"
            ),
            EffectDbError::UnknownCard(id) => write!(f, "effect entry for unknown card {id}"),
            EffectDbError::DuplicateCard(id) => {
                write!(f, "card {id} is defined in more than one effect file")
            }
            EffectDbError::UnknownVar { card, var, level } => {
                write!(f, "card {card} has no var {var:?} at upgrade level {level}")
            }
            EffectDbError::BadEntry { card, problem } => write!(f, "card {card}: {problem}"),
        }
    }
}

impl std::error::Error for EffectDbError {}

#[derive(Deserialize)]
struct RawFile {
    verified_against: String,
    cards: BTreeMap<String, toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCard {
    source: Option<String>,
    effects: Option<Vec<Op>>,
    upgraded_effects: Option<Vec<Op>>,
    /// Hooks other than `OnPlay` and `OnUpgrade` the game's class overrides, that this entry
    /// knowingly does not need or does by other means (a comment in the file says why).
    acknowledged_hooks: Option<Vec<String>>,
    unimplemented: Option<String>,
}

#[derive(Debug, Clone)]
enum Entry {
    Program {
        base: Vec<Op>,
        upgraded: Option<Vec<Op>>,
    },
    Unimplemented(String),
}

/// The effect programs of a set of cards.
#[derive(Debug, Clone)]
pub struct EffectDb {
    verified_against: String,
    entries: HashMap<CardIdx, Entry>,
}

impl EffectDb {
    /// Reads an effect file and checks it against the card data.
    pub fn load(path: &Path, cards: &CardDb) -> Result<Self, EffectDbError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| EffectDbError::Io(format!("{}: {e}", path.display())))?;
        Self::from_toml_str(&text, cards)
    }

    /// Reads several effect files into one database (a character's cards plus the status and curse
    /// cards every character shares). Each file is checked on its own, and a card defined in two
    /// files is an error.
    pub fn load_all(paths: &[&Path], cards: &CardDb) -> Result<Self, EffectDbError> {
        let texts = paths
            .iter()
            .map(|path| {
                std::fs::read_to_string(path)
                    .map_err(|e| EffectDbError::Io(format!("{}: {e}", path.display())))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        Self::from_toml_strs(&texts, cards)
    }

    /// [`EffectDb::load_all`] for the text of the files.
    pub fn from_toml_strs(texts: &[&str], cards: &CardDb) -> Result<Self, EffectDbError> {
        let mut merged: Option<EffectDb> = None;
        for text in texts {
            let one = Self::from_toml_str(text, cards)?;
            let Some(all) = merged.as_mut() else {
                merged = Some(one);
                continue;
            };
            for (idx, entry) in one.entries {
                if all.entries.insert(idx, entry).is_some() {
                    return Err(EffectDbError::DuplicateCard(cards.def(idx).id.clone()));
                }
            }
        }
        merged.ok_or_else(|| EffectDbError::Io("no effect files given".to_string()))
    }

    /// Parses the text of an effect file and checks it against the card data.
    pub fn from_toml_str(text: &str, cards: &CardDb) -> Result<Self, EffectDbError> {
        let raw: RawFile = toml::from_str(text).map_err(|e| EffectDbError::Parse(e.to_string()))?;
        if raw.verified_against != cards.game_version() {
            return Err(EffectDbError::VersionMismatch {
                effects: raw.verified_against,
                cards: cards.game_version().to_string(),
            });
        }
        let mut entries = HashMap::new();
        for (id, value) in raw.cards {
            let idx = cards
                .idx(&id)
                .map_err(|_| EffectDbError::UnknownCard(id.clone()))?;
            let card: RawCard = value
                .try_into()
                .map_err(|e| EffectDbError::Parse(format!("card {id}: {e}")))?;
            entries.insert(idx, Self::entry(&id, idx, card, cards)?);
        }
        Ok(EffectDb {
            verified_against: raw.verified_against,
            entries,
        })
    }

    fn entry(
        id: &str,
        idx: CardIdx,
        card: RawCard,
        cards: &CardDb,
    ) -> Result<Entry, EffectDbError> {
        let bad = |problem: &str| EffectDbError::BadEntry {
            card: id.to_string(),
            problem: problem.to_string(),
        };
        let def = cards.def(idx);
        match (card.effects, card.unimplemented) {
            (Some(_), Some(_)) => Err(bad("has both `effects` and `unimplemented`")),
            (None, None) => Err(bad("has neither `effects` nor `unimplemented`")),
            (None, Some(reason)) if reason.trim().is_empty() => Err(bad("empty reason")),
            (None, Some(_)) if card.upgraded_effects.is_some() => {
                Err(bad("`upgraded_effects` without `effects`"))
            }
            (None, Some(reason)) => Ok(Entry::Unimplemented(reason)),
            (Some(base), None) => {
                if card.source.as_deref().is_none_or(|s| s.trim().is_empty()) {
                    return Err(bad(
                        "needs a `source`, the decompiled method it was read from",
                    ));
                }
                if def.upgrade_in_effect_code
                    && def.upgraded.is_some()
                    && card.upgraded_effects.is_none()
                {
                    return Err(bad(
                        "applies its upgrade inside OnPlay, so it needs `upgraded_effects`",
                    ));
                }
                let acknowledged = card.acknowledged_hooks.unwrap_or_default();
                if let Some(hook) = def.overrides.iter().find(|o| {
                    !matches!(o.as_str(), "OnPlay" | "OnUpgrade") && !acknowledged.contains(o)
                }) {
                    return Err(bad(&format!(
                        "overrides {hook}, which an `OnPlay` program does not cover; \
                         list it in `acknowledged_hooks` once it is handled or irrelevant"
                    )));
                }
                Self::check_cards(id, &base, card.upgraded_effects.as_deref(), cards)?;
                Self::check_vars(id, def.stats(0).vars.keys(), &base, 0)?;
                if let Some(up) = &card.upgraded_effects {
                    Self::check_vars(id, def.stats(1).vars.keys(), up, 1)?;
                } else if def.upgraded.is_some() {
                    Self::check_vars(id, def.stats(1).vars.keys(), &base, 1)?;
                }
                Ok(Entry::Program {
                    base,
                    upgraded: card.upgraded_effects,
                })
            }
        }
    }

    /// Every card an op turns cards into must exist in the data.
    fn check_cards(
        card: &str,
        base: &[Op],
        upgraded: Option<&[Op]>,
        cards: &CardDb,
    ) -> Result<(), EffectDbError> {
        let mut ops = Vec::new();
        for op in base.iter().chain(upgraded.into_iter().flatten()) {
            op.walk(&mut ops);
        }
        for op in ops {
            if let Op::TransformHand { into, .. } = op {
                cards.idx(into).map_err(|_| EffectDbError::BadEntry {
                    card: card.to_string(),
                    problem: format!("`transform_hand` into unknown card {into}"),
                })?;
            }
        }
        Ok(())
    }

    fn check_vars<'a>(
        card: &str,
        vars: impl Iterator<Item = &'a String>,
        ops: &[Op],
        level: u8,
    ) -> Result<(), EffectDbError> {
        let have: Vec<&String> = vars.collect();
        for op in ops {
            if let Some(problem) = op.problem() {
                return Err(EffectDbError::BadEntry {
                    card: card.to_string(),
                    problem: problem.to_string(),
                });
            }
            let mut walked = Vec::new();
            op.walk(&mut walked);
            if walked.iter().any(|o| o.needs_potion()) {
                return Err(EffectDbError::BadEntry {
                    card: card.to_string(),
                    problem: "a card cannot run an op that only a potion program may use"
                        .to_string(),
                });
            }
            for name in op.collect_all().0 {
                if !have.iter().any(|v| v.as_str() == name) {
                    return Err(EffectDbError::UnknownVar {
                        card: card.to_string(),
                        var: name,
                        level,
                    });
                }
            }
        }
        Ok(())
    }

    /// The game version the file was read against.
    pub fn verified_against(&self) -> &str {
        &self.verified_against
    }

    /// Whether the card can be played, and if not why.
    pub fn status(&self, card: CardIdx) -> EffectStatus<'_> {
        match self.entries.get(&card) {
            Some(Entry::Program { .. }) => EffectStatus::Simulated,
            Some(Entry::Unimplemented(reason)) => EffectStatus::Unimplemented(reason),
            None => EffectStatus::Unimplemented("no effect entry"),
        }
    }

    /// Every power id any program applies, sorted and deduplicated: the list step 4.3 must give a
    /// behaviour (or at least a stack) to, and what a test checks against `powers.json`.
    pub fn referenced_powers(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .entries
            .values()
            .filter_map(|e| match e {
                Entry::Program { base, upgraded } => {
                    Some(base.iter().chain(upgraded.iter().flatten()))
                }
                Entry::Unimplemented(_) => None,
            })
            .flatten()
            .flat_map(|op| op.collect_all().1)
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// The ops to run when the card is played at an upgrade level, or `None` if unimplemented.
    pub fn program(&self, card: CardIdx, upgrade: u8) -> Option<&[Op]> {
        match self.entries.get(&card)? {
            Entry::Program { base, upgraded } => match (upgraded, upgrade) {
                (Some(up), 1..) => Some(up),
                _ => Some(base),
            },
            Entry::Unimplemented(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards() -> CardDb {
        CardDb::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/v0.111.1/cards.json"))
            .unwrap()
    }

    fn parse(body: &str) -> Result<EffectDb, EffectDbError> {
        EffectDb::from_toml_str(
            &format!("verified_against = \"v0.111.1\"\n[cards]\n{body}"),
            &cards(),
        )
    }

    const STRIKE: &str = r#"
[cards.STRIKE_IRONCLAD]
source = "StrikeIronclad.OnPlay"
effects = [{ op = "damage", amount = "Damage", target = "chosen" }]
"#;

    #[test]
    fn a_valid_entry_is_simulated_and_the_rest_are_not() {
        let db = parse(STRIKE).unwrap();
        let c = cards();
        let strike = c.idx("STRIKE_IRONCLAD").unwrap();
        assert_eq!(db.status(strike), EffectStatus::Simulated);
        assert_eq!(db.program(strike, 1).unwrap().len(), 1);
        let bash = c.idx("BASH").unwrap();
        assert_eq!(
            db.status(bash),
            EffectStatus::Unimplemented("no effect entry")
        );
        assert!(db.program(bash, 0).is_none());
    }

    #[test]
    fn an_unimplemented_entry_keeps_its_reason() {
        let db = parse("[cards.BASH]\nunimplemented = \"needs Vulnerable, TODO(4.3)\"").unwrap();
        let bash = cards().idx("BASH").unwrap();
        assert_eq!(
            db.status(bash),
            EffectStatus::Unimplemented("needs Vulnerable, TODO(4.3)")
        );
    }

    #[test]
    fn an_unknown_op_is_an_error_naming_the_card() {
        let err = parse(
            "[cards.BASH]\nsource = \"Bash.OnPlay\"\neffects = [{ op = \"explode\", amount = 1 }]",
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains("BASH") && text.contains("explode"), "{text}");
    }

    #[test]
    fn a_var_the_card_lacks_is_an_error() {
        let err = parse(&STRIKE.replace("\"Damage\"", "\"Dmg\"")).unwrap_err();
        assert!(matches!(err, EffectDbError::UnknownVar { ref var, level: 0, .. } if var == "Dmg"));
    }

    #[test]
    fn a_var_inside_a_negated_amount_is_checked_like_any_other() {
        let negated = STRIKE.replace("\"Damage\"", "{ negate = \"Dmg\" }");
        let err = parse(&negated).unwrap_err();
        assert!(matches!(err, EffectDbError::UnknownVar { ref var, level: 0, .. } if var == "Dmg"));
    }

    #[test]
    fn a_card_the_data_does_not_have_is_an_error() {
        let err = parse("[cards.NOT_A_CARD]\nunimplemented = \"x\"").unwrap_err();
        assert!(err.to_string().contains("NOT_A_CARD"));
    }

    #[test]
    fn transforming_into_a_card_the_data_does_not_have_is_an_error() {
        let entry = "[cards.PRIMAL_FORCE]\nsource = \"s\"\neffects = [{ op = \"transform_hand\", card_type = \"Attack\", into = \"NOT_A_CARD\" }]\nupgraded_effects = []";
        let err = parse(entry).unwrap_err();
        assert!(matches!(&err, EffectDbError::BadEntry { .. }));
        assert!(err.to_string().contains("NOT_A_CARD"));
    }

    #[test]
    fn load_all_rejects_a_card_in_two_files() {
        let one = format!("verified_against = \"v0.111.1\"\n[cards]\n{STRIKE}");
        let two = "verified_against = \"v0.111.1\"\n[cards.BASH]\nunimplemented = \"x\"";
        assert!(EffectDb::from_toml_strs(&[&one, two], &cards()).is_ok());
        let err = EffectDb::from_toml_strs(&[&one, &one], &cards()).unwrap_err();
        assert!(matches!(err, EffectDbError::DuplicateCard(ref id) if id == "STRIKE_IRONCLAD"));
    }

    #[test]
    fn a_file_for_another_game_version_is_refused() {
        let err =
            EffectDb::from_toml_str("verified_against = \"v0.1\"\n[cards]", &cards()).unwrap_err();
        assert!(matches!(err, EffectDbError::VersionMismatch { .. }));
    }

    #[test]
    fn malformed_entries_are_errors() {
        let both = "[cards.BASH]\nsource = \"s\"\neffects = []\nunimplemented = \"x\"";
        assert!(matches!(parse(both), Err(EffectDbError::BadEntry { .. })));
        assert!(matches!(
            parse("[cards.BASH]\nsource = \"s\""),
            Err(EffectDbError::BadEntry { .. })
        ));
        assert!(matches!(
            parse("[cards.BASH]\neffects = []"),
            Err(EffectDbError::BadEntry { .. })
        ));
        assert!(matches!(
            parse("[cards.BASH]\nunimplemented = \"  \""),
            Err(EffectDbError::BadEntry { .. })
        ));
    }

    #[test]
    fn a_card_with_a_hook_beyond_on_play_needs_it_acknowledged() {
        let drum = "[cards.DRUM_OF_BATTLE]\nsource = \"DrumOfBattle.OnPlay\"\neffects = [{ op = \"draw\", amount = \"Cards\" }]";
        let err = parse(drum).unwrap_err();
        assert!(err.to_string().contains("AfterCardExhausted"), "{err}");
        let ok = format!("{drum}\nacknowledged_hooks = [\"AfterCardExhausted\"]");
        assert!(parse(&ok).is_ok());
    }

    #[test]
    fn a_card_that_upgrades_in_code_needs_upgraded_effects() {
        let armaments = "[cards.ARMAMENTS]\nsource = \"Armaments.OnPlay\"\neffects = [{ op = \"block\", amount = \"Block\" }]";
        let err = parse(armaments).unwrap_err();
        assert!(err.to_string().contains("upgraded_effects"), "{err}");
        let ok =
            format!("{armaments}\nupgraded_effects = [{{ op = \"block\", amount = \"Block\" }}]");
        assert!(parse(&ok).is_ok());
    }

    #[test]
    fn an_unknown_quantity_or_condition_is_an_error_naming_the_card() {
        let q = "[cards.BODY_SLAM]\nsource = \"s\"\neffects = [{ op = \"damage\", amount = { calculated = \"CalculatedDamage\", multiplier = { of = \"enemy_count\" } }, target = \"chosen\" }]";
        let err = parse(q).unwrap_err().to_string();
        assert!(err.contains("BODY_SLAM"), "{err}");
        let c = "[cards.FEED]\nsource = \"s\"\neffects = [{ op = \"if\", when = { cond = \"moon_is_full\" }, then = [] }]";
        assert!(parse(c).unwrap_err().to_string().contains("FEED"));
    }

    #[test]
    fn a_calculated_amount_needs_the_cards_base_and_extra_vars() {
        // Strike has a `Damage` var but no `CalculationBase`, so it cannot calculate anything.
        let bad = "[cards.STRIKE_IRONCLAD]\nsource = \"s\"\neffects = [{ op = \"damage\", amount = { calculated = \"Damage\", multiplier = { of = \"x\" } }, target = \"chosen\" }]";
        let err = parse(bad).unwrap_err();
        assert!(
            matches!(err, EffectDbError::UnknownVar { ref var, .. } if var == "CalculationBase"),
            "{err}"
        );
    }

    #[test]
    fn vars_and_powers_inside_nested_ops_and_conditions_are_checked() {
        let bad_var = "[cards.FEED]\nsource = \"s\"\neffects = [{ op = \"if\", when = { cond = \"last_attack_killed\" }, then = [{ op = \"gain_max_hp\", amount = \"Nope\" }] }]";
        assert!(matches!(
            parse(bad_var),
            Err(EffectDbError::UnknownVar { ref var, .. }) if var == "Nope"
        ));
        let db = parse("[cards.MOLTEN_FIST]\nsource = \"s\"\neffects = [{ op = \"if\", when = { cond = \"target_has_power\", power = \"VULNERABLE_POWER\" }, then = [{ op = \"apply_power\", power = \"STRENGTH_POWER\", amount = 1, target = \"self\" }] }]").unwrap();
        assert_eq!(
            db.referenced_powers(),
            ["STRENGTH_POWER", "VULNERABLE_POWER"]
        );
    }

    #[test]
    fn an_op_that_pauses_the_play_must_be_at_the_top_level() {
        let nested = "[cards.BRAND]\nsource = \"s\"\neffects = [{ op = \"if\", when = { cond = \"last_attack_killed\" }, then = [{ op = \"choose_from_hand\", then = \"exhaust\" }] }]";
        let err = parse(nested).unwrap_err().to_string();
        assert!(err.contains("BRAND") && err.contains("top level"), "{err}");
        let deep = "[cards.BRAND]\nsource = \"s\"\neffects = [{ op = \"repeat\", times = 2, ops = [{ op = \"if\", when = { cond = \"target_alive\" }, then = [{ op = \"auto_play_from_draw\", count = 1 }] }] }]";
        assert!(parse(deep).unwrap_err().to_string().contains("top level"));
        let top = "[cards.BRAND]\nsource = \"s\"\neffects = [{ op = \"choose_from_hand\", then = \"exhaust\" }]";
        assert!(parse(top).is_ok());
    }

    #[test]
    fn a_sum_reads_the_vars_of_every_term() {
        let bad = "[cards.BURNING_PACT]\nsource = \"s\"\neffects = [{ op = \"draw\", amount = { sum = [\"Cards\", \"Nope\"] } }]";
        assert!(matches!(
            parse(bad),
            Err(EffectDbError::UnknownVar { ref var, .. }) if var == "Nope"
        ));
        let ok = "[cards.BURNING_PACT]\nsource = \"s\"\neffects = [{ op = \"draw\", amount = { sum = [\"Cards\", 1] } }]";
        assert!(parse(ok).is_ok());
    }
}
