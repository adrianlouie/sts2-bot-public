//! What the card-event powers do (step 4.3b2): where a played card goes, and the hooks around a
//! card play, an exhaust, a block gain and a power change.
//!
//! A submodule of `combat`, next to `hooks` (damage, block, turn boundaries) and `card_hooks` (the
//! cards' own hooks). The game calls each hook on every listener in turn, powers first
//! (`CombatState.IterateHookListeners`, `CombatState.cs:411`); a power's behaviour is a branch on
//! its id, and its numbers come from the power's stacks. Without a `PowerDb` none of this runs.

use super::card_hooks::{Affliction, CostMod};
use super::hooks::{ValueProp, id};
use super::{Combat, HistoryKind, Side, Slot};
use crate::card::{CardInstance, CardTag, CardType, Cost, Keyword};
use crate::creature::DamageResult;
use crate::pile::{MAX_HAND, PileKind};

/// Where a played card goes when its play is over (`CardLocation.pileType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResultPile {
    /// Leaves combat (`PileType.None`): a Power card.
    Remove,
    /// The exhaust pile.
    Exhaust,
    /// The discard pile.
    Discard,
}

impl Combat {
    /// The pile a card goes to after it is played, with no power in the way
    /// (`CardModel.GetResultLocationForCardPlay`, `CardModel.cs:2084-2096`): a Power leaves
    /// combat, a card with Exhaust, or forced to exhaust (`ExhaustOnNextPlay`), is exhausted,
    /// anything else is discarded. A card that is moved without being played goes here too
    /// (`MoveToResultPileWithoutPlaying`).
    pub(super) fn plain_result_pile(&self, card: &CardInstance, force_exhaust: bool) -> ResultPile {
        // A dupe or a Power leaves combat (`CardModel.GetResultLocationForCardPlay`, `:2086`).
        if self.db.def(card.def).card_type == CardType::Power || self.dupes.contains(&card.uid) {
            ResultPile::Remove
        } else if force_exhaust || self.has_keyword(card, Keyword::Exhaust) {
            ResultPile::Exhaust
        } else {
            ResultPile::Discard
        }
    }

    /// The pile a played card goes to, worked out before the play starts (`OnPlayWrapper`,
    /// `CardModel.cs:1879`): the plain result, then `Hook.ModifyCardPlayResultLocation`.
    /// Corruption sends its owner's Skills to the exhaust pile (`CorruptionPower`).
    pub(super) fn result_pile(&self, card: &CardInstance, force_exhaust: bool) -> ResultPile {
        let plain = self.plain_result_pile(card, force_exhaust);
        let corrupted = self.powers.is_some()
            && self.player.power(id::CORRUPTION) > 0
            && self.db.def(card.def).card_type == CardType::Skill;
        if corrupted {
            ResultPile::Exhaust
        } else {
            plain
        }
    }

    /// The energy a card costs after the powers (`Hook.ModifyEnergyCostInCombat`,
    /// `Hook.cs:1583`): every listener's `TryModifyEnergyCostInCombat`, then every one's `...Late`.
    /// Corruption makes its owner's Skills free in any pile; Free Attack makes its owner's Attacks
    /// free while they are in the hand or being played (`FreeAttackPower`).
    pub(super) fn modify_energy_cost(&self, card: &CardInstance, cost: i32) -> i32 {
        if self.powers.is_none() {
            return cost;
        }
        let card_type = self.db.def(card.def).card_type;
        let in_hand_or_play = [PileKind::Hand, PileKind::Play]
            .iter()
            .any(|k| self.pile(*k).cards().iter().any(|c| c.uid == card.uid));
        // Each listener's `TryModifyEnergyCostInCombat` sees the cost the one before it left, in
        // the order the powers were applied (`Hook.ModifyEnergyCostInCombat`, `Hook.cs:1583`):
        // Free Attack then Tangled costs 1, Tangled then Free Attack costs 0.
        let mut cost = cost;
        for power in &self.player.powers {
            if power.amount <= 0 {
                continue;
            }
            match power.id.as_str() {
                id::CORRUPTION if card_type == CardType::Skill => cost = 0,
                id::FREE_ATTACK if card_type == CardType::Attack && in_hand_or_play => cost = 0,
                // `TangledPower.TryModifyEnergyCostInCombat`: an Entangled card costs its stacks more.
                id::TANGLED if self.afflictions.get(&card.uid) == Some(&Affliction::Entangled) => {
                    cost += power.amount;
                }
                _ => {}
            }
        }
        cost
    }

    /// `Hook.AfterCardDrawn` for the powers that are not Hellraiser, before the cards' own
    /// (`IterateHookListeners` runs powers first). Confused sets the drawn card's cost for the rest
    /// of the fight to `Rng.CombatEnergyCosts.NextInt(4)` unless the card has no energy cost at all
    /// (`ConfusedPower.AfterCardDrawn`, which skips a canonical cost below 0). An X card rolls too,
    /// but its cost ignores the modifier (`CardEnergyCost.GetWithModifiers`).
    pub(super) fn after_card_drawn_powers(&mut self, card: &CardInstance) {
        if self.powers.is_none() || self.player.power(id::CONFUSED) <= 0 {
            return;
        }
        if self.db.stats(card).cost == Cost::None {
            return;
        }
        let cost = self.rngs.energy_costs.next_int(4);
        self.add_cost_mod(card.uid, CostMod::set_this_combat(cost));
    }

    /// `Hook.AfterCardDrawn`'s early pass for the powers, right after a card reaches the hand
    /// (`CardPileCmd.DrawInternal`, `CardPileCmd.cs:1049`). Hellraiser plays a drawn Strike at once
    /// (`HellraiserPower.AfterCardDrawnEarly`): the card goes from the hand to the play pile, plays
    /// for free at a random enemy and reaches its result pile before the next card is drawn. A card
    /// drawn once the fight is decided stays in the hand (`CardCmd.AutoPlay` returns).
    /// `TODO(4.7b5)`: its cap of nine plays a turn when every enemy has infinite HP (event dummies only).
    pub(super) fn after_card_drawn_early(&mut self, card: &CardInstance) {
        if self.powers.is_none()
            || self.effects.is_none()
            || self.over()
            || self.player.power(id::HELLRAISER) <= 0
            || !self.db.def(card.def).tags.contains(&CardTag::Strike)
        {
            return;
        }
        let Some(pos) = self.hand.cards().iter().position(|c| c.uid == card.uid) else {
            return;
        };
        let card = self.hand.remove_at(pos).expect("position is in range");
        self.play.push_bottom(card);
        let floor = self.stack.len();
        self.stack.push(super::Frame::Queue {
            cards: std::collections::VecDeque::from([card]),
            force_exhaust: false,
        });
        self.resume_until(floor, true);
    }

    /// How many times a card plays (`CardModel.GeneratePlayCount`, `CardModel.cs:2030-2035`): 1,
    /// plus what `Hook.ModifyCardPlayCount` adds, and then `AfterModifyingCardPlayCount` runs on
    /// every power that changed it. One Two Punch adds one pass for each of its owner's Attacks
    /// (one per power, not per stack) and then loses a stack (`OneTwoPunchPower`); Duplication does
    /// the same for a card of any type.
    /// Throwing Axe is the only relic that changes the count. `TODO(6.2)`: the
    /// enchantment replay count, which needs the run to add enchantments.
    pub(super) fn card_play_count(&mut self, card: &CardInstance) -> u32 {
        // `GetEnchantedReplayCount() + 1`: Soldier's Stew's `BaseReplayCount`, which an enchantment
        // (Spiral, Glam) adds to.
        let mut count = 1
            + self.replay_bonus.get(&card.uid).copied().unwrap_or(0)
            + self.enchantment_extra_plays(card.uid);
        // Throwing Axe adds a pass to the first card of the fight, then is spent
        // (`ThrowingAxe.ModifyCardPlayCount`, `AfterModifyingCardPlayCount`).
        if self.relic_db.is_some()
            && self.relics.iter().any(|r| r.id == "THROWING_AXE")
            && !self.relic_used.contains("THROWING_AXE")
        {
            count += 1;
            self.relic_used.insert("THROWING_AXE");
        }
        if self.powers.is_none() {
            return count;
        }
        let is_attack = self.db.def(card.def).card_type == CardType::Attack;
        let mut modifiers = Vec::new();
        for p in &self.player.powers {
            // `DuplicationPower.ModifyCardPlayCount`: one more pass for any card of its owner.
            if (p.id == id::ONE_TWO_PUNCH && is_attack) || p.id == id::DUPLICATION {
                count += 1;
                modifiers.push(p.id.clone());
            }
        }
        for power in modifiers {
            self.apply_power_to(Slot::Player, &power, -1, None);
        }
        count
    }

    /// `Hook.BeforeCardPlayed` for the powers, after the card paid its cost and moved to the play
    /// pile (`CardModel.OnPlayWrapper`, `CardModel.cs:1926`):
    /// - Free Attack uses up a stack when its owner plays an Attack from the hand or the play pile
    ///   (`FreeAttackPower`), auto-played ones included.
    /// - Rupture notes the card, so HP it costs is paid out as Strength after the card
    ///   (`RupturePower.BeforeCardPlayed`, on the owner's own turn only).
    /// - Juggling counts its owner's Attacks this turn, and the third one is cloned into the hand
    ///   once per stack (`JugglingPower.BeforeCardPlayed`). A clone is not a card that entered
    ///   combat as new, so Stomp and Midnight do not catch up on it.
    pub(super) fn power_before_card_played(&mut self, card: &CardInstance) {
        if self.powers.is_none() {
            return;
        }
        let is_attack = self.db.def(card.def).card_type == CardType::Attack;
        let ids: Vec<String> = self.player.powers.iter().map(|p| p.id.clone()).collect();
        for power in ids {
            let Some(instance) = self.player.power_instance_mut(&power) else {
                continue;
            };
            let stacks = instance.amount;
            match power.as_str() {
                id::FREE_ATTACK
                    if is_attack && self.play.cards().iter().any(|c| c.uid == card.uid) =>
                {
                    self.apply_power_to(Slot::Player, id::FREE_ATTACK, -1, None);
                }
                id::RUPTURE if self.side == Side::Player => {
                    instance.pending_strength.insert(card.uid, 0);
                }
                id::JUGGLING if is_attack => {
                    instance.counter += 1;
                    if instance.counter == 3 && !self.over() {
                        for _ in 0..stacks {
                            let clone = self.clone_card(card);
                            if self.hand.len() < MAX_HAND {
                                self.hand.push_bottom(clone);
                            } else {
                                self.discard.push_bottom(clone);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// `Hook.AfterCardPlayed` for the powers, once the card's effects are done and before it moves
    /// to its result pile (`CardModel.OnPlayWrapper`, `CardModel.cs:1957`). Rage gives block after
    /// its owner's Attack, as block no modifier touches; Rupture pays out the Strength that the
    /// card's HP cost earned. The game runs this only while the fight is in progress.
    /// `TODO(4.7b1a)`: confirm against a live log that the play which ends the fight skips it.
    pub(super) fn power_after_card_played(&mut self, card: &CardInstance) {
        if self.powers.is_none() || self.over() {
            return;
        }
        let is_attack = self.db.def(card.def).card_type == CardType::Attack;
        let is_skill = self.db.def(card.def).card_type == CardType::Skill;
        let ids: Vec<String> = self.player.powers.iter().map(|p| p.id.clone()).collect();
        for power in ids {
            let Some(instance) = self.player.power_instance_mut(&power) else {
                continue;
            };
            let stacks = instance.amount;
            match power.as_str() {
                id::RAGE if is_attack => {
                    self.gain_block_to(
                        Slot::Player,
                        stacks.max(0) as u32,
                        ValueProp::UNPOWERED,
                        None,
                    );
                }
                id::SMOGGY if is_skill => self.smoggy_after_skill_played(),
                id::TENDER => self.tender_after_card_played(),
                id::RUPTURE => {
                    if let Some(owed) = instance.pending_strength.remove(&card.uid) {
                        self.apply_power_to(Slot::Player, id::STRENGTH, owed, None);
                    }
                }
                _ => {}
            }
        }
        self.curl_up_after_card_played(card);
        // `SlowPower.AfterCardPlayed`: every card played, whoever's, adds one to the count its
        // owner's damage taken grows by.
        for i in self.enemy_order.clone() {
            if let Some(slow) = self.enemies[i].power_instance_mut(id::SLOW) {
                slow.counter += 1;
            }
        }
    }

    /// Rupture's `AfterDamageReceived`: HP its owner loses on its own turn becomes Strength. HP a
    /// card in play costs is held until the card's play ends (`RupturePower.AfterCardPlayed`), so
    /// the card's own damage does not get the Strength; any other HP loss pays at once.
    /// Fully blocked damage does nothing.
    pub(super) fn rupture_after_damage_received(
        &mut self,
        target: Slot,
        result: DamageResult,
        card_source: Option<u32>,
    ) {
        if self.powers.is_none() || target != Slot::Player || self.side != Side::Player {
            return;
        }
        let Some(instance) = self.player.power_instance_mut(id::RUPTURE) else {
            return;
        };
        if result.hp_lost == 0 {
            return;
        }
        let stacks = instance.amount;
        match card_source.and_then(|uid| instance.pending_strength.get_mut(&uid)) {
            Some(owed) => *owed += stacks,
            None => self.apply_power_to(Slot::Player, id::STRENGTH, stacks, None),
        }
    }

    /// Juggling's `AfterApplied`: its count of Attacks played this turn starts from the Attack
    /// plays that already began (`JugglingPower.AfterApplied`, `CardPlaysStarted`), whatever the
    /// count was before.
    pub(super) fn juggling_after_applied(&mut self, target: Slot) {
        let started = self
            .history
            .iter()
            .filter(|e| {
                e.kind == HistoryKind::AttackPlayStarted
                    && e.round == self.round
                    && e.turn == self.turn
                    && e.side == self.side
            })
            .count() as i32;
        if let Some(p) = self.creature_mut(target).power_instance_mut(id::JUGGLING) {
            p.counter = started;
        }
    }

    /// `Hook.AfterCardExhausted` for the powers, once the card is in the exhaust pile
    /// (`CardCmd.Exhaust`). Feel No Pain gives its stacks as block that Dexterity and Frail leave
    /// alone. Dark Embrace draws its stacks, unless an Ethereal card at the end of the turn was
    /// exhausted: that is counted and drawn after the hand is flushed.
    pub(super) fn power_after_card_exhausted(&mut self, caused_by_ethereal: bool) {
        if self.powers.is_none() || self.over() {
            return;
        }
        let ids: Vec<String> = self.player.powers.iter().map(|p| p.id.clone()).collect();
        for power in ids {
            let Some(instance) = self.player.power_instance_mut(&power) else {
                continue;
            };
            let stacks = instance.amount;
            match power.as_str() {
                id::FEEL_NO_PAIN => {
                    self.gain_block_to(
                        Slot::Player,
                        stacks.max(0) as u32,
                        ValueProp::UNPOWERED,
                        None,
                    );
                }
                id::DARK_EMBRACE if caused_by_ethereal => instance.counter += 1,
                id::DARK_EMBRACE => {
                    self.draw(stacks.max(0) as usize);
                }
                _ => {}
            }
        }
    }

    /// `Hook.AfterBlockGained` for the powers, after every block gain with the amount that was
    /// really gained (`CreatureCmd.GainBlock`, `CreatureCmd.cs:700`). Juggernaut hits a random
    /// living enemy for its stacks, as damage no modifier changes, for each gain above 0 its
    /// owner gets (`JuggernautPower`). The target comes from the `targets` stream.
    pub(super) fn after_block_gained(&mut self, target: Slot, amount: f64) {
        let stacks = self.player.power(id::JUGGERNAUT);
        if self.powers.is_none() || self.over() || amount <= 0.0 || target != Slot::Player {
            return;
        }
        if stacks <= 0 {
            return;
        }
        let living: Vec<usize> = self
            .enemy_order
            .clone()
            .into_iter()
            .filter(|i| !self.enemies[*i].is_dead())
            .collect();
        let Some(pick) = self.rngs.targets.next_item_index(living.len()) else {
            return;
        };
        self.deal_damage(
            Some(Slot::Player),
            Slot::Enemy(living[pick]),
            f64::from(stacks),
            ValueProp::UNPOWERED,
            None,
        );
    }

    /// `Hook.AfterPowerAmountChanged` for the powers: Vicious draws its stacks whenever its owner
    /// applies Vulnerable (`ViciousPower`), for a change above 0.
    pub(super) fn after_power_amount_changed(
        &mut self,
        power: &str,
        amount: i32,
        applier: Option<Slot>,
    ) {
        let stacks = self.player.power(id::VICIOUS);
        if self.powers.is_none()
            || self.over()
            || amount <= 0
            || applier != Some(Slot::Player)
            || power != id::VULNERABLE
            || stacks <= 0
        {
            return;
        }
        self.draw(stacks as usize);
    }
}
