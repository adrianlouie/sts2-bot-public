//! Card-level state and hooks: cost modifiers, and the five Ironclad cards whose classes override
//! hooks besides `OnPlay` (step 4.3a).
//!
//! A submodule of `combat`. A card's cost is its base plus *local modifiers* kept by uid in a side
//! table, so `CardInstance`, which the reshuffle sorts, gains no field (`CardEnergyCost`,
//! `CardEnergyCost.cs:94-120`: Absolute modifiers set the cost, Relative ones add to it, in the
//! order they were added, and the total never goes below 0). Which hook a card reacts to is code
//! keyed by its id, like the power behaviours in `hooks`; the numbers come from its extracted vars.
//! The `.toml` entry of each such card lists the hook in `acknowledged_hooks`, which the loader
//! demands, so a new hook override in a patch cannot slip by unnoticed.
//!
//! Hooks and the game's listener order: every card in the player's five piles listens
//! (`CombatState.IterateHookListeners`, `CombatState.cs:411-470`).

use super::hooks::{ValueProp, id};
use super::{Combat, HistoryKind, Slot};
use crate::card::{CardInstance, CardType, Keyword};

const DRUM_OF_BATTLE: &str = "DRUM_OF_BATTLE";
const HOWL_FROM_BEYOND: &str = "HOWL_FROM_BEYOND";
const MIDNIGHT: &str = "MIDNIGHT";
const STOMP: &str = "STOMP";

/// How a cost modifier changes a cost (`LocalCostType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CostKind {
    /// The cost becomes the amount.
    Set,
    /// The amount is added to the cost.
    Add,
}

/// One local cost modifier of one card (`LocalCostModifier`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CostMod {
    pub kind: CostKind,
    pub amount: i32,
    /// Wears off when the turn ends (`LocalCostModifierExpiration.EndOfTurn`).
    pub end_of_turn: bool,
    /// Wears off when the card has been played (`LocalCostModifierExpiration.WhenPlayed`).
    pub when_played: bool,
}

impl CostMod {
    /// `SetToFreeThisTurn`: cost 0 until played or the turn ends (`SetThisTurnOrUntilPlayed(0)`).
    pub(super) const FREE_THIS_TURN: CostMod = CostMod {
        kind: CostKind::Set,
        amount: 0,
        end_of_turn: true,
        when_played: true,
    };

    /// `EnergyCost.SetThisTurnOrUntilPlayed(cost)`: the cost becomes `cost` until the card is
    /// played or the turn ends.
    pub(super) fn set_this_turn_or_until_played(cost: i32) -> CostMod {
        CostMod {
            kind: CostKind::Set,
            amount: cost,
            end_of_turn: true,
            when_played: true,
        }
    }

    /// `EnergyCost.AddThisTurn(amount)`.
    fn add_this_turn(amount: i32) -> CostMod {
        CostMod {
            kind: CostKind::Add,
            amount,
            end_of_turn: true,
            when_played: false,
        }
    }

    /// `EnergyCost.SetThisCombat(cost)`: the cost becomes `cost` for the rest of the fight.
    pub(super) fn set_this_combat(cost: i32) -> CostMod {
        CostMod {
            kind: CostKind::Set,
            amount: cost,
            end_of_turn: false,
            when_played: false,
        }
    }

    /// `EnergyCost.AddUntilPlayed(amount)`: added to the cost until the card is played, across turns.
    pub(super) fn add_until_played(amount: i32) -> CostMod {
        CostMod {
            kind: CostKind::Add,
            amount,
            end_of_turn: false,
            when_played: true,
        }
    }

    /// `EnergyCost.AddThisCombat(amount)`: lasts the whole fight.
    fn add_this_combat(amount: i32) -> CostMod {
        CostMod {
            kind: CostKind::Add,
            amount,
            end_of_turn: false,
            when_played: false,
        }
    }

    /// The cost after this modifier (`LocalCostModifier.Modify`, without reduce-only).
    pub(super) fn apply(self, cost: i32) -> i32 {
        match self.kind {
            CostKind::Set => self.amount,
            CostKind::Add => cost + self.amount,
        }
    }
}

/// The hooks beyond `OnPlay` that the sim handles for a status or curse card, by hook name. The
/// coverage test (`tests/status_curse_coverage.rs`) compares this with the data's `overrides`, so
/// a patch that gives a card a new hook fails there instead of being ignored.
pub fn modelled_card_hooks(id: &str) -> &'static [&'static str] {
    const TURN_END: &[&str] = &["HasTurnEndInHandEffect", "OnTurnEndInHand"];
    match id {
        "BURN" | "DECAY" | "INFECTION" | "WITHER" | "TOXIC" | "BAD_LUCK" | "BECKON" | "DOUBT"
        | "SHAME" => TURN_END,
        "REGRET" => &[
            "BeforeSideTurnEnd",
            "HasTurnEndInHandEffect",
            "OnTurnEndInHand",
        ],
        "VOID" => &["AfterCardDrawn"],
        "NORMALITY" | "ENTHRALLED" => &["ShouldPlay"],
        _ => &[],
    }
}

impl Combat {
    /// Whether the card has a keyword: its own, one its enchantment gives or takes, or one it gained
    /// in this fight.
    pub(super) fn has_keyword(&self, card: &CardInstance, keyword: Keyword) -> bool {
        // A dupe has Exhaust removed (`CardModel.CreateDupe`, `RemoveKeyword`).
        if keyword == Keyword::Exhaust && self.dupes.contains(&card.uid) {
            return false;
        }
        match self.enchantment_keyword(card, keyword) {
            Some(has) => has,
            None => {
                self.db.has(card, keyword)
                    || self
                        .added_keywords
                        .get(&card.uid)
                        .is_some_and(|k| k.contains(&keyword))
            }
        }
    }

    /// Adds a local cost modifier to the card with this uid.
    pub(super) fn add_cost_mod(&mut self, uid: u32, modifier: CostMod) {
        self.cost_mods.entry(uid).or_default().push(modifier);
    }

    /// `EnergyCost.EndOfTurnCleanup`: drops the modifiers that last until the turn ends.
    pub(super) fn end_of_turn_cost_cleanup(&mut self) {
        for mods in self.cost_mods.values_mut() {
            mods.retain(|m| !m.end_of_turn);
        }
        self.cost_mods.retain(|_, mods| !mods.is_empty());
    }

    /// `EnergyCost.AfterCardPlayedCleanup`: drops the modifiers that last until the card is played.
    pub(super) fn played_cost_cleanup(&mut self, uid: u32) {
        if let Some(mods) = self.cost_mods.get_mut(&uid) {
            mods.retain(|m| !m.when_played);
            if mods.is_empty() {
                self.cost_mods.remove(&uid);
            }
        }
    }

    /// Every card of the fight, in the listener order of the piles.
    pub(super) fn cards_in_combat(&self) -> Vec<CardInstance> {
        [
            &self.draw,
            &self.hand,
            &self.discard,
            &self.exhaust,
            &self.play,
        ]
        .iter()
        .flat_map(|pile| pile.cards().iter().copied())
        .collect()
    }

    /// The uids of the cards in combat that are this card.
    fn uids_of(&self, id: &str) -> Vec<u32> {
        self.cards_in_combat()
            .into_iter()
            .filter(|c| self.db.def(c.def).id == id)
            .map(|c| c.uid)
            .collect()
    }

    /// Attack plays that finished this turn (`CombatHistory.CardPlaysFinished`, Stomp's count).
    pub(super) fn attack_plays_this_turn(&self) -> i32 {
        self.history
            .iter()
            .filter(|e| {
                e.kind == HistoryKind::AttackPlayed
                    && e.round == self.round
                    && e.turn == self.turn
                    && e.side == self.side
            })
            .count() as i32
    }

    /// `AbstractModel.AfterCardExhausted`, once the card is in the exhaust pile and in the history.
    /// Drum of Battle gives its Energy when it is the card exhausted (`DrumOfBattle`); every
    /// Midnight in the fight costs 1 less for the rest of the fight, whichever card it was
    /// (`Midnight.AfterCardExhausted`).
    pub(super) fn after_card_exhausted(&mut self, card: CardInstance, caused_by_ethereal: bool) {
        // Powers listen before cards (`CombatState.IterateHookListeners`).
        self.power_after_card_exhausted(caused_by_ethereal);
        self.relics_after_card_exhausted(&card, caused_by_ethereal);
        if self.db.def(card.def).id == DRUM_OF_BATTLE {
            // `GeneratePlayCount` is 1: nothing in this step changes how often a card plays.
            let energy = self.db.stats(&card).vars["Energy"];
            self.energy += energy as u32;
        }
        for uid in self.uids_of(MIDNIGHT) {
            self.add_cost_mod(uid, CostMod::add_this_combat(-1));
        }
    }

    /// `Hook.BeforeCardPlayed`, after the card paid its cost and moved to the play pile and before
    /// its effects (`CardModel.OnPlayWrapper`, `CardModel.cs:1926`): every Stomp costs 1 less for
    /// the rest of the turn for each Attack played, the Attack being played included.
    pub(super) fn before_card_played(&mut self, card: &CardInstance, energy_value: u32) {
        let is_attack = self.db.def(card.def).card_type == CardType::Attack;
        // The game walks a list of listeners built before the first hook ran, so a card a power
        // adds now (a Juggling clone) does not hear this play.
        let stomps = self.uids_of(STOMP);
        // Powers listen before cards (`CombatState.IterateHookListeners`).
        self.power_before_card_played(card);
        // Relics listen after the powers and before the cards.
        self.relics_before_card_played(card, energy_value);
        if is_attack {
            for uid in stomps {
                self.add_cost_mod(uid, CostMod::add_this_turn(-1));
            }
        }
        // `CardPlayStarted` is written after the hook, for every card (`CardModel.cs:1928`).
        self.record(HistoryKind::CardPlayStarted);
        if is_attack {
            self.record(HistoryKind::AttackPlayStarted);
        }
        if self.db.def(card.def).card_type == CardType::Skill {
            self.record(HistoryKind::SkillPlayStarted);
        }
    }

    /// Records that a play finished (`CombatHistory.CardPlayFinished`, which Stomp reads).
    pub(super) fn after_card_play_finished(&mut self, card: &CardInstance, auto: bool) {
        if self.db.def(card.def).card_type == CardType::Attack {
            self.record_card(HistoryKind::AttackPlayed, *card);
        }
        if !auto {
            self.record(HistoryKind::ManualPlayFinished);
        }
        self.power_after_card_played(card);
        self.relics_after_card_played(card, auto);
        self.enchantments_after_card_played(card);
    }

    /// `AbstractModel.AfterCardEnteredCombat`: a card that is added to a pile from outside, not a
    /// deck card at the start of the fight and not a clone, catches up on what it missed. Midnight
    /// costs 1 less for every card exhausted so far this fight; Stomp 1 less for every Attack played
    /// this turn (`Midnight.cs`, `Stomp.cs`).
    pub(super) fn after_card_entered_combat(&mut self, card: &CardInstance) {
        self.relics_after_card_entered_combat(card);
        // `TangledPower.AfterCardEnteredCombat`: a new Attack with no affliction is Entangled.
        if self.player.power(id::TANGLED) > 0
            && self.db.def(card.def).card_type == CardType::Attack
            && !self.afflictions.contains_key(&card.uid)
        {
            self.afflictions.insert(card.uid, Affliction::Entangled);
        }
        // `RingingPower.AfterCardEnteredCombat`: any new card with no affliction rings. When
        // Tangled, Smoggy and Ringing all listen, the game's order is the order the powers were
        // applied in; the sim asks Tangled first.
        if self.player.power(id::RINGING) > 0 && !self.afflictions.contains_key(&card.uid) {
            self.afflictions.insert(card.uid, Affliction::Ringing);
        }
        // `SmoggyPower.AfterCardEnteredCombat`: a new Skill with no affliction is Smogged once a
        // Skill play has started this turn.
        if self.player.power(id::SMOGGY) > 0
            && self.db.def(card.def).card_type == CardType::Skill
            && !self.afflictions.contains_key(&card.uid)
            && self.skill_play_started_this_turn()
        {
            self.afflictions.insert(card.uid, Affliction::Smog);
        }
        let id = self.db.def(card.def).id.as_str();
        if id == MIDNIGHT {
            let exhausted = self
                .history
                .iter()
                .filter(|e| e.kind == HistoryKind::CardExhausted)
                .count() as i32;
            self.add_cost_mod(card.uid, CostMod::add_this_combat(-exhausted));
        } else if id == STOMP {
            let played = self.attack_plays_this_turn();
            self.add_cost_mod(card.uid, CostMod::add_this_turn(-played));
        }
    }

    /// The Howls from Beyond in the exhaust pile when the turn ends, in pile order. At the end of
    /// the player's turn, before the hand is flushed (`Hook.AfterAutoPostPlayPhaseEntered`,
    /// `CombatManager.cs:1545`), each is auto-played and then goes where a played card goes. The
    /// game's listener list is built before any hook runs, so a Howl exhausted by another
    /// auto-play in that phase does not play.
    pub(super) fn howl_uids(&self) -> std::collections::VecDeque<u32> {
        self.exhaust
            .cards()
            .iter()
            .filter(|c| self.db.def(c.def).id == HOWL_FROM_BEYOND)
            .map(|c| c.uid)
            .collect()
    }

    /// Whether the card does something when the turn ends with it in the hand
    /// (`CardModel.HasTurnEndInHandEffect`, read from the data's overrides).
    fn has_turn_end_effect(&self, card: &CardInstance) -> bool {
        self.db
            .def(card.def)
            .overrides
            .iter()
            .any(|o| o == "HasTurnEndInHandEffect")
    }

    /// `Hook.BeforeSideTurnEnd` for the player's side, after the Early pass: each Regret in the hand
    /// counts the cards in the hand now, Ethereal ones included, because they are exhausted only
    /// later (`Regret.BeforeSideTurnEnd`).
    pub(super) fn before_player_side_turn_end(&mut self) {
        self.relics_before_side_turn_end();
        let in_hand = self.hand.len() as i32;
        let regrets: Vec<u32> = self
            .hand
            .cards()
            .iter()
            .filter(|c| self.db.def(c.def).id == "REGRET")
            .map(|c| c.uid)
            .collect();
        for uid in regrets {
            self.regret_counts.insert(uid, in_hand);
        }
    }

    /// `CombatManager.DoTurnEnd`, `:1602-1628`, and `ResolveTurnEndCardEffects`, `:1671-1676`: the
    /// Ethereal cards that have no turn-end effect are exhausted first; then each card with one,
    /// in hand order, goes to the play pile, runs its effect, and goes to the discard pile, or is
    /// exhausted if it is Ethereal. A card whose effect decided the fight stays in the play pile
    /// (every pile move is guarded by `IsOverOrEnding`, `CardPileCmd.cs:226`).
    /// No class overrides `Hook.ShouldEtherealTrigger` in v0.111.1, so nothing stops Ethereal.
    pub(super) fn do_turn_end(&mut self) {
        let hand: Vec<CardInstance> = self.hand.cards().to_vec();
        let (turn_end, plain): (Vec<_>, Vec<_>) =
            hand.into_iter().partition(|c| self.has_turn_end_effect(c));
        for card in plain {
            if self.has_keyword(&card, Keyword::Ethereal) {
                let pos = self.hand.cards().iter().position(|c| c.uid == card.uid);
                if let Some(card) = pos.and_then(|p| self.hand.remove_at(p)) {
                    self.exhaust_card(card, true);
                }
            }
        }
        for card in turn_end {
            if self.over() {
                return;
            }
            let Some(pos) = self.hand.cards().iter().position(|c| c.uid == card.uid) else {
                continue;
            };
            let card = self.hand.remove_at(pos).expect("position is in range");
            self.play.push_bottom(card);
            self.on_turn_end_in_hand(&card);
            if self.over() {
                return;
            }
            if let Some(pos) = self.play.cards().iter().position(|c| c.uid == card.uid) {
                self.play.remove_at(pos);
            }
            if self.has_keyword(&card, Keyword::Ethereal) {
                self.exhaust_card(card, true);
            } else {
                self.discard.push_bottom(card);
            }
        }
    }

    /// `Hook.ShouldPlay` (`CardModel.CanPlay`, `:1746`; `CardCmd.AutoPlay`, `:63`): whether the
    /// cards in the hand let this one be played. `auto` is false for a play by hand. Normality
    /// refuses every play, auto-plays too, once its owner has started three this turn
    /// (`Normality.ShouldPlay`, counting `CardPlaysStarted`); Enthralled refuses every play by hand
    /// but its own (`Enthralled.ShouldPlay`). Only a card in the hand listens.
    pub(super) fn card_should_play(&self, card: &CardInstance, auto: bool) -> bool {
        // `SmoggyPower.ShouldPlay`: a card holding Smog cannot be played, by hand or by auto-play.
        if self.afflictions.get(&card.uid) == Some(&Affliction::Smog) {
            return false;
        }
        // `RingingPower.ShouldPlay`: a Ringing card cannot be played once any play of its owner's
        // started this turn, auto-plays included.
        if self.afflictions.get(&card.uid) == Some(&Affliction::Ringing)
            && self.plays_started_this_turn() > 0
        {
            return false;
        }
        // Relics listen before cards (`IterateHookListeners`).
        if !self.relics_should_play() {
            return false;
        }
        let in_hand = |id: &str| {
            self.hand
                .cards()
                .iter()
                .find(|c| self.db.def(c.def).id == id)
        };
        if let Some(normality) = in_hand("NORMALITY") {
            let limit = self.db.stats(normality).vars["CalculationBase"] as usize;
            if self.plays_started_this_turn() >= limit {
                return false;
            }
        }
        !(in_hand("ENTHRALLED").is_some() && !auto && self.db.def(card.def).id != "ENTHRALLED")
    }

    /// Whether a Skill play of the player's started this turn (`CombatHistory.CardPlaysStarted`).
    fn skill_play_started_this_turn(&self) -> bool {
        self.history.iter().any(|e| {
            e.kind == HistoryKind::SkillPlayStarted
                && e.round == self.round
                && e.turn == self.turn
                && e.side == self.side
        })
    }

    /// `SmoggyPower.AfterCardPlayed`, for a Skill its owner played: every Skill in the combat piles
    /// that holds no affliction gets Smog, the one just played included (`CardCmd.Afflict<Smog>`;
    /// `Smog` restricts nothing, so unplayable Skills are afflicted too).
    pub(super) fn smoggy_after_skill_played(&mut self) {
        for card in self.cards_in_combat() {
            if self.db.def(card.def).card_type == CardType::Skill {
                self.afflictions.entry(card.uid).or_insert(Affliction::Smog);
            }
        }
    }

    /// `SmoggyPower.AfterSideTurnEnd`, on its owner's side: every Smog is cleared
    /// (`CardCmd.ClearAffliction`).
    pub(super) fn smoggy_after_side_turn_end(&mut self) {
        self.afflictions.retain(|_, a| *a != Affliction::Smog);
    }

    /// Plays of any card that started this turn (`CombatHistory.CardPlaysStarted`).
    fn plays_started_this_turn(&self) -> usize {
        self.history
            .iter()
            .filter(|e| {
                e.kind == HistoryKind::CardPlayStarted
                    && e.round == self.round
                    && e.turn == self.turn
                    && e.side == self.side
            })
            .count()
    }

    /// `Hook.AfterCardDrawn` for the card that was drawn, after the powers' early pass
    /// (`CardPileCmd.DrawInternal`, `:1049`): Void makes its owner lose `Energy`, never below 0
    /// (`Void.AfterCardDrawn`, `PlayerCmd.LoseEnergy`, which does nothing once the combat is
    /// ending).
    pub(super) fn after_card_drawn(&mut self, card: &CardInstance) {
        self.enchantment_after_card_drawn(card);
        if self.db.def(card.def).id != "VOID" || self.over() {
            return;
        }
        let energy = self.db.stats(card).vars["Energy"] as u32;
        self.energy = self.energy.saturating_sub(energy);
    }

    /// `CardModel.OnTurnEndInHand` of the cards that override it. The damage cards hit the player
    /// for their `Damage` var, blockable (`Unpowered | Move`); Bad Luck, Beckon and Regret lose HP
    /// past block (`Unblockable`); Doubt and Shame apply Weak and Frail. Every one names the card
    /// as the damage's source and has no dealer. A card with the effect but no case here (Debt:
    /// the sim has no gold, `TODO(6.2)`) is recorded in `unmodelled`.
    fn on_turn_end_in_hand(&mut self, card: &CardInstance) {
        let db = std::sync::Arc::clone(&self.db);
        let card_id = db.def(card.def).id.as_str();
        let vars = &db.stats(card).vars;
        let hit = |c: &mut Combat, amount: f64, props: ValueProp| {
            c.deal_damage(None, Slot::Player, amount, props, Some(card.uid));
        };
        let unblockable = ValueProp::UNBLOCKABLE | ValueProp::UNPOWERED | ValueProp::MOVE;
        match card_id {
            "BURN" | "DECAY" | "INFECTION" | "WITHER" | "TOXIC" => {
                hit(self, vars["Damage"], ValueProp::UNPOWERED | ValueProp::MOVE);
            }
            "BAD_LUCK" | "BECKON" => hit(self, vars["HpLoss"], unblockable),
            "REGRET" => {
                let count = self.regret_counts.remove(&card.uid).unwrap_or(0);
                hit(self, f64::from(count), unblockable);
            }
            "DOUBT" => self.apply_power_to(Slot::Player, id::WEAK, vars["WeakPower"] as i32, None),
            "SHAME" => self.apply_power_to(Slot::Player, id::FRAIL, vars["Frail"] as i32, None),
            _ => self.unmodelled.push(card_id.to_string()),
        }
    }

    /// `TangledPower.AfterApplied` (a new instance only; stacking an existing one does not call
    /// it): every Attack in every pile of the player's combat state becomes Entangled
    /// (`CardCmd.Afflict<Entangled>`), and a card that already holds one keeps it.
    pub(super) fn tangled_after_applied(&mut self) {
        for card in self.cards_in_combat() {
            if self.db.def(card.def).card_type == CardType::Attack {
                self.afflictions
                    .entry(card.uid)
                    .or_insert(Affliction::Entangled);
            }
        }
    }

    /// `RingingPower.AfterApplied`: every card in every pile of the player's combat state
    /// (`PlayerCombatState.AllCards`: hand, draw, discard, exhaust, play) that holds no affliction
    /// becomes Ringing (`CardCmd.Afflict<Ringing>`); the class does not filter by type, so Statuses
    /// and Curses ring too.
    pub(super) fn ringing_after_applied(&mut self) {
        for card in self.cards_in_combat() {
            self.afflictions
                .entry(card.uid)
                .or_insert(Affliction::Ringing);
        }
    }

    /// `RingingPower.AfterRemoved`: every Ringing card loses its affliction.
    pub(super) fn ringing_after_removed(&mut self) {
        self.afflictions.retain(|_, a| *a != Affliction::Ringing);
    }

    /// `TangledPower.AfterRemoved`: every Entangled card loses its affliction
    /// (`CardCmd.ClearAffliction`).
    pub(super) fn tangled_after_removed(&mut self) {
        self.afflictions.retain(|_, a| *a != Affliction::Entangled);
    }
}

/// What `CardModel.Affliction` holds on a card. `Entangled` has no logic of its own: everything it
/// does lives in `TangledPower` (`Entangled.cs`), so it is a marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Affliction {
    /// Tangled's: the card costs the power's stacks more.
    Entangled,
    /// Smoggy's: the card cannot be played (`SmoggyPower.ShouldPlay`).
    Smog,
    /// Ringing's: the card cannot be played once a play started this turn (`RingingPower.ShouldPlay`).
    Ringing,
}
