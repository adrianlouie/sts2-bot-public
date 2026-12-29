//! Enchantment hooks: what an enchanted card does in a fight beyond its own program.
//!
//! Part of `combat`. Behaviour is code keyed by enchantment id, the numbers come from
//! [`crate::enchantment::EnchantmentDb`] and the card's [`crate::enchantment::EnchantmentInstance`].
//! `enchantment_hook_coverage` names which hooks of each enchantment are handled; the coverage test
//! compares it with the data's `overrides`, so a patch cannot add a hook unnoticed.
//!
//! This file holds the *static* hooks, the ones that change a number or a keyword while the card
//! sits wherever it is: damage, block, extra plays, keywords and cost. The ones that act at a
//! moment (play, draw, turn start and end, shuffle) follow in the same file.
//!
//! Order matters in the game: an enchantment's damage and block hooks run *before* every other
//! listener (`Hook.ModifyDamage`, `Hook.cs:1497-1508`; `Hook.ModifyBlock`, `Hook.cs:1322-1331`),
//! and its play count is the starting point the powers add to (`CardModel.GeneratePlayCount`,
//! `CardModel.cs:2031`). Only the card being played is asked: a card holds one enchantment and it
//! is read off `cardSource`.

use super::hooks::{BlockSource, ValueProp};
use std::collections::VecDeque;

use super::card_hooks::CostMod;
use super::{Combat, Frame, PlayCtx, TurnStartStep};
use crate::card::{CardInstance, Keyword, TargetType};
use crate::effect::{Amount, Op, Target};
use crate::pile::Pile;

/// `Corrupted.EnchantDamageMultiplicative`: a powered attack deals 1.5 times as much.
const CORRUPTED_DAMAGE_MULTIPLIER: f64 = 1.5;
/// `Instinct.EnchantDamageMultiplicative`: a powered attack deals twice as much.
const INSTINCT_DAMAGE_MULTIPLIER: f64 = 2.0;
/// `Corrupted.OnPlay`: the player loses 2 HP (`_damageAmount`, a decimal const the dump cannot read).
const CORRUPTED_SELF_DAMAGE: i32 = 2;

impl Combat {
    /// The id of the enchantment on this card, if any.
    fn enchantment_id(&self, uid: u32) -> Option<&str> {
        self.enchantments.get(&uid).map(|e| e.id.as_str())
    }

    /// A `DynamicVar` of an enchantment, from the data. Only called for an enchantment the fight
    /// holds, which `with_enchantments` checked against the data.
    fn enchantment_var(&self, id: &str, name: &str) -> f64 {
        self.enchantment_db
            .as_ref()
            .and_then(|db| db.var(id, name).ok())
            .expect("an enchantment the fight holds has its vars in the data")
    }

    /// Whether the card holds an enchantment, in any state (Mystic Lighter does not look at
    /// Status: `MysticLighter.ModifyDamageAdditive` tests `cardSource.Enchantment == null`).
    pub(super) fn is_enchanted(&self, uid: u32) -> bool {
        self.enchantments.contains_key(&uid)
    }

    /// The damage after the card's own enchantment (`Hook.ModifyDamage`, `Hook.cs:1497-1508`): the
    /// additive hook, then the multiplicative one, before any power or relic. Each only touches a
    /// powered attack (`props.IsPoweredAttack()`).
    ///
    /// Sharp adds its Amount, Vigorous its Amount until it is spent, Momentum the damage its plays
    /// added, Tezcatara's Ember its `Damage` var; Instinct doubles and Corrupted multiplies by 1.5.
    pub(super) fn enchant_damage(
        &self,
        card_source: Option<u32>,
        amount: f64,
        props: ValueProp,
    ) -> f64 {
        let Some(uid) = card_source else {
            return amount;
        };
        let (Some(e), true) = (self.enchantments.get(&uid), props.is_powered()) else {
            return amount;
        };
        let added = match e.id.as_str() {
            "SHARP" => f64::from(e.amount),
            "VIGOROUS" if !e.disabled => f64::from(e.amount),
            "MOMENTUM" => f64::from(e.extra),
            "TEZCATARAS_EMBER" => self.enchantment_var(&e.id, "Damage"),
            _ => 0.0,
        };
        let multiplier = match e.id.as_str() {
            "INSTINCT" => INSTINCT_DAMAGE_MULTIPLIER,
            "CORRUPTED" => CORRUPTED_DAMAGE_MULTIPLIER,
            _ => 1.0,
        };
        (amount + added) * multiplier
    }

    /// The block after the card's own enchantment (`Hook.ModifyBlock`, `Hook.cs:1322-1331`), for
    /// any block the card gives, powered or not. Nimble adds its Amount; Goopy adds one less than
    /// its Amount, so its first play adds nothing and every play after it one more.
    pub(super) fn enchant_block(&self, source: Option<BlockSource>, amount: f64) -> f64 {
        let Some(e) = source.and_then(|s| self.enchantments.get(&s.card_uid)) else {
            return amount;
        };
        match e.id.as_str() {
            "NIMBLE" => amount + f64::from(e.amount),
            "GOOPY" => amount + f64::from(e.amount - 1),
            _ => amount,
        }
    }

    /// The passes an enchantment adds to the card's play count (`EnchantmentModel.EnchantPlayCount`,
    /// via `CardModel.GetEnchantedReplayCount`): Spiral's `Times` always, Glam's `Times` until its
    /// first play of the fight has finished.
    pub(super) fn enchantment_extra_plays(&self, uid: u32) -> u32 {
        match self.enchantments.get(&uid) {
            Some(e) if e.id == "SPIRAL" => self.enchantment_var(&e.id, "Times") as u32,
            Some(e) if e.id == "GLAM" && !e.disabled => self.enchantment_var(&e.id, "Times") as u32,
            _ => 0,
        }
    }

    /// What an enchantment does to one keyword of its card, if anything: `Some(true)` adds it,
    /// `Some(false)` removes it (`EnchantmentModel.OnEnchant`, which runs when the card is enchanted
    /// and so is already in effect when the fight starts).
    ///
    /// Steady adds Retain, Royally Approved Innate and Retain, Goopy Exhaust and Tezcatara's Ember
    /// Eternal; Soul's Power removes the card's own Exhaust (`SoulsPower.CanEnchant` demands the
    /// card has a local one).
    pub(super) fn enchantment_keyword(
        &self,
        card: &CardInstance,
        keyword: Keyword,
    ) -> Option<bool> {
        let id = self.enchantment_id(card.uid)?;
        match (id, keyword) {
            ("STEADY", Keyword::Retain)
            | ("ROYALLY_APPROVED", Keyword::Innate | Keyword::Retain)
            | ("GOOPY", Keyword::Exhaust)
            | ("TEZCATARAS_EMBER", Keyword::Eternal) => Some(true),
            ("SOULS_POWER", Keyword::Exhaust) => Some(false),
            _ => None,
        }
    }

    /// The card's printed energy cost after its enchantment: Tezcatara's Ember sets the base cost
    /// to 0 (`CardEnergyCost.UpgradeBy(-GetWithModifiers(None))` in `OnEnchant`), under every local
    /// modifier. An X cost is left alone, as `UpgradeBy` ignores it.
    pub(super) fn enchanted_base_cost(&self, card: &CardInstance, base: u32) -> u32 {
        if self.enchantment_id(card.uid) == Some("TEZCATARAS_EMBER") {
            0
        } else {
            base
        }
    }

    /// The enchantment's `OnPlay`, which the game runs after the card's own `OnPlay` on every pass
    /// (`CardModel.OnPlayWrapper`, `CardModel.cs:1933-1947`) unless the player died meanwhile. It is
    /// built from the ops a card program uses, so a card source, the history, Inferno and the
    /// fight-over guards treat it as part of the card's play.
    ///
    /// Adroit gains its Amount as block; Corrupted costs 2 HP; Inky puts 1 Weak (its `WeakPower`
    /// var) on the chosen enemy, or on every enemy for an all-enemies card; Momentum adds its Amount
    /// to the damage of later plays; Sown gives its Amount in energy and Swift draws that many
    /// cards, each once per fight (`Status`).
    pub(super) fn enchantment_on_play(&mut self, ctx: &mut PlayCtx) {
        let Some(uid) = ctx.card_uid() else {
            return;
        };
        if self.player.is_dead() {
            return;
        }
        let Some(e) = self.enchantments.get_mut(&uid) else {
            return;
        };
        let (id, amount, spent) = (e.id.clone(), e.amount, e.disabled);
        let ops = match id.as_str() {
            "ADROIT" => vec![Op::Block {
                amount: Amount::Literal(amount),
            }],
            "CORRUPTED" => vec![Op::LoseHp {
                amount: Amount::Literal(CORRUPTED_SELF_DAMAGE),
            }],
            "INKY" => {
                let all = self.db.def(ctx.card().def).target == TargetType::AllEnemies;
                vec![Op::ApplyPower {
                    power: "WEAK_POWER".to_string(),
                    amount: Amount::Literal(self.enchantment_var(&id, "WeakPower") as i32),
                    target: if all {
                        Target::AllEnemies
                    } else {
                        Target::Chosen
                    },
                    increment_self_damage: false,
                }]
            }
            "MOMENTUM" => {
                e.extra += amount;
                Vec::new()
            }
            "SOWN" if !spent => {
                e.disabled = true;
                vec![Op::GainEnergy {
                    amount: Amount::Literal(amount),
                }]
            }
            "SWIFT" if !spent => {
                e.disabled = true;
                vec![Op::Draw {
                    amount: Amount::Literal(amount),
                }]
            }
            _ => Vec::new(),
        };
        self.run_ops(&ops, ctx);
    }

    /// `AfterCardPlayed` of the played card's own enchantment, after every power, relic and potion
    /// (a card's enchantment is the last listener, `CombatState.IterateHookListeners`). Skipped once
    /// the fight is decided (`CardModel.OnPlayWrapper` guards it with `IsInProgress`).
    ///
    /// Glam and Vigorous are spent by the first pass that finishes, so a replayed card gets Vigorous's
    /// damage and Glam's extra play on the first pass only (Glam's extra pass is already counted);
    /// Goopy grows by one, which is also the block of its next play.
    pub(super) fn enchantments_after_card_played(&mut self, card: &CardInstance) {
        if self.over() {
            return;
        }
        let Some(e) = self.enchantments.get_mut(&card.uid) else {
            return;
        };
        match e.id.as_str() {
            "GLAM" | "VIGOROUS" => e.disabled = true,
            "GOOPY" => e.amount += 1,
            _ => {}
        }
    }

    /// The Imbued cards of a pile, in pile order.
    fn imbued_in(&self, pile: &Pile) -> Vec<CardInstance> {
        pile.cards()
            .iter()
            .filter(|c| self.enchantment_id(c.uid) == Some("IMBUED"))
            .copied()
            .collect()
    }

    /// Moves the Imbued cards of the draw pile to its bottom, each in turn in pile order, and
    /// returns them, so the Innate pass that follows leaves them out
    /// (`CombatManager.SetupPlayerTurn`, `CombatManager.cs:908-923`, `ShouldStartAtBottomOfDrawPile`).
    pub(super) fn imbued_to_draw_bottom(&mut self) -> Vec<CardInstance> {
        let imbued = self.imbued_in(&self.draw);
        for card in &imbued {
            if let Some(pos) = self.draw.cards().iter().position(|c| c == card) {
                let moved = self.draw.remove_at(pos).expect("position is in range");
                self.draw.push_bottom(moved);
            }
        }
        imbued
    }

    /// The Imbued cards that auto-play when the first turn's auto-pre-play phase starts, in listener
    /// order (hand, draw, discard, exhaust, play pile), or none after turn 1
    /// (`Imbued.AfterAutoPrePlayPhaseEntered`: `TurnNumber <= 1`). The list is a snapshot, as the
    /// game's listener list is.
    pub(super) fn imbued_to_auto_play(&self) -> VecDeque<u32> {
        if self.turn > 1 || self.enchantments.is_empty() {
            return VecDeque::new();
        }
        [
            &self.hand,
            &self.draw,
            &self.discard,
            &self.exhaust,
            &self.play,
        ]
        .into_iter()
        .flat_map(|pile| self.imbued_in(pile))
        .map(|c| c.uid)
        .collect()
    }

    /// One Imbued card's auto-play (`CardCmd.AutoPlay(card, null)`): the card leaves whichever pile
    /// it is in for the play pile and is played for free. The cards after it are looked up when
    /// their turn comes, so a draw in between can bring one into the hand. Nothing happens once the
    /// fight is decided (`CardCmd.AutoPlay` returns).
    pub(super) fn run_imbued_step(&mut self, mut uids: VecDeque<u32>) {
        let Some(uid) = uids.pop_front() else {
            return;
        };
        if self.over() {
            return;
        }
        if !uids.is_empty() {
            self.stack
                .push(Frame::TurnStart(TurnStartStep::Imbued { uids }));
        }
        let Some(card) = self.take_from_any_pile(uid) else {
            return;
        };
        self.play.push_bottom(card);
        self.stack.push(Frame::Queue {
            cards: VecDeque::from([card]),
            force_exhaust: false,
        });
    }

    /// Takes the card with this uid out of the hand, draw, discard or exhaust pile.
    fn take_from_any_pile(&mut self, uid: u32) -> Option<CardInstance> {
        for pile in [
            &mut self.hand,
            &mut self.draw,
            &mut self.discard,
            &mut self.exhaust,
        ] {
            if let Some(pos) = pile.cards().iter().position(|c| c.uid == uid) {
                return pile.remove_at(pos);
            }
        }
        None
    }

    /// `AfterCardDrawn` of the card's own enchantment. Slither sets the card's cost for the rest of
    /// the fight to a random 0 to 3 from the `combat_energy_costs` stream, if the card is still in
    /// the hand (`Slither.AfterCardDrawn`: `Pile.Type == Hand`; `SetThisCombat`).
    pub(super) fn enchantment_after_card_drawn(&mut self, card: &CardInstance) {
        if self.enchantment_id(card.uid) != Some("SLITHER")
            || !self.hand.cards().iter().any(|c| c.uid == card.uid)
        {
            return;
        }
        let cost = self.rngs.energy_costs.next_int(4);
        self.add_cost_mod(card.uid, CostMod::set_this_combat(cost));
    }

    /// `Hook.BeforeFlush`, after the turn-end effects and before the hand is discarded: a card of the
    /// hand with Slumbering Essence costs 1 less until it is played (`SlumberingEssence.BeforeFlush`,
    /// `AddUntilPlayed(-1)`), so a retained card gets cheaper every turn.
    pub(super) fn enchantments_before_flush(&mut self) {
        let sleepy: Vec<u32> = self
            .hand
            .cards()
            .iter()
            .filter(|c| self.enchantment_id(c.uid) == Some("SLUMBERING_ESSENCE"))
            .map(|c| c.uid)
            .collect();
        for uid in sleepy {
            self.add_cost_mod(uid, CostMod::add_until_played(-1));
        }
    }

    /// The Perfect Fit cards a shuffle will see, in listener order (the draw pile, then the discard
    /// pile; the hand is not shuffled). Taken before the piles are emptied.
    pub(super) fn perfect_fit_uids(&self) -> Vec<u32> {
        if self.enchantments.is_empty() {
            return Vec::new();
        }
        [&self.draw, &self.discard]
            .into_iter()
            .flat_map(|pile| pile.cards().iter())
            .filter(|c| self.enchantment_id(c.uid) == Some("PERFECT_FIT"))
            .map(|c| c.uid)
            .collect()
    }

    /// `PerfectFit.ModifyShuffleOrder`: after a shuffle that is not the first of the fight, each
    /// Perfect Fit card goes to the top of the new draw pile, one listener after another, so the
    /// last one ends on top.
    pub(super) fn apply_perfect_fit(cards: &mut Vec<CardInstance>, uids: &[u32]) {
        for uid in uids {
            if let Some(pos) = cards.iter().position(|c| c.uid == *uid) {
                let card = cards.remove(pos);
                cards.insert(0, card);
            }
        }
    }

    /// Gives a copy of a card the enchantment of the original, with its state: `CardModel` clones
    /// the enchantment with `ClonePreservingMutability` and the copy keeps the spent Status and
    /// Momentum's damage.
    pub(super) fn copy_enchantment(&mut self, from: u32, to: u32) {
        if let Some(e) = self.enchantments.get(&from).cloned() {
            self.enchantments.insert(to, e);
        }
    }
}
