//! What relics do in a fight: the hook points of the fight's start, turns, damage and end.
//!
//! A submodule of `combat` so it can reach the fight's private state. The game walks hook
//! listeners in `CombatState.IterateHookListeners` order (`CombatState.cs:411-450`): the player's
//! powers, then the player's relics in the order obtained, then the enemies' powers. A relic's
//! behaviour is a branch on its id here, and its numbers come from [`RelicDb`], so a patch that
//! retunes a relic needs no code change. A fight with no `RelicDb` has no relic behaviour.
//!
//! The fight's start is `CombatRoom.Enter` (`AfterRoomEntered`, `CombatRoom.cs:228`), then
//! `CombatManager.StartCombatInternal` (`BeforeCombatStart`, `:594`), then the first turn. A won
//! fight ends with `AfterCombatEnd`, `AfterCombatVictoryEarly` and `AfterCombatVictory`
//! (`CombatManager.EndCombatInternal`, `:1318-1329`; `Hook.AfterCombatVictory`, `Hook.cs:352`). A
//! lost fight runs none of them (`CombatManager.ProcessPendingLoss`, `:1274`).
//! `TODO(4.7b1a)`: no recorded Act 1 fight pairs a relic with a power at one hook, so only a live log confirms the order of relics against powers at each hook, and
//! `AfterBlockCleared` on turn 1.

use super::hooks::{BlockSource, TEMPORARY_STATS, ValueProp, id};
use super::{
    Choice, ChoiceKind, Combat, FightState, Frame, HistoryKind, RoomKind, Side, Slot, TurnPhase,
};
use crate::card::CardTag;
use crate::card::Cost;
use crate::card::{CardIdx, CardInstance, CardType, Keyword, Rarity};
use crate::combat::card_hooks::CostMod;
use crate::creature::DamageResult;
use crate::relic::RelicDbError;
use crate::rng::dotnet_sort_by;

/// The most block Sturdy Clamp lets its owner keep into the next turn
/// (`SturdyClamp._maxRetainedBlock`).
const STURDY_CLAMP_MAX_RETAINED_BLOCK: u32 = 10;

/// How many Attacks a Pen Nib cycle takes (`PenNib._attacksThreshold`).
const PEN_NIB_ATTACKS: i32 = 10;

/// The per-turn bits of Rainbow Ring: a card type seen, and the one activation of the turn
/// (`RainbowRing._attacksPlayedThisTurn` and the others, `ActivationCountThisTurn`).
const RAINBOW_BITS: [&str; 4] = [
    "RAINBOW_ATTACK",
    "RAINBOW_SKILL",
    "RAINBOW_POWER",
    "RAINBOW_DONE",
];

/// The power ids a modelled relic applies, which `Combat::with_relics` checks against the power
/// data so a missing one fails when the fight is built, not in the middle of it.
pub(super) fn relic_powers(relic: &str) -> &'static [&'static str] {
    match relic {
        "VAJRA" => &[id::STRENGTH],
        "BRONZE_SCALES" => &[id::THORNS],
        "AKABEKO" => &[id::VIGOR],
        "ODDLY_SMOOTH_STONE" => &[id::DEXTERITY],
        "GORGET" => &[id::PLATING],
        "BAG_OF_MARBLES" => &[id::VULNERABLE],
        "RED_MASK" => &[id::WEAK],
        "BRIMSTONE" => &[id::STRENGTH],
        "RED_SKULL" | "GIRYA" | "SLING_OF_COURAGE" => &[id::STRENGTH],
        "SELF_FORMING_CLAY" => &[id::SELF_FORMING_CLAY],
        "KUNAI" => &[id::DEXTERITY],
        "SHURIKEN" => &[id::STRENGTH],
        "RAINBOW_RING" => &[id::STRENGTH, id::DEXTERITY],
        "SWORD_OF_JADE" | "EMBER_TEA" | "PHILOSOPHERS_STONE" => &[id::STRENGTH],
        "DIAMOND_DIADEM" => &[id::BLUR],
        "SNECKO_EYE" | "FAKE_SNECKO_EYE" => &[id::CONFUSED],
        "SPARKLING_ROUGE" => &[id::STRENGTH, id::DEXTERITY],
        "TOASTY_MITTENS" => &[id::STRENGTH],
        _ => &[],
    }
}

impl Combat {
    /// A var of a held relic. The relic was checked against the data by `with_relics`.
    fn relic_var(&self, relic: &str, name: &str) -> Result<i32, RelicDbError> {
        let db = self.relic_db.as_ref().expect("a held relic has relic data");
        Ok(db.var(relic, name)? as i32)
    }

    /// The ids of the relics the player holds, in the order obtained. The game walks a list built
    /// before the first hook ran, so a hook that changes the relics does not change this walk.
    fn held_relic_ids(&self) -> Vec<String> {
        if self.relic_db.is_none() {
            return Vec::new();
        }
        self.relics.iter().map(|r| r.id.clone()).collect()
    }

    /// `Hook.AfterCreatureAddedToCombat` for an enemy that joined mid-fight (`CreatureCmd.Add`).
    /// Philosopher's Stone gives it Strength with no applier
    /// (`PhilosophersStone.AfterCreatureAddedToCombat`), and Fur Coat sets its HP to 1 in a marked
    /// room (`FurCoat.AfterCreatureAddedToCombat`). Murderous and Sandpit are not relics, and no
    /// other relic overrides the hook.
    pub(super) fn relics_after_creature_added_to_combat(&mut self, enemy: usize) {
        for relic in self.held_relic_ids() {
            match relic.as_str() {
                "PHILOSOPHERS_STONE" => {
                    let strength = self.relic_var(&relic, "StrengthPower").expect("in data");
                    self.apply_power_to(Slot::Enemy(enemy), id::STRENGTH, strength, None);
                }
                "FUR_COAT" if self.marked_room => self.enemies[enemy].hp = 1,
                _ => {}
            }
        }
    }

    /// `Hook.AfterRoomEntered` for a combat room. Vajra, Oddly Smooth Stone and Gorget apply their
    /// power to their owner, who is also the applier (`Vajra.AfterRoomEntered`).
    pub(super) fn relics_after_room_entered(&mut self) {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            let (power, var) = match relic.as_str() {
                "VAJRA" | "SWORD_OF_JADE" => (id::STRENGTH, "StrengthPower"),
                // `BronzeScales.AfterRoomEntered`: its `ThornsPower` var in Thorns, applied by its
                // owner to itself, so every hit an enemy lands is answered.
                "BRONZE_SCALES" => (id::THORNS, "ThornsPower"),
                // `EmberTea.AfterRoomEntered`: Strength for its first `Combats` fights.
                "EMBER_TEA" => {
                    if !self.relics[i].used_up {
                        let strength = self.relic_var(&relic, "StrengthPower").expect("in data");
                        self.apply_power_to(
                            Slot::Player,
                            id::STRENGTH,
                            strength,
                            Some(Slot::Player),
                        );
                        self.spend_relic_combat(i, &relic);
                    }
                    continue;
                }
                // `PhilosophersStone.AfterRoomEntered`: every living enemy gains Strength, with no
                // applier. `relics_after_creature_added_to_combat` does the same for a monster
                // that joins mid-fight.
                "PHILOSOPHERS_STONE" => {
                    let strength = self.relic_var(&relic, "StrengthPower").expect("in data");
                    for e in self.enemy_order.clone() {
                        if !self.enemies[e].is_dead() {
                            self.apply_power_to(Slot::Enemy(e), id::STRENGTH, strength, None);
                        }
                    }
                    continue;
                }
                "ODDLY_SMOOTH_STONE" => (id::DEXTERITY, "DexterityPower"),
                "GORGET" => (id::PLATING, "PlatingPower"),
                // Red Skull checks its threshold when the room is entered, too.
                "RED_SKULL" => {
                    self.red_skull_update(&relic);
                    continue;
                }
                // `Girya.AfterRoomEntered`: its lift count is its Strength; none before a lift.
                "GIRYA" => {
                    let lifted = self.relics[i].counter;
                    if lifted > 0 {
                        self.apply_power_to(Slot::Player, id::STRENGTH, lifted, Some(Slot::Player));
                    }
                    continue;
                }
                "SLING_OF_COURAGE" if self.room == RoomKind::Elite => {
                    (id::STRENGTH, "StrengthPower")
                }
                "STONE_CRACKER" => {
                    self.stone_cracker_upgrade(&relic);
                    continue;
                }
                // `GhostSeed.AfterRoomEntered`: every Strike and Defend of the fight is Ethereal.
                "GHOST_SEED" => {
                    let cards: Vec<CardInstance> = [
                        &self.draw,
                        &self.hand,
                        &self.discard,
                        &self.exhaust,
                        &self.play,
                    ]
                    .into_iter()
                    .flat_map(|pile| pile.cards().iter().copied())
                    .collect();
                    for card in cards {
                        self.ghost_seed_touches(&card);
                    }
                    continue;
                }
                // `LavaLamp.AfterRoomEntered`: no damage taken yet in this room.
                "LAVA_LAMP" => {
                    self.relics[i].flag = false;
                    continue;
                }
                _ => continue,
            };
            let amount = self.relic_var(&relic, var).expect("var is in the data");
            self.apply_power_to(Slot::Player, power, amount, Some(Slot::Player));
        }
    }

    /// One fight spent by a relic that works for a few fights (Ember Tea, Tea of Discourtesy, Bone
    /// Tea): `counter` counts fights used, and the relic is used up at its `Combats` var
    /// (`CombatsLeft--` in the game, which is used up at 0).
    fn spend_relic_combat(&mut self, index: usize, relic: &str) {
        let combats = self
            .relic_var(relic, "Combats")
            .expect("var is in the data");
        self.relics[index].counter += 1;
        if self.relics[index].counter >= combats {
            self.relics[index].used_up = true;
        }
    }

    /// `StoneCracker.AfterRoomEntered`: upgrades `Cards` draw-pile cards that can be upgraded,
    /// picked by a `StableShuffle` on the `combat_card_selection` stream. The pile is already
    /// shuffled when the room is entered (`CombatManager.SetUpCombat` populates it), and the game's
    /// `List.Sort` is an insertion sort below 17 items (and an introsort above, ported as
    /// `dotnet_sort_by`), so copies of the same card (same id and
    /// upgrade level, `CardModel.CompareTo`) keep their order in the pile: a Strike's place in the
    /// sorted list, and so which copy is upgraded, follows the pile, not the deck order (found by
    /// step 4.5c in 4 recorded fights). Fewer upgradable cards than `Cards` upgrades them all, and a
    /// shuffle of nothing draws nothing.
    fn stone_cracker_upgrade(&mut self, relic: &str) {
        let count = self.relic_var(relic, "Cards").expect("var is in the data") as usize;
        let mut options: Vec<_> = self
            .draw
            .cards()
            .iter()
            .filter(|c| self.upgradable(c))
            .copied()
            .collect();
        dotnet_sort_by(&mut options, |a, b| {
            (a.def, a.upgrade).cmp(&(b.def, b.upgrade))
        });
        self.rngs.card_selection.unstable_shuffle(&mut options);
        for picked in options.into_iter().take(count) {
            if let Some(card) = self
                .draw
                .cards_mut()
                .iter_mut()
                .find(|c| c.uid == picked.uid)
            {
                card.upgrade = 1;
            }
        }
    }

    /// `Hook.BeforeCombatStart`. Anchor gains its Block as unpowered block, so Dexterity does not
    /// add to it (`Anchor.BeforeCombatStart`, `BlockVar(10m, ValueProp.Unpowered)`).
    ///
    /// Pantograph heals its Heal before a Boss fight (`Pantograph.BeforeCombatStart`).
    pub(super) fn relics_before_combat_start(&mut self) {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            match relic.as_str() {
                // `SneckoEye.BeforeCombatStart` (and its Fake): one Confused on its owner.
                "SNECKO_EYE" | "FAKE_SNECKO_EYE" => {
                    self.apply_power_to(Slot::Player, id::CONFUSED, 1, Some(Slot::Player));
                }
                "ANCHOR" | "FAKE_ANCHOR" => {
                    let block = self.relic_var(&relic, "Block").expect("var is in the data");
                    self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                }
                // `TeaOfDiscourtesy.BeforeCombatStart`: `DazedCount` Dazed at random places of the
                // draw pile, for its first `Combats` fights. Its Heal var is only text.
                "TEA_OF_DISCOURTESY" if !self.relics[i].used_up => {
                    let count = self.relic_var(&relic, "DazedCount").expect("in data");
                    self.add_to_draw_at_random(self.dazed, count as usize);
                    self.spend_relic_combat(i, &relic);
                }
                // `FurCoat.BeforeCombatStart`: in a marked room every enemy drops to 1 HP.
                // `relics_after_creature_added_to_combat` does it for a monster added later.
                "FUR_COAT" if self.marked_room => {
                    for enemy in &mut self.enemies {
                        if !enemy.is_dead() {
                            enemy.hp = 1;
                        }
                    }
                }
                // `BeltBuckle.BeforeCombatStart`: the Dexterity comes with an empty belt.
                "BELT_BUCKLE" if !self.belt_has_potion() => self.belt_buckle_apply(&relic),
                // `DelicateFrond.BeforeCombatStart`: roll and procure potions until the belt is full.
                "DELICATE_FROND" => self.fill_belt_with_random_potions(),
                "PANTOGRAPH" if self.room == RoomKind::Boss => {
                    let heal = self.relic_var(&relic, "Heal").expect("var is in the data");
                    self.heal_player(heal as u32);
                }
                _ => {}
            }
        }
    }

    /// `Hook.BeforeCombatStartLate`, after every listener's `BeforeCombatStart` (`Hook.cs:311-323`):
    /// Petrified Toad procures a Potion-Shaped Rock, which fails quietly with a full belt or Sozu.
    pub(super) fn relics_before_combat_start_late(&mut self) {
        for relic in self.held_relic_ids() {
            if relic == "PETRIFIED_TOAD" {
                let _ = self.try_to_procure("POTION_SHAPED_ROCK");
            }
        }
    }

    /// Whether the belt holds a potion (`Player.Potions.Any()`).
    fn belt_has_potion(&self) -> bool {
        self.belt.iter().any(Option::is_some)
    }

    /// Belt Buckle's Dexterity, once per empty belt (`BeltBuckle.ApplyDexterity`): no applier, and
    /// only if it is not already on.
    fn belt_buckle_apply(&mut self, relic: &str) {
        if self.relic_used.insert("BELT_BUCKLE_DEX") {
            let dex = self.relic_var(relic, "DexterityPower").expect("in data");
            self.apply_power_to(Slot::Player, id::DEXTERITY, dex, None);
        }
    }

    /// `Hook.AfterPotionUsed`. The slot emptied before this runs, so Belt Buckle sees the belt
    /// without the potion and gives its Dexterity for the last one; Reptile Trinket gives
    /// Strength for this turn (`ReptileTrinket.AfterPotionUsed`, while the fight is on).
    pub(super) fn relics_after_potion_used(&mut self) {
        if self.over() {
            return;
        }
        for relic in self.held_relic_ids() {
            match relic.as_str() {
                "BELT_BUCKLE" if !self.belt_has_potion() => self.belt_buckle_apply(&relic),
                "REPTILE_TRINKET" => {
                    let strength = self.relic_var(&relic, "StrengthPower").expect("in data");
                    self.apply_power_to(
                        Slot::Player,
                        id::REPTILE_TRINKET,
                        strength,
                        Some(Slot::Player),
                    );
                }
                _ => {}
            }
        }
    }

    /// `Hook.AfterPotionDiscarded`: Belt Buckle gives its Dexterity when the belt is now empty
    /// (`BeltBuckle.AfterPotionDiscarded`).
    pub(super) fn relics_after_potion_discarded(&mut self) {
        if self.over() || self.belt_has_potion() {
            return;
        }
        for relic in self.held_relic_ids() {
            if relic == "BELT_BUCKLE" {
                self.belt_buckle_apply(&relic);
            }
        }
    }

    /// `Hook.AfterPotionProcured`: Belt Buckle takes its Dexterity back once the belt holds a
    /// potion (`BeltBuckle.AfterPotionProcured`, only if it is on).
    pub(super) fn relics_after_potion_procured(&mut self) {
        if self.over() || !self.belt_has_potion() {
            return;
        }
        for relic in self.held_relic_ids() {
            if relic == "BELT_BUCKLE" && self.relic_used.remove("BELT_BUCKLE_DEX") {
                let dex = self.relic_var(&relic, "DexterityPower").expect("in data");
                self.apply_power_to(Slot::Player, id::DEXTERITY, -dex, None);
            }
        }
    }

    /// `Hook.ShouldProcurePotion`: Sozu stops the player from getting any potion.
    pub(super) fn relics_should_procure_potion(&self) -> bool {
        !self.holds_relic("SOZU")
    }

    /// `Hook.BeforeSideTurnStart` for the player's side. Bag of Marbles and Red Mask put their
    /// debuff on every living enemy on the first turn only, with the player as the applier, so
    /// Vicious draws for the Vulnerable (`BagOfMarbles.BeforeSideTurnStart`: `TurnNumber <= 1`).
    ///
    /// Demon Tongue forgets that it triggered, on every turn (`DemonTongue.BeforeSideTurnStart`).
    pub(super) fn relics_before_player_turn_start(&mut self) {
        for relic in self.held_relic_ids() {
            let (power, var) = match relic.as_str() {
                "BAG_OF_MARBLES" if self.turn <= 1 => (id::VULNERABLE, "VulnerablePower"),
                "RED_MASK" if self.turn <= 1 => (id::WEAK, "WeakPower"),
                "DEMON_TONGUE" => {
                    self.relic_used.remove("DEMON_TONGUE");
                    continue;
                }
                // `VelvetChoker.BeforeSideTurnStart` and `BrilliantScarf.BeforeSideTurnStart`: the
                // plays of a turn start over.
                "VELVET_CHOKER" => {
                    self.relic_counters.insert("VELVET_CHOKER", 0);
                    continue;
                }
                "BRILLIANT_SCARF" => {
                    self.relic_counters.insert("BRILLIANT_SCARF", 0);
                    continue;
                }
                // `MusicBox.BeforeSideTurnStart`: a new turn may make one more clone.
                "MUSIC_BOX" => {
                    self.relic_used.remove("MUSIC_BOX_USED");
                    self.relic_counters.remove("MUSIC_BOX_CARD");
                    continue;
                }
                // `BeatingRemnant.BeforeSideTurnStart`: the HP it capped starts over each turn.
                "BEATING_REMNANT" => {
                    self.relic_counters.insert("BEATING_REMNANT", 0);
                    continue;
                }
                // `Orichalcum.BeforeSideTurnStart` clears the arming of the last turn end.
                // `FakeOrichalcum.BeforeSideTurnStart` clears its arming the same way.
                "ORICHALCUM" | "FAKE_ORICHALCUM" => {
                    self.relic_used.remove(relic.as_str());
                    continue;
                }
                // The attack counters of a turn start over (`Kunai.BeforeSideTurnStart` and its
                // siblings Shuriken and Ornamental Fan).
                "KUNAI" => {
                    self.relic_counters.insert("KUNAI", 0);
                    continue;
                }
                "SHURIKEN" => {
                    self.relic_counters.insert("SHURIKEN", 0);
                    continue;
                }
                "ORNAMENTAL_FAN" => {
                    self.relic_counters.insert("ORNAMENTAL_FAN", 0);
                    continue;
                }
                // `Pocketwatch.BeforeSideTurnStart`: this turn's plays become last turn's.
                "POCKETWATCH" => {
                    let played = self.relic_counters.insert("POCKETWATCH", 0).unwrap_or(0);
                    self.relic_counters.insert("POCKETWATCH_LAST", played);
                    continue;
                }
                // `RainbowRing.BeforeSideTurnStart`: the types seen and the activation start over.
                "RAINBOW_RING" => {
                    for bit in RAINBOW_BITS {
                        self.relic_used.remove(bit);
                    }
                    continue;
                }
                _ => continue,
            };
            let amount = self.relic_var(&relic, var).expect("var is in the data");
            for i in self.enemy_order.clone() {
                if !self.enemies[i].is_dead() {
                    self.apply_power_to(Slot::Enemy(i), power, amount, Some(Slot::Player));
                }
            }
        }
    }

    /// `Hook.ShouldPlayerResetEnergy` (`CombatManager.SetupPlayerTurn`, `:892`): every listener
    /// must agree. Ice Cream refuses after turn 1, so the turn adds its energy to what is left
    /// (`IceCream.ShouldPlayerResetEnergy`).
    pub(super) fn relics_should_reset_energy(&self) -> bool {
        let ice_cream = self.held_relic_ids().iter().any(|r| r == "ICE_CREAM");
        !ice_cream || self.turn == 1
    }

    /// What relics add to the energy of a turn (`Hook.ModifyMaxEnergy`). Bread gives `GainEnergy`
    /// except on turn 1 (`Bread.ModifyMaxEnergy`).
    pub(super) fn relics_max_energy_bonus(&self) -> u32 {
        let mut bonus = 0;
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            match relic.as_str() {
                "BREAD" if self.turn != 1 => {
                    bonus += self
                        .relic_var(&relic, "GainEnergy")
                        .expect("var is in the data") as u32;
                }
                // The boss relics and event relics that add their Energy every turn.
                "BLESSED_ANTLER" | "BLOOD_SOAKED_ROSE" | "ECTOPLASM" | "PHILOSOPHERS_STONE"
                | "PRISMATIC_GEM" | "SPIKED_GAUNTLETS" | "VELVET_CHOKER" | "WHISPERING_EARRING"
                | "SOZU" => {
                    bonus += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                // `PumpkinCandle.ModifyMaxEnergy`: only while it has charges left.
                "PUMPKIN_CANDLE" if self.relics[i].counter > 0 => {
                    bonus += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                // `PaelsFlesh.ModifyMaxEnergy`: from the third turn on.
                "PAELS_FLESH" if self.turn >= 3 => {
                    bonus += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                _ => {}
            }
        }
        bonus
    }

    /// `Hook.TryModifyEnergyCostInCombat` for relics: Spiked Gauntlets makes each Power cost 1
    /// more (`SpikedGauntlets.TryModifyEnergyCostInCombat`, a constant). Only `Cost::Energy` cards
    /// reach this, so an X-cost Power is untouched.
    pub(super) fn relics_modify_energy_cost(&self, card: &CardInstance, cost: i32) -> i32 {
        let gauntlets =
            self.relic_db.is_some() && self.relics.iter().any(|r| r.id == "SPIKED_GAUNTLETS");
        if gauntlets && self.db.def(card.def).card_type == CardType::Power {
            cost + 1
        } else {
            cost
        }
    }

    /// `Hook.TryModifyEnergyCostInCombatLate`, after every other cost modifier. Brilliant Scarf makes
    /// the card that would be its `Cards`-th play of the turn free while it is in the hand or the
    /// play pile (`BrilliantScarf.TryModifyEnergyCostInCombatLate`, `ShouldModifyCost`).
    pub(super) fn relics_modify_energy_cost_late(&self, card: &CardInstance, cost: i32) -> i32 {
        if self.relic_db.is_none() {
            return cost;
        }
        let Some(scarf) = self.relics.iter().find(|r| r.id == "BRILLIANT_SCARF") else {
            return cost;
        };
        let needed = self
            .relic_var(&scarf.id, "Cards")
            .expect("var is in the data");
        let played = self
            .relic_counters
            .get("BRILLIANT_SCARF")
            .copied()
            .unwrap_or(0);
        let reachable = [&self.hand, &self.play]
            .iter()
            .any(|pile| pile.cards().iter().any(|c| c.uid == card.uid));
        if played == needed - 1 && reachable {
            0
        } else {
            cost
        }
    }

    /// `Hook.ShouldPlay` for the relics (`CardModel.CanPlay`, `CardCmd.AutoPlay`). Velvet Choker
    /// refuses every play, auto-plays too, once `Cards` plays have finished this turn
    /// (`VelvetChoker.ShouldPlay`).
    pub(super) fn relics_should_play(&self) -> bool {
        if self.relic_db.is_none() {
            return true;
        }
        let Some(choker) = self.relics.iter().find(|r| r.id == "VELVET_CHOKER") else {
            return true;
        };
        let limit = self
            .relic_var(&choker.id, "Cards")
            .expect("var is in the data");
        self.relic_counters
            .get("VELVET_CHOKER")
            .copied()
            .unwrap_or(0)
            < limit
    }

    /// `Hook.AfterAutoPrePlayPhaseEntered`, once the turn's setup is done and before the player may
    /// act (`CombatManager.RunAutoPrePlayPhase`). History Course, from the second turn on, auto-plays
    /// a dupe of the last Attack the player finished on its previous turn, skipping dupes
    /// (`HistoryCourse.AfterAutoPrePlayPhaseEntered`). The card is queued for the frame loop, which
    /// can stop for a choice the dupe asks.
    pub(super) fn relics_after_auto_pre_play_phase_entered(&mut self) {
        for relic in self.held_relic_ids() {
            if relic == "HISTORY_COURSE" && self.turn != 1 && !self.over() {
                let last = self.history.iter().rev().find(|e| {
                    e.kind == HistoryKind::AttackPlayed
                        && e.turn + 1 == self.turn
                        && e.card.is_some_and(|c| !self.dupes.contains(&c.uid))
                });
                let Some(snapshot) = last.and_then(|e| e.card) else {
                    continue;
                };
                // The dupe copies the card as it is now, which a relic may have upgraded since.
                let source = self.card_by_uid(snapshot.uid).unwrap_or(snapshot);
                let dupe = self.clone_card(&source);
                self.dupes.insert(dupe.uid);
                self.play.push_bottom(dupe);
                self.stack.push(Frame::Queue {
                    cards: std::collections::VecDeque::from([dupe]),
                    force_exhaust: false,
                });
            }
        }
    }

    /// Adds `count` cards of one kind (Dazed, Soot) to the draw pile, each at a random place picked
    /// on the `shuffle` stream
    /// (`CardPileCmd.AddToCombatAndPreview<T>` with `CardPilePosition.Random`, whose index is
    /// `Rng.Shuffle.NextInt(pile.Count + 1)`, `CardPileCmd.cs:510`). Nothing is added once the
    /// fight is decided (`AddGeneratedCardsToCombat` needs a fight in progress).
    pub(super) fn add_to_draw_at_random(&mut self, def: Option<CardIdx>, count: usize) {
        let Some(def) = def else { return };
        for _ in 0..count {
            if self.over() {
                return;
            }
            let card = self.new_instance(def, 0);
            let at = self.rngs.shuffle.next_int(self.draw.len() as i32 + 1) as usize;
            self.draw.insert_at(at, card);
            self.after_card_entered_combat(&card);
        }
    }

    /// `Hook.AfterEnergyReset`. Venerable Tea Set gives its Energy once after a rest site, then
    /// clears the flag the run set (`VenerableTeaSet.AfterEnergyReset`).
    pub(super) fn relics_after_energy_reset(&mut self) {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            if (relic == "VENERABLE_TEA_SET" || relic == "FAKE_VENERABLE_TEA_SET")
                && self.relics[i].flag
            {
                self.energy += self
                    .relic_var(&relic, "Energy")
                    .expect("var is in the data") as u32;
                self.relics[i].flag = false;
            }
            // `ArtOfWar.AfterEnergyReset`: from turn 2, Energy when the last turn had no Attack.
            if relic == "ART_OF_WAR" {
                if self.turn > 1 && !self.relic_used.contains("ART_OF_WAR_LAST") {
                    self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                self.relic_used.remove("ART_OF_WAR_LAST");
                self.relic_used.remove("ART_OF_WAR_THIS");
            }
        }
    }

    /// `Hook.BeforeHandDraw` for the relics from index `from` of the held list on. Pendulum counts
    /// the turn, wrapping at its Turns (`Pendulum.BeforeHandDraw`); the count survives the fight
    /// (`[SavedProperty] TurnsSeen`). Toolbox rolls its colorless cards on turn 1 and asks which
    /// one to take (`Toolbox.BeforeHandDraw`). Returns the index to carry on from with the pick it
    /// is waiting for, or `None` when every relic has run.
    pub(super) fn relics_before_hand_draw(&mut self, from: usize) -> Option<(usize, Choice)> {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate().skip(from) {
            match relic.as_str() {
                "PENDULUM" => {
                    let turns = self.relic_var(&relic, "Turns").expect("var is in the data");
                    self.relics[i].counter = (self.relics[i].counter + 1) % turns;
                }
                // `PollinousCore.BeforeHandDraw`: `TurnsSeen++` (a saved property).
                "POLLINOUS_CORE" => self.relics[i].counter += 1,
                // `RadiantPearl.BeforeHandDraw`: `Cards` Luminesce into the hand on turn 1. The
                // cards are all created first, so they take consecutive uids.
                "RADIANT_PEARL" if self.turn == 1 => {
                    let count = self.relic_var(&relic, "Cards").expect("var is in the data");
                    let def = self.luminesce.expect("resolved by `with_relics`");
                    let cards: Vec<_> = (0..count).map(|_| self.new_instance(def, 0)).collect();
                    if !self.over() {
                        for card in cards {
                            self.add_to_hand(card);
                        }
                    }
                }
                "JEWELED_MASK" if self.turn <= 1 => self.jeweled_mask_takes_a_power(),
                // `BlessedAntler.BeforeHandDraw`: `Cards` Dazed into the draw pile on turn 1.
                "BLESSED_ANTLER" if self.turn == 1 => {
                    let count = self.relic_var(&relic, "Cards").expect("var is in the data");
                    self.add_to_draw_at_random(self.dazed, count as usize);
                }
                "TOOLBOX" if self.turn == 1 => {
                    let count = self.relic_var(&relic, "Cards").expect("var is in the data");
                    let pool = self.colorless_pool.to_vec();
                    let rolled = self.roll_distinct(pool, count as usize);
                    // The cards exist even if nothing is picked: they take uids, like the game's
                    // `CreateCard` (`CardFactory.GetDistinctForCombat`).
                    let cards: Vec<_> = rolled
                        .into_iter()
                        .map(|def| self.new_instance(def, 0))
                        .collect();
                    if cards.is_empty() {
                        continue;
                    }
                    let options = cards.iter().map(|c| c.uid).collect();
                    self.offered = cards;
                    return Some((
                        i + 1,
                        Choice {
                            kind: ChoiceKind::ChooseGeneratedCard,
                            options,
                            source: None,
                        },
                    ));
                }
                _ => {}
            }
        }
        None
    }

    /// `JeweledMask.BeforeHandDraw`: one Power of the draw pile goes to the hand, free this turn.
    /// Powers without Innate are preferred when there are any; the pick is
    /// `Rng.CombatCardSelection.NextItem`, which rolls for any non-empty list and nothing for an
    /// empty one.
    fn jeweled_mask_takes_a_power(&mut self) {
        let mut powers: Vec<CardInstance> = self
            .draw
            .cards()
            .iter()
            .filter(|c| self.db.def(c.def).card_type == CardType::Power)
            .copied()
            .collect();
        let not_innate: Vec<CardInstance> = powers
            .iter()
            .filter(|c| !self.has_keyword(c, Keyword::Innate))
            .copied()
            .collect();
        if !not_innate.is_empty() {
            powers = not_innate;
        }
        let Some(pick) = self.rngs.card_selection.next_item_index(powers.len()) else {
            return;
        };
        let card = powers[pick];
        let at = self
            .draw
            .cards()
            .iter()
            .position(|c| c.uid == card.uid)
            .expect("the card came from the draw pile");
        let card = self.draw.remove_at(at).expect("position is in range");
        self.add_cost_mod(card.uid, CostMod::FREE_THIS_TURN);
        self.hand.push_bottom(card);
    }

    /// `Crossbow.AfterSideTurnStart`: one distinct Attack of the character's pool, free this turn,
    /// into the hand. It is rolled even when the fight is already decided, then dropped, like any
    /// generation.
    fn crossbow_gives_an_attack(&mut self) {
        let attacks: Vec<CardIdx> = self
            .generation_pool
            .iter()
            .copied()
            .filter(|def| self.db.def(*def).card_type == CardType::Attack)
            .collect();
        let rolled = self.roll_distinct(attacks, 1);
        if let Some(def) = rolled.first().map(|def| self.new_instance(*def, 0))
            && !self.over()
        {
            self.add_cost_mod(def.uid, CostMod::FREE_THIS_TURN);
            self.add_to_hand(def);
        }
    }

    /// `CardFactory.GetDistinctForCombat` on the `combat_card_generation` stream: shuffles the
    /// pool in place and takes the first `count` (`TakeRandom`, as `Op::GenerateFromPool` does).
    pub(super) fn roll_distinct(&mut self, mut pool: Vec<CardIdx>, count: usize) -> Vec<CardIdx> {
        self.rngs.card_generation.unstable_shuffle(&mut pool);
        pool.truncate(count);
        pool
    }

    /// `Hook.ModifyHandDraw` on the base of 5. Bag of Preparation adds its Cards on turn 1 and
    /// Pendulum adds its Cards on the turn its count wraps to 0.
    pub(super) fn relics_modify_hand_draw(&self, count: usize) -> usize {
        let mut count = count;
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            let cards = self.relic_var(&relic, "Cards").unwrap_or(0) as usize;
            match relic.as_str() {
                "BAG_OF_PREPARATION" if self.turn <= 1 => count += cards,
                "PENDULUM" if self.relics[i].counter == 0 => count += cards,
                "PAELS_BLOOD" | "SNECKO_EYE" | "FIDDLE" => count += cards,
                // `RingOfTheDrake.ModifyHandDraw`: for the first `Turns` turns.
                "RING_OF_THE_DRAKE" => {
                    let turns = self.relic_var(&relic, "Turns").expect("in data");
                    if self.turn as i32 <= turns {
                        count += cards;
                    }
                }
                // `BigMushroom.ModifyHandDraw`: `Cards` fewer on turn 1.
                "BIG_MUSHROOM" if self.turn == 1 => count = count.saturating_sub(cards),
                // `BoomingConch.ModifyHandDraw`: `Cards` more on turn 1 in an Elite room.
                "BOOMING_CONCH" if self.turn <= 1 && self.room == RoomKind::Elite => {
                    count += cards;
                }
                // `PollinousCore.ModifyHandDraw`: once it has counted `Turns` hand draws.
                "POLLINOUS_CORE" => {
                    let turns = self.relic_var(&relic, "Turns").expect("in data");
                    if self.relics[i].counter >= turns {
                        count += cards;
                    }
                }
                // `Pocketwatch.ModifyHandDraw`: after turn 1, `Cards` more when the last turn had at
                // most `CardThreshold` plays.
                "POCKETWATCH" if self.turn > 1 => {
                    let threshold = self.relic_var(&relic, "CardThreshold").expect("in data");
                    let last = self.relic_counters.get("POCKETWATCH_LAST").copied();
                    if last.unwrap_or(0) <= threshold {
                        count += cards;
                    }
                }
                _ => {}
            }
        }
        count
    }

    /// `Hook.AfterModifyingHandDraw`: Pollinous Core starts counting again once it has added its
    /// cards (`PollinousCore.AfterModifyingHandDraw`).
    pub(super) fn relics_after_modifying_hand_draw(&mut self) {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            if relic == "POLLINOUS_CORE" {
                let turns = self.relic_var(&relic, "Turns").expect("in data");
                if self.relics[i].counter >= turns {
                    self.relics[i].counter = 0;
                }
            }
        }
    }

    /// `Hook.AfterPlayerTurnStart` for the relics from index `from` of the held list on. Festive
    /// Popper hurts every living enemy on turn 1 with unpowered damage, so Strength and Vulnerable
    /// change nothing (`FestivePopper.AfterPlayerTurnStart`, `DamageVar(9m, ValueProp.Unpowered)`).
    /// Mercury Hourglass does the same every turn (`MercuryHourglass.AfterPlayerTurnStart`).
    /// Bellows upgrades the whole hand on turn 1 (`Bellows.AfterPlayerTurnStart`). Vexing Puzzlebox
    /// adds one free card of the character's pool on turn 1 (`VexingPuzzlebox`), and Gambling
    /// Chip asks which hand cards to discard and replace (`GamblingChip`). Returns the index to
    /// carry on from with the pick the turn waits for, or `None` when every relic has run.
    pub(super) fn relics_after_player_turn_start(
        &mut self,
        from: usize,
    ) -> Option<(usize, Choice)> {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate().skip(from) {
            match relic.as_str() {
                // `MrStruggles.AfterPlayerTurnStart`: the turn number as unpowered damage to every
                // enemy that can be hit, every turn.
                "MR_STRUGGLES" => self.hurt_living_enemies(self.turn as f64),
                // `ToastyMittens.AfterPlayerTurnStart`: exhaust a hand card (`FromHand`, one
                // pick), then Strength. A resume finds the bit it left when it asked.
                "TOASTY_MITTENS" => {
                    if !self.relic_used.remove("TOASTY_MITTENS_ASKED") && !self.over() {
                        match self.hand.len() {
                            0 => {}
                            // `FromHand` takes the only candidate without asking.
                            1 => {
                                let card = self.hand.remove_at(0).expect("one card");
                                self.exhaust_card(card, false);
                            }
                            _ => {
                                self.relic_used.insert("TOASTY_MITTENS_ASKED");
                                let options = self.hand.cards().iter().map(|c| c.uid).collect();
                                return Some((
                                    i,
                                    Choice {
                                        kind: ChoiceKind::ExhaustFromHand,
                                        options,
                                        source: None,
                                    },
                                ));
                            }
                        }
                    }
                    let strength = self.relic_var(&relic, "StrengthPower").expect("in data");
                    self.apply_power_to(Slot::Player, id::STRENGTH, strength, Some(Slot::Player));
                }
                // `ChoicesParadox.AfterPlayerTurnStart`: `Cards` distinct cards of the pool, each
                // Retained, and the player takes one into the hand (`FromSimpleGrid`).
                "CHOICES_PARADOX" if self.turn == 1 => {
                    let count = self.relic_var(&relic, "Cards").expect("var is in the data");
                    let pool = self.generation_pool.to_vec();
                    let rolled = self.roll_distinct(pool, count as usize);
                    let cards: Vec<_> = rolled
                        .into_iter()
                        .map(|def| self.new_instance(def, 0))
                        .collect();
                    for card in &cards {
                        self.added_keywords
                            .entry(card.uid)
                            .or_default()
                            .push(Keyword::Retain);
                    }
                    if cards.is_empty() || self.over() {
                        continue;
                    }
                    let options = cards.iter().map(|c| c.uid).collect();
                    self.offered = cards;
                    return Some((
                        i + 1,
                        Choice {
                            kind: ChoiceKind::ChooseGeneratedCard,
                            options,
                            source: None,
                        },
                    ));
                }
                "FESTIVE_POPPER" if self.turn == 1 => self.relic_hurts_all_enemies(&relic),
                "MERCURY_HOURGLASS" => self.relic_hurts_all_enemies(&relic),
                // `RoyalPoison.AfterPlayerTurnStart`: unblockable, unpowered damage to its owner
                // with no dealer, on turn 1.
                "ROYAL_POISON" if self.turn <= 1 => {
                    let damage = self.relic_var(&relic, "Damage").expect("in data");
                    self.deal_damage(
                        None,
                        Slot::Player,
                        f64::from(damage),
                        ValueProp::UNBLOCKABLE | ValueProp::UNPOWERED,
                        None,
                    );
                }
                // `BoneTea.AfterPlayerTurnStart`: upgrades the first hand, for its first `Combats`
                // fights.
                "BONE_TEA" if self.turn <= 1 && !self.relics[i].used_up => {
                    let uids: Vec<u32> = self.hand.cards().iter().map(|c| c.uid).collect();
                    for uid in uids {
                        self.upgrade_card(uid);
                    }
                    self.spend_relic_combat(i, &relic);
                }
                "BELLOWS" if self.turn <= 1 => {
                    let uids: Vec<u32> = self.hand.cards().iter().map(|c| c.uid).collect();
                    for uid in uids {
                        self.upgrade_card(uid);
                    }
                }
                "VEXING_PUZZLEBOX" if self.turn == 1 => {
                    // Rolled even if the fight is over, then dropped, like any generation.
                    let pool = self.generation_pool.to_vec();
                    let rolled = self.roll_distinct(pool, 1);
                    if let Some(def) = rolled.first().map(|def| self.new_instance(*def, 0))
                        && !self.over()
                    {
                        self.add_cost_mod(def.uid, CostMod::FREE_THIS_TURN);
                        self.add_to_hand(def);
                    }
                }
                // `FromHand` returns at once for an empty hand or a decided fight.
                "GAMBLING_CHIP" if self.turn <= 1 && !self.hand.is_empty() && !self.over() => {
                    let options = self.hand.cards().iter().map(|c| c.uid).collect();
                    return Some((
                        i + 1,
                        Choice {
                            kind: ChoiceKind::DiscardAndDrawFromHand,
                            options,
                            source: None,
                        },
                    ));
                }
                _ => {}
            }
        }
        None
    }

    /// Hurts every living enemy with `damage` as unpowered damage dealt by the player.
    fn hurt_living_enemies(&mut self, damage: f64) {
        for i in self.enemy_order.clone() {
            if !self.enemies[i].is_dead() {
                self.deal_damage(
                    Some(Slot::Player),
                    Slot::Enemy(i),
                    damage,
                    ValueProp::UNPOWERED,
                    None,
                );
            }
        }
    }

    /// Hurts every living enemy with the relic's `Damage` var as unpowered damage dealt by the
    /// player, so Strength and Vulnerable change nothing.
    fn relic_hurts_all_enemies(&mut self, relic: &str) {
        let damage = self.relic_var(relic, "Damage").expect("var is in the data");
        for i in self.enemy_order.clone() {
            self.deal_damage(
                Some(Slot::Player),
                Slot::Enemy(i),
                f64::from(damage),
                ValueProp::UNPOWERED,
                None,
            );
        }
    }

    /// `Hook.AfterPlayerTurnStartLate`. Blood Vial heals its Heal on turn 1
    /// (`BloodVial.AfterPlayerTurnStartLate`).
    pub(super) fn relics_after_player_turn_start_late(&mut self) {
        for relic in self.held_relic_ids() {
            if (relic == "BLOOD_VIAL" || relic == "FAKE_BLOOD_VIAL") && self.turn <= 1 {
                let heal = self.relic_var(&relic, "Heal").expect("var is in the data");
                self.heal_player(heal as u32);
            }
        }
    }

    /// `Hook.AfterSideTurnStart` for the player's side. Lantern gives energy on turn 1; Happy
    /// Flower every Turns-th turn; Bread takes some on turn 1; Brimstone gives Strength to the
    /// player and to every living enemy each turn (`Lantern`, `HappyFlower`, `Bread`,
    /// `Brimstone`).
    pub(super) fn relics_after_side_turn_start(&mut self) {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            match relic.as_str() {
                // `PaelsLegion.AfterSideTurnStart`: the cooldown ticks down once a turn.
                "PAELS_LEGION" => {
                    let left = self
                        .relic_counters
                        .entry("PAELS_LEGION_COOLDOWN")
                        .or_insert(0);
                    *left = (*left - 1).max(0);
                }
                "VERY_HOT_COCOA" if self.turn <= 1 => {
                    self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                // `DiamondDiadem.AfterSideTurnStart`: unpowered Block, then one Blur, which this
                // turn's Blur tick (an earlier hook) has already passed.
                "DIAMOND_DIADEM" if self.turn <= 1 => {
                    let block = self.relic_var(&relic, "Block").expect("var is in the data");
                    self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                    self.apply_power_to(Slot::Player, id::BLUR, 1, Some(Slot::Player));
                }
                // `SealOfGold.AfterSideTurnStart`: pays `Gold` for `Energy`, each turn it can.
                "SEAL_OF_GOLD" => {
                    let cost = self.relic_var(&relic, "Gold").expect("var is in the data") as u32;
                    if self.gold >= cost {
                        self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                        self.gold -= cost;
                    }
                }
                // `BoomingConch.AfterSideTurnStart`: the Energy half, same room and turn test.
                "BOOMING_CONCH" if self.turn <= 1 && self.room == RoomKind::Elite => {
                    self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                // `Sai.AfterSideTurnStart`: unpowered Block every turn.
                "SAI" => {
                    let block = self.relic_var(&relic, "Block").expect("var is in the data");
                    self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                }
                // `PaelsTears.AfterSideTurnStart`: Energy when the last turn ended with some left.
                "PAELS_TEARS" if self.relic_used.contains("PAELS_TEARS") => {
                    self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                "CROSSBOW" => self.crossbow_gives_an_attack(),
                "LANTERN" if self.turn <= 1 => {
                    self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                "HAPPY_FLOWER" | "FAKE_HAPPY_FLOWER" => {
                    let turns = self.relic_var(&relic, "Turns").expect("var is in the data");
                    self.relics[i].counter = (self.relics[i].counter + 1) % turns;
                    if self.relics[i].counter == 0 {
                        self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                    }
                }
                // `Candelabra` and `Chandelier` give their Energy on one turn of the owner's.
                "AKABEKO" if self.turn <= 1 => {
                    let vigor = self.relic_var(&relic, "VigorPower").expect("in data");
                    self.apply_power_to(Slot::Player, id::VIGOR, vigor, Some(Slot::Player));
                }
                "CANDELABRA" if self.turn == 2 => {
                    self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                "CHANDELIER" if self.turn == 3 => {
                    self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                }
                // `LetterOpener.AfterSideTurnStart`: not on turn 1, where the count is 0 anyway.
                "LETTER_OPENER" if self.turn != 1 => {
                    self.relic_counters.insert("LETTER_OPENER", 0);
                }
                "BREAD" if self.turn == 1 => {
                    let lose = self.relic_var(&relic, "LoseEnergy").expect("in data") as u32;
                    self.energy = self.energy.saturating_sub(lose);
                }
                "BRIMSTONE" => {
                    let mine = self.relic_var(&relic, "SelfStrength").expect("in data");
                    let theirs = self.relic_var(&relic, "EnemyStrength").expect("in data");
                    self.apply_power_to(Slot::Player, id::STRENGTH, mine, Some(Slot::Player));
                    for e in self.enemy_order.clone() {
                        if !self.enemies[e].is_dead() {
                            self.apply_power_to(Slot::Enemy(e), id::STRENGTH, theirs, None);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// `Hook.AfterCardEnteredCombat` for the relics. Ghost Seed makes a card that joins the fight
    /// Ethereal when it is a Basic Strike or Defend (`GhostSeed.AfterCardEnteredCombat`).
    pub(super) fn relics_after_card_entered_combat(&mut self, card: &CardInstance) {
        if self.holds_relic("GHOST_SEED") {
            self.ghost_seed_touches(card);
        }
    }

    /// `GhostSeed.CanAffect` and `CardCmd.ApplyKeyword`: a Basic card with the Strike or Defend tag
    /// that is not Ethereal by itself gains Ethereal.
    fn ghost_seed_touches(&mut self, card: &CardInstance) {
        let def = self.db.def(card.def);
        let affected = def.rarity == Rarity::Basic
            && (def.tags.contains(&CardTag::Strike) || def.tags.contains(&CardTag::Defend))
            && !self.has_keyword(card, Keyword::Ethereal);
        if affected {
            self.added_keywords
                .entry(card.uid)
                .or_default()
                .push(Keyword::Ethereal);
        }
    }

    /// `Hook.AfterBlockCleared` for the player's relics, after the powers' (`after_block_cleared`).
    /// Horn Cleat gives its Block on turn 2 and Captain's Wheel on turn 3, as unpowered block
    /// that nothing clears before the enemies act (`HornCleat.AfterBlockCleared`,
    /// `CaptainsWheel.AfterBlockCleared`, `BlockVar(_, ValueProp.Unpowered)`).
    pub(super) fn relics_after_block_cleared(&mut self) {
        for relic in self.held_relic_ids() {
            // `SparklingRouge.AfterBlockCleared`: Strength, then Dexterity, on turn 3.
            if relic == "SPARKLING_ROUGE" && self.turn == 3 {
                let strength = self.relic_var(&relic, "StrengthPower").expect("in data");
                let dexterity = self.relic_var(&relic, "DexterityPower").expect("in data");
                self.apply_power_to(Slot::Player, id::STRENGTH, strength, Some(Slot::Player));
                self.apply_power_to(Slot::Player, id::DEXTERITY, dexterity, Some(Slot::Player));
                continue;
            }
            let on_turn = match relic.as_str() {
                "HORN_CLEAT" => 2,
                "CAPTAINS_WHEEL" => 3,
                _ => continue,
            };
            if self.turn == on_turn {
                let block = self.relic_var(&relic, "Block").expect("var is in the data");
                self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
            }
        }
    }

    /// `Hook.BeforeSideTurnEndVeryEarly` for the player's relics (`Hook.BeforeSideTurnEnd`,
    /// `Hook.cs:1244`: the very early pass runs over every listener before the early one). Orichalcum
    /// arms itself when its owner has no block, before Plating can give any
    /// (`Orichalcum.BeforeSideTurnEndVeryEarly`).
    pub(super) fn relics_before_side_turn_end_very_early(&mut self) {
        // Each of the pair arms itself (`FakeOrichalcum.BeforeSideTurnEndVeryEarly`).
        for relic in ["ORICHALCUM", "FAKE_ORICHALCUM"] {
            if self.holds_relic(relic) && self.player.block == 0 {
                self.relic_used.insert(relic);
            }
        }
    }

    /// Whether Pael's Eye acts at this turn's end: it is unused this fight and no card was played by
    /// hand this turn (`PaelsEye.ShouldTakeExtraTurn`). Turn 1 with Whispering Earring counts as
    /// played, because Vakuu plays it (`PaelsEye.AnyCardsPlayedThisTurn`).
    fn paels_eye_wants_turn(&self) -> bool {
        self.holds_relic("PAELS_EYE")
            && !self.relic_used.contains("PAELS_EYE")
            && !(self.turn == 1 && self.holds_relic("WHISPERING_EARRING"))
            && !self.happened_this_turn(HistoryKind::ManualPlayFinished)
    }

    /// `Hook.BeforeSideTurnEndEarly` for the player's relics, after the powers': Pael's Eye
    /// exhausts the whole hand when it is about to give an extra turn
    /// (`PaelsEye.BeforeSideTurnEndEarly`).
    pub(super) fn relics_before_side_turn_end_early(&mut self) {
        if self.paels_eye_wants_turn() {
            for card in self.hand.take_all() {
                self.exhaust_card(card, false);
            }
        }
    }

    /// `Hook.ShouldTakeExtraTurn`: Pael's Eye (`PaelsEye.ShouldTakeExtraTurn`).
    pub(super) fn relics_should_take_extra_turn(&self) -> bool {
        self.paels_eye_wants_turn()
    }

    /// `Hook.AfterTakingExtraTurn`: Pael's Eye is used up for the fight
    /// (`PaelsEye.AfterTakingExtraTurn`).
    pub(super) fn relics_after_taking_extra_turn(&mut self) {
        if self.holds_relic("PAELS_EYE") {
            self.relic_used.insert("PAELS_EYE");
        }
    }

    /// `Hook.BeforeSideTurnEnd` for the player's relics, which run before the cards'
    /// (`CombatState.IterateHookListeners`: powers, relics, then the card piles), in the order
    /// obtained:
    /// - Stone Calendar hurts every enemy that can be hit on turn `DamageTurn` with unpowered
    ///   damage (`StoneCalendar.BeforeSideTurnEnd`).
    /// - Orichalcum gives its Block if it armed itself (`Orichalcum.BeforeSideTurnEnd`).
    /// - Cloak Clasp gives `(int)(cards in hand * Block)` unpowered block when the hand is not
    ///   empty (`CloakClasp.BeforeSideTurnEnd`).
    /// - Screaming Flagon hurts every enemy that can be hit with unpowered damage when the hand is
    ///   empty (`ScreamingFlagon.BeforeSideTurnEnd`).
    pub(super) fn relics_before_side_turn_end(&mut self) {
        for relic in self.held_relic_ids() {
            match relic.as_str() {
                "STONE_CALENDAR" => {
                    let turn = self
                        .relic_var(&relic, "DamageTurn")
                        .expect("var is in the data");
                    if self.turn as i32 == turn {
                        self.relic_hurts_all_enemies(&relic);
                    }
                }
                "ORICHALCUM" | "FAKE_ORICHALCUM" if self.relic_used.remove(relic.as_str()) => {
                    let block = self.relic_var(&relic, "Block").expect("var is in the data");
                    self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                }
                "CLOAK_CLASP" if !self.hand.is_empty() => {
                    let per_card = self.relic_var(&relic, "Block").expect("var is in the data");
                    let block = self.hand.len() as i32 * per_card;
                    self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                }
                "SCREAMING_FLAGON" if self.hand.is_empty() => {
                    self.relic_hurts_all_enemies(&relic);
                }
                // `RippleBasin.BeforeSideTurnEnd`: no Attack play finished this turn.
                // `PaelsTears.BeforeSideTurnEnd`: remembers whether energy is left over.
                "PAELS_TEARS" => {
                    if self.energy > 0 {
                        self.relic_used.insert("PAELS_TEARS");
                    } else {
                        self.relic_used.remove("PAELS_TEARS");
                    }
                }
                "RIPPLE_BASIN" if self.attack_plays_this_turn() == 0 => {
                    let block = self.relic_var(&relic, "Block").expect("var is in the data");
                    self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                }
                _ => {}
            }
        }
    }

    /// `Hook.AfterSideTurnEnd` for the player's relics, after the hand is flushed and the powers'
    /// hooks ran. Parrying Shield hurts one random enemy that can be hit with its Damage as
    /// unpowered damage when its owner has at least `Block` block (`ParryingShield.AfterSideTurnEnd`;
    /// the pick is `Rng.CombatTargets.NextItem`, the sim's `targets` stream, and rolls nothing when
    /// no enemy is left).
    pub(super) fn relics_after_side_turn_end(&mut self) {
        for relic in self.held_relic_ids() {
            match relic.as_str() {
                "PARRYING_SHIELD" => self.parrying_shield_strikes(&relic),
                // `Kusarigama.AfterSideTurnEnd`: the count of the turn is dropped.
                "KUSARIGAMA" => {
                    self.relic_counters.insert("KUSARIGAMA", 0);
                }
                // `JossPaper.AfterSideTurnEnd`: the Ethereal exhausts of the turn count now, after
                // the flush, so what they draw stays for the next turn.
                "JOSS_PAPER" => {
                    let at = self
                        .relics
                        .iter()
                        .position(|r| r.id == relic)
                        .expect("a held relic");
                    let held_back = self.relic_counters.insert("JOSS_ETHEREAL", 0).unwrap_or(0);
                    self.relics[at].counter += held_back;
                    self.joss_paper_draws(at, &relic);
                }
                // `ArtOfWar.AfterSideTurnEnd`: this turn's Attack flag becomes last turn's.
                "ART_OF_WAR" => {
                    if self.relic_used.remove("ART_OF_WAR_THIS") {
                        self.relic_used.insert("ART_OF_WAR_LAST");
                    } else {
                        self.relic_used.remove("ART_OF_WAR_LAST");
                    }
                }
                _ => {}
            }
        }
    }

    /// `ParryingShield.AfterSideTurnEnd`: see [`Combat::relics_after_side_turn_end`].
    fn parrying_shield_strikes(&mut self, relic: &str) {
        let needed = self.relic_var(relic, "Block").expect("var is in the data");
        if (self.player.block as i32) < needed {
            return;
        }
        self.hurt_random_enemy(relic);
    }

    /// Hurts one random enemy that can be hit with the relic's `Damage` as unpowered damage dealt by
    /// the player. The pick is `Rng.CombatTargets.NextItem`, the sim's `targets` stream, and rolls
    /// nothing when no enemy is left.
    fn hurt_random_enemy(&mut self, relic: &str) {
        let living: Vec<usize> = self
            .enemy_order
            .clone()
            .into_iter()
            .filter(|i| !self.enemies[*i].is_dead())
            .collect();
        if let Some(pick) = self.rngs.targets.next_item_index(living.len()) {
            let damage = self.relic_var(relic, "Damage").expect("var is in the data");
            self.deal_damage(
                Some(Slot::Player),
                Slot::Enemy(living[pick]),
                f64::from(damage),
                ValueProp::UNPOWERED,
                None,
            );
        }
    }

    /// What `Hook.ShouldClearBlock` and `Hook.AfterPreventingBlockClear` do to the player's block
    /// at the start of its turn, once no power has kept it (Barricade and Blur come first in the
    /// listener order, so with one of them the relic is never asked). Sturdy Clamp keeps the block
    /// and then removes what is above `STURDY_CLAMP_MAX_RETAINED_BLOCK`
    /// (`SturdyClamp.ShouldClearBlock`, `SturdyClamp.AfterPreventingBlockClear`); any other block
    /// is cleared.
    pub(super) fn clear_player_block_at_turn_start(&mut self) {
        if !self.should_clear_block(Slot::Player) {
            return;
        }
        if self.holds_relic("STURDY_CLAMP") {
            // The class hard-codes the cap (`_maxRetainedBlock = 10`), it is not a var.
            self.player.block = self.player.block.min(STURDY_CLAMP_MAX_RETAINED_BLOCK);
        } else {
            self.player.block = 0;
        }
    }

    /// `Hook.ShouldDraw` for the relics. Fiddle refuses every draw but the hand draw while it is
    /// the player's side's turn (`Fiddle.ShouldDraw`); `AfterPreventingDraw` only flashes it.
    pub(super) fn relics_should_draw(&self, from_hand_draw: bool) -> bool {
        from_hand_draw || self.side != Side::Player || !self.holds_relic("FIDDLE")
    }

    /// `Hook.ShouldFlush`: every listener must agree that the hand is discarded at the end of the
    /// turn. Ringing Triangle keeps it while the owner's turn number is 1
    /// (`RingingTriangle.ShouldFlush`).
    pub(super) fn relics_should_flush(&self) -> bool {
        // `RunicPyramid.ShouldFlush` refuses for its owner, for good.
        !(self.holds_relic("RINGING_TRIANGLE") && self.turn <= 1)
            && !self.holds_relic("RUNIC_PYRAMID")
    }

    /// Whether the player holds a relic, for the modifiers that other classes read off it.
    pub(super) fn holds_relic(&self, relic: &str) -> bool {
        self.relic_db.is_some() && self.relics.iter().any(|r| r.id == relic)
    }

    /// Heals the player and tells the relics that listen to HP changes
    /// (`CreatureCmd.Heal`, `CreatureCmd.cs:808`: `AfterCurrentHpChanged` when the amount is above
    /// 0). Returns the HP restored.
    pub(super) fn heal_player(&mut self, amount: u32) -> u32 {
        let healed = self.player.heal(amount);
        if amount > 0 {
            self.relics_after_current_hp_changed();
        }
        healed
    }

    /// The card with this uid, wherever it is. A damage source is on the play pile while its attack
    /// lands, but a card moved by its own effect is found in any pile.
    fn card_by_uid(&self, uid: u32) -> Option<crate::card::CardInstance> {
        [
            &self.play,
            &self.hand,
            &self.draw,
            &self.discard,
            &self.exhaust,
        ]
        .into_iter()
        .flat_map(|pile| pile.cards().iter())
        .find(|c| c.uid == uid)
        .copied()
    }

    /// Whether the card with this uid is a Strike (`CardModel.Tags`).
    fn card_is_strike(&self, uid: u32) -> bool {
        self.card_by_uid(uid)
            .is_some_and(|c| self.db.def(c.def).tags.contains(&CardTag::Strike))
    }

    /// What relics add to a hit in the additive pass of `Hook.ModifyDamage`. Strike Dummy adds its
    /// ExtraDamage to a powered attack whose card has the Strike tag
    /// (`StrikeDummy.ModifyDamageAdditive`); the dealer test of the class holds for every card of a
    /// one-player fight. Miniature Cannon adds its ExtraDamage to a powered attack whose card is
    /// upgraded (`MiniatureCannon.ModifyDamageAdditive`, `cardSource.IsUpgraded`). Mystic Lighter adds
    /// its Damage to a powered attack whose card holds any enchantment.
    pub(super) fn relics_damage_bonus(&self, props: ValueProp, card_source: Option<u32>) -> f64 {
        let mut bonus = 0.0;
        for relic in self.held_relic_ids() {
            let is_strike = card_source.is_some_and(|uid| self.card_is_strike(uid));
            let upgraded = card_source
                .and_then(|uid| self.card_by_uid(uid))
                .is_some_and(|c| c.upgrade > 0);
            let applies = match relic.as_str() {
                "STRIKE_DUMMY" | "FAKE_STRIKE_DUMMY" => props.is_powered() && is_strike,
                "MINIATURE_CANNON" => props.is_powered() && upgraded,
                // `MysticLighter.ModifyDamageAdditive`: any enchantment counts, even a spent one.
                "MYSTIC_LIGHTER" => {
                    props.is_powered() && card_source.is_some_and(|uid| self.is_enchanted(uid))
                }
                _ => false,
            };
            if applies {
                // Mystic Lighter's number is a `Damage` var, the others' an `ExtraDamage` one.
                let var = if relic == "MYSTIC_LIGHTER" {
                    "Damage"
                } else {
                    "ExtraDamage"
                };
                bonus += f64::from(self.relic_var(&relic, var).expect("in data"));
            }
        }
        bonus
    }

    /// `Hook.AfterCardExhausted`, after the powers and before the cards. Charon's Ashes hurts every
    /// living enemy with unpowered damage (`CharonsAshes.AfterCardExhausted`,
    /// `DamageVar(3m, ValueProp.Unpowered)`). Burning Sticks copies the first Skill exhausted in a
    /// fight into the hand (`BurningSticks.AfterCardExhausted`: `CreateClone` then
    /// `AddGeneratedCardToCombat`, which does nothing once the fight is decided). Joss Paper counts
    /// the exhausts; an Ethereal one is held back until the turn ends (`JossPaper.AfterCardExhausted`).
    pub(super) fn relics_after_card_exhausted(
        &mut self,
        card: &CardInstance,
        caused_by_ethereal: bool,
    ) {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            match relic.as_str() {
                "CHARONS_ASHES" => {
                    let damage = self
                        .relic_var(&relic, "Damage")
                        .expect("var is in the data");
                    for e in self.enemy_order.clone() {
                        self.deal_damage(
                            Some(Slot::Player),
                            Slot::Enemy(e),
                            f64::from(damage),
                            ValueProp::UNPOWERED,
                            None,
                        );
                    }
                }
                "BURNING_STICKS"
                    if !self.relic_used.contains("BURNING_STICKS")
                        && self.db.def(card.def).card_type == CardType::Skill =>
                {
                    self.relic_used.insert("BURNING_STICKS");
                    let copy = self.clone_card(card);
                    if !self.over() {
                        self.add_to_hand(copy);
                    }
                }
                // `ForgottenSoul.AfterCardExhausted`: unpowered damage to a random enemy that can be
                // hit, picked on `CombatTargets` (nothing rolled when none is left).
                "FORGOTTEN_SOUL" => self.hurt_random_enemy(&relic),
                "JOSS_PAPER" if caused_by_ethereal => {
                    self.bump_fight_counter("JOSS_ETHEREAL");
                }
                "JOSS_PAPER" => {
                    self.relics[i].counter += 1;
                    self.joss_paper_draws(i, &relic);
                }
                _ => {}
            }
        }
    }

    /// `JossPaper.DrawIfThresholdMet`: once the count reaches `ExhaustAmount`, draws one card for
    /// every full `ExhaustAmount` and keeps the rest. The class draws that many, not its `Cards` var.
    fn joss_paper_draws(&mut self, at: usize, relic: &str) {
        let amount = self
            .relic_var(relic, "ExhaustAmount")
            .expect("var is in the data");
        let count = self.relics[at].counter;
        if count >= amount {
            self.draw((count / amount) as usize);
            self.relics[at].counter = count % amount;
        }
    }

    /// `Hook.AfterCurrentHpChanged` for the player, while the fight is on (Red Skull's check
    /// reads `CombatManager.IsInProgress`, `RedSkull.AfterCurrentHpChanged`).
    pub(super) fn relics_after_current_hp_changed(&mut self) {
        if self.over() {
            return;
        }
        for relic in self.held_relic_ids() {
            if relic == "RED_SKULL" {
                self.red_skull_update(&relic);
            }
        }
    }

    /// Red Skull's `ModifyStrengthIfNecessary`: Strength is on while HP is at or below its
    /// HpThreshold percent of max HP, and off above it. The Strength comes and goes as a power
    /// application by the owner, so Ruined Helmet sees each one.
    fn red_skull_update(&mut self, relic: &str) {
        let threshold = self
            .relic_var(relic, "HpThreshold")
            .expect("var is in the data");
        let strength = self
            .relic_var(relic, "StrengthPower")
            .expect("var is in the data");
        let above = f64::from(self.player.hp)
            > f64::from(self.player.max_hp) * f64::from(threshold) / 100.0;
        let applied = self.relic_used.contains("RED_SKULL");
        if above && applied {
            self.relic_used.remove("RED_SKULL");
            self.apply_power_to(Slot::Player, id::STRENGTH, -strength, Some(Slot::Player));
        } else if !above && !applied {
            self.relic_used.insert("RED_SKULL");
            self.apply_power_to(Slot::Player, id::STRENGTH, strength, Some(Slot::Player));
        }
    }

    /// `Hook.AfterDamageReceived` for the player's relics, called for every hit unless it killed its
    /// target and only while the fight is on, for HP actually lost (`UnblockedDamage > 0`).
    /// Self-Forming Clay stacks Block Next Turn; Demon Tongue heals the first loss of each of its
    /// owner's own turns; Centennial Puzzle draws on the first loss of the fight; Beating Remnant
    /// adds the loss to what it has capped this turn (`BeatingRemnant.AfterDamageReceived`); Lava
    /// Lamp notes a loss that is not Unblockable (`LavaLamp.AfterDamageReceived`).
    pub(super) fn relics_after_damage_received(
        &mut self,
        target: Slot,
        result: DamageResult,
        props: ValueProp,
    ) {
        if target != Slot::Player || result.hp_lost == 0 || self.over() {
            return;
        }
        for relic in self.held_relic_ids() {
            match relic.as_str() {
                "SELF_FORMING_CLAY" => {
                    let block = self.relic_var(&relic, "BlockNextTurn").expect("in data");
                    self.apply_power_to(
                        Slot::Player,
                        id::SELF_FORMING_CLAY,
                        block,
                        Some(Slot::Player),
                    );
                }
                "BEATING_REMNANT" => {
                    *self.relic_counters.entry("BEATING_REMNANT").or_insert(0) +=
                        result.hp_lost as i32;
                }
                "LAVA_LAMP" if !props.contains(ValueProp::UNBLOCKABLE) => {
                    if let Some(lamp) = self.relics.iter_mut().find(|r| r.id == relic) {
                        lamp.flag = true;
                    }
                }
                "DEMON_TONGUE"
                    if self.side == Side::Player && !self.relic_used.contains("DEMON_TONGUE") =>
                {
                    self.relic_used.insert("DEMON_TONGUE");
                    self.heal_player(result.hp_lost);
                }
                "CENTENNIAL_PUZZLE" if !self.relic_used.contains("CENTENNIAL_PUZZLE") => {
                    self.relic_used.insert("CENTENNIAL_PUZZLE");
                    for _ in 0..self.relic_var(&relic, "Cards").expect("var is in the data") {
                        self.draw(1);
                    }
                }
                _ => {}
            }
        }
    }

    /// `Hook.BeforePowerAmountChanged` for the relics. Unsettling Lamp locks on to the first card
    /// that gives an enemy a debuff while the player is the applier: not already done, a card source,
    /// the target on the other side, a visible power, a debuff for this amount, and no Artifact on
    /// the target (`UnsettlingLamp.BeforePowerAmountChanged`). Only Ambergris is hidden, and it
    /// is never a debuff on an enemy, so visibility needs no check. The power it locks on to is
    /// remembered when it is a temporary one, so the Strength that power applies is not doubled
    /// twice.
    pub(super) fn relics_before_power_amount_changed(
        &mut self,
        target: Slot,
        power: &str,
        amount: i32,
        applier: Option<Slot>,
        card_source: Option<u32>,
    ) {
        if !self.holds_relic("UNSETTLING_LAMP")
            || self.relic_counters.contains_key("UNSETTLING_LAMP_CARD")
            || self.relic_used.contains("UNSETTLING_LAMP_DONE")
        {
            return;
        }
        let Some(card) = card_source else {
            return;
        };
        if applier != Some(Slot::Player)
            || target == Slot::Player
            || !self.is_debuff_amount(power, amount)
            || self.creature(target).power(id::ARTIFACT) > 0
        {
            return;
        }
        self.relic_counters
            .insert("UNSETTLING_LAMP_CARD", card as i32);
        if TEMPORARY_STATS.iter().any(|(p, _, _)| *p == power) {
            self.relic_used.insert("UNSETTLING_LAMP_TEMP");
        }
    }

    /// `Hook.ModifyPowerAmountGiven`, the multiplicative pass: Unsettling Lamp doubles every debuff
    /// the card it locked on to gives, until that card has been played out
    /// (`UnsettlingLamp.ModifyPowerAmountGivenMultiplicative`). The Strength a doubled temporary
    /// power applies is skipped, or it would be doubled again.
    pub(super) fn relics_modify_power_amount_given(
        &self,
        power: &str,
        amount: i32,
        card_source: Option<u32>,
    ) -> i32 {
        let locked = self.relic_counters.get("UNSETTLING_LAMP_CARD").copied();
        let on_the_locked_card = card_source.is_some() && locked == card_source.map(|c| c as i32);
        if !self.holds_relic("UNSETTLING_LAMP")
            || !on_the_locked_card
            || self.relic_used.contains("UNSETTLING_LAMP_DONE")
            || (power == id::STRENGTH && self.relic_used.contains("UNSETTLING_LAMP_TEMP"))
            || !self.is_debuff_amount(power, amount)
        {
            return amount;
        }
        amount * 2
    }

    /// `Hook.TryModifyPowerAmountReceived`: Ruined Helmet doubles the first Strength above 0 its
    /// owner receives in a fight (`RuinedHelmet`); `AfterModifyingPowerAmountReceived` marks it
    /// used, which happens exactly when it modified an amount.
    pub(super) fn relics_modify_power_amount_received(
        &mut self,
        target: Slot,
        power: &str,
        amount: i32,
    ) -> i32 {
        let eligible = target == Slot::Player
            && power == id::STRENGTH
            && amount > 0
            && !self.relic_used.contains("RUINED_HELMET");
        if eligible && self.holds_relic("RUINED_HELMET") {
            self.relic_used.insert("RUINED_HELMET");
            return amount * 2;
        }
        amount
    }

    /// `Hook.AfterShuffle`, after the discard pile went into the draw pile and only while the
    /// fight is on (`CardPileCmd.Shuffle`, `CardPileCmd.cs:1129-1132`; the fight's opening shuffle
    /// is `CardPile.cs:79`, a different path with no such hook). The Abacus gives its Block as
    /// unpowered block (`TheAbacus.AfterShuffle`).
    pub(super) fn relics_after_shuffle(&mut self) {
        if self.over() {
            return;
        }
        for relic in self.held_relic_ids() {
            if relic == "THE_ABACUS" {
                let block = self.relic_var(&relic, "Block").expect("var is in the data");
                self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
            } else if relic == "BIIIG_HUG" {
                // `BiiigHug.AfterShuffle`: one Soot at a random place of the draw pile.
                self.add_to_draw_at_random(self.soot, 1);
            }
        }
    }

    /// `Hook.ModifyXValue` (`CardModel.cs:1123`): the X an X-cost card is played with, which is
    /// what its effects read. Chemical X adds its Increase (`ChemicalX.ModifyXValue`). The energy
    /// spent and `Combat::last_x` (`CapturedXValue`) stay the raw X.
    pub(super) fn relics_modify_x_value(&self, x: u32) -> u32 {
        let mut x = x;
        for relic in self.held_relic_ids() {
            if relic == "CHEMICAL_X" {
                x += self.relic_var(&relic, "Increase").expect("in data") as u32;
            }
        }
        x
    }

    /// Vambrace's multiplier in `Hook.ModifyBlockMultiplicative`: 2 for block from a card or a
    /// monster move (`Move`) while no other card has been the one it doubles and no card's block
    /// has been doubled and played out this fight, else 1 (`Vambrace.ModifyBlockMultiplicative`).
    /// It doubles every gain of the card it first doubled, so a card that gains block twice has
    /// both doubled.
    pub(super) fn vambrace_multiplier(&self, props: ValueProp, source: Option<BlockSource>) -> f64 {
        if !self.holds_relic("VAMBRACE") || !props.contains(ValueProp::MOVE) {
            return 1.0;
        }
        let Some(source) = source else {
            return 1.0;
        };
        let other_card = self
            .relic_counters
            .get("VAMBRACE_CARD")
            .is_some_and(|uid| *uid != source.card_uid as i32);
        if other_card || self.relic_used.contains("VAMBRACE") {
            return 1.0;
        }
        2.0
    }

    /// Pael's Legion's multiplier in `Hook.ModifyBlockMultiplicative`: 2 for block from a card or a
    /// monster move while its cooldown is over, else 1 (`PaelsLegion.ModifyBlockMultiplicative`).
    pub(super) fn paels_legion_multiplier(
        &self,
        props: ValueProp,
        source: Option<BlockSource>,
    ) -> f64 {
        if !self.holds_relic("PAELS_LEGION") || !props.contains(ValueProp::MOVE) || source.is_none()
        {
            return 1.0;
        }
        let cooldown = self.relic_counters.get("PAELS_LEGION_COOLDOWN").copied();
        if cooldown.unwrap_or(0) > 0 { 1.0 } else { 2.0 }
    }

    /// `PaelsLegion.AfterModifyingBlockAmount`: the first card whose block it doubled is the one it
    /// waits for (`AffectedCardPlay`; the sim follows the card, the game its play).
    pub(super) fn paels_legion_triggered_by(&mut self, card_uid: u32) {
        self.relic_counters
            .entry("PAELS_LEGION_CARD")
            .or_insert(card_uid as i32);
    }

    /// `Vambrace.AfterModifyingBlockAmount`: the card whose block it doubled is the one it follows.
    pub(super) fn vambrace_triggered_by(&mut self, card_uid: u32) {
        self.relic_counters.insert("VAMBRACE_CARD", card_uid as i32);
    }

    /// Adds one to a per-fight count and returns it.
    fn bump_fight_counter(&mut self, key: &'static str) -> i32 {
        let count = self.relic_counters.entry(key).or_insert(0);
        *count += 1;
        *count
    }

    /// `Hook.BeforeCardPlayed` for the relics, after the card is in the play pile and before its
    /// effects. Intimidating Helmet gives its Block (unpowered) when the card's energy value is at
    /// least its Energy (`IntimidatingHelmet.BeforeCardPlayed`); a replayed card pays it on every
    /// pass.
    pub(super) fn relics_before_card_played(&mut self, card: &CardInstance, energy_value: u32) {
        let kind = self.db.def(card.def).card_type;
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            match relic.as_str() {
                "INTIMIDATING_HELMET" => {
                    let needed = self
                        .relic_var(&relic, "Energy")
                        .expect("var is in the data");
                    if energy_value as i32 >= needed {
                        let block = self.relic_var(&relic, "Block").expect("var is in the data");
                        self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                    }
                }
                // `PenNib.BeforeCardPlayed`: the count of Attacks wraps at 10 (a class constant,
                // `_attacksThreshold`), and the Attack that wraps it is the one that is doubled.
                // `MusicBox.BeforeCardPlayed`: note the first Attack of the turn, unless one is
                // already noted or the clone was made.
                "MUSIC_BOX"
                    if kind == CardType::Attack
                        && !self.relic_used.contains("MUSIC_BOX_USED")
                        && !self.relic_counters.contains_key("MUSIC_BOX_CARD") =>
                {
                    self.relic_counters
                        .insert("MUSIC_BOX_CARD", card.uid as i32);
                }
                "PEN_NIB" if kind == CardType::Attack => {
                    self.relics[i].counter = (self.relics[i].counter + 1) % PEN_NIB_ATTACKS;
                    if self.relics[i].counter == 0 {
                        self.relic_counters.insert("PEN_NIB_CARD", card.uid as i32);
                    }
                }
                _ => {}
            }
        }
    }

    /// What relics multiply a hit by in `Hook.ModifyDamageMultiplicative`. Pen Nib doubles a powered
    /// attack the player deals with the card it picked (`PenNib.ModifyDamageMultiplicative`). The
    /// class also doubles a card that is not in the play pile while the count is 9, which is the
    /// hover preview of the next Attack; the sim only computes damage during a play, so it never
    /// applies there.
    pub(super) fn relics_damage_multiplier(
        &self,
        dealer: Option<Slot>,
        props: ValueProp,
        card_source: Option<u32>,
    ) -> f64 {
        let Some(uid) = card_source else {
            return 1.0;
        };
        if !self.holds_relic("PEN_NIB") || !props.is_powered() || dealer != Some(Slot::Player) {
            return 1.0;
        }
        match self.relic_counters.get("PEN_NIB_CARD") {
            Some(picked) if *picked == uid as i32 => 2.0,
            Some(_) => 1.0,
            None => {
                let nine = self
                    .relics
                    .iter()
                    .any(|r| r.id == "PEN_NIB" && r.counter == PEN_NIB_ATTACKS - 1);
                let in_play = self.play.cards().iter().any(|c| c.uid == uid);
                if nine && !in_play { 2.0 } else { 1.0 }
            }
        }
    }

    /// `Hook.AfterCardPlayed` for the relics, once per pass of a play and only while the fight is on
    /// (`CardModel.OnPlayWrapper`, `CardModel.cs:1963`). The counting relics (Kunai, Shuriken,
    /// Ornamental Fan, Kusarigama, Letter Opener, Nunchaku, Tuning Fork) act on every n-th card of
    /// their type; Game Piece, Permafrost and Rainbow Ring read Powers; Vambrace is spent once the
    /// card it doubled has been played out (`Vambrace.AfterCardPlayed`).
    pub(super) fn relics_after_card_played(&mut self, card: &CardInstance, auto: bool) {
        if self.over() {
            return;
        }
        let kind = self.db.def(card.def).card_type;
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            let cards = self.relic_var(&relic, "Cards").unwrap_or(0);
            match relic.as_str() {
                // `UnsettlingLamp.AfterCardPlayed`: the card it doubled is played out, for good.
                "UNSETTLING_LAMP" => {
                    if self.relic_counters.get("UNSETTLING_LAMP_CARD") == Some(&(card.uid as i32)) {
                        self.relic_used.insert("UNSETTLING_LAMP_DONE");
                    }
                }
                // `PenNib.AfterCardPlayed`: the doubled card has been played, so nothing is doubled.
                "PEN_NIB" => {
                    if self.relic_counters.get("PEN_NIB_CARD") == Some(&(card.uid as i32)) {
                        self.relic_counters.remove("PEN_NIB_CARD");
                    }
                }
                "VAMBRACE" => {
                    let doubled = self.relic_counters.get("VAMBRACE_CARD").copied();
                    if doubled == Some(card.uid as i32) {
                        self.relic_used.insert("VAMBRACE");
                    }
                }
                "KUNAI" if kind == CardType::Attack => {
                    if self.bump_fight_counter("KUNAI") % cards == 0 {
                        let dex = self.relic_var(&relic, "DexterityPower").expect("in data");
                        self.apply_power_to(Slot::Player, id::DEXTERITY, dex, Some(Slot::Player));
                    }
                }
                "SHURIKEN" if kind == CardType::Attack => {
                    if self.bump_fight_counter("SHURIKEN") % cards == 0 {
                        let str_ = self.relic_var(&relic, "StrengthPower").expect("in data");
                        self.apply_power_to(Slot::Player, id::STRENGTH, str_, Some(Slot::Player));
                    }
                }
                "ORNAMENTAL_FAN" if kind == CardType::Attack => {
                    if self.bump_fight_counter("ORNAMENTAL_FAN") % cards == 0 {
                        let block = self.relic_var(&relic, "Block").expect("var is in the data");
                        self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                    }
                }
                "KUSARIGAMA" if kind == CardType::Attack => {
                    if self.bump_fight_counter("KUSARIGAMA") % cards == 0 {
                        self.hurt_random_enemy(&relic);
                    }
                }
                "LETTER_OPENER" if kind == CardType::Skill => {
                    if self.bump_fight_counter("LETTER_OPENER") % cards == 0 {
                        self.relic_hurts_all_enemies(&relic);
                    }
                }
                // The count outlives the fight (`Nunchaku.AttacksPlayed`), so it is the instance's.
                "NUNCHAKU" if kind == CardType::Attack => {
                    self.relics[i].counter = (self.relics[i].counter + 1) % cards;
                    if self.relics[i].counter == 0 {
                        self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                    }
                }
                "TUNING_FORK" if kind == CardType::Skill => {
                    self.relics[i].counter += 1;
                    if self.relics[i].counter >= cards {
                        let block = self.relic_var(&relic, "Block").expect("var is in the data");
                        self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                        self.relics[i].counter -= cards;
                    }
                }
                // `ArtOfWar.AfterCardPlayed`: an Attack counts unless the last turn already had one.
                "ART_OF_WAR"
                    if kind == CardType::Attack && !self.relic_used.contains("ART_OF_WAR_LAST") =>
                {
                    self.relic_used.insert("ART_OF_WAR_THIS");
                }
                "POCKETWATCH" => {
                    self.bump_fight_counter("POCKETWATCH");
                }
                // `DaughterOfTheWind.AfterCardPlayed`: an Attack gives unpowered Block.
                "DAUGHTER_OF_THE_WIND" if kind == CardType::Attack => {
                    let block = self.relic_var(&relic, "Block").expect("var is in the data");
                    self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                }
                // `VelvetChoker.AfterCardPlayed`: every play of the owner counts, auto-plays too.
                "VELVET_CHOKER" => {
                    self.bump_fight_counter("VELVET_CHOKER");
                }
                // `BrilliantScarf.AfterCardPlayed`: the plays the player makes (not auto-plays).
                "BRILLIANT_SCARF" if !auto => {
                    self.bump_fight_counter("BRILLIANT_SCARF");
                }
                // `RazorTooth.AfterCardPlayed`: an Attack or Skill that can be upgraded is, once it
                // has been played (`CardCmd.Upgrade`, on the card in the play pile).
                "RAZOR_TOOTH" if matches!(kind, CardType::Attack | CardType::Skill) => {
                    self.upgrade_card(card.uid);
                }
                // `MusicBox.AfterCardPlayed`: the Attack it noted at `BeforeCardPlayed` is cloned
                // into the hand with Ethereal, once a turn.
                "MUSIC_BOX"
                    if self.relic_counters.get("MUSIC_BOX_CARD") == Some(&(card.uid as i32)) =>
                {
                    let copy = self.clone_card(card);
                    self.added_keywords
                        .entry(copy.uid)
                        .or_default()
                        .push(Keyword::Ethereal);
                    self.add_to_hand(copy);
                    self.relic_used.insert("MUSIC_BOX_USED");
                    self.relic_counters.remove("MUSIC_BOX_CARD");
                }
                // `PaelsLegion.AfterCardPlayed`: the play it doubled ends, so the cooldown starts.
                "PAELS_LEGION"
                    if self.relic_counters.get("PAELS_LEGION_CARD") == Some(&(card.uid as i32)) =>
                {
                    self.relic_counters.remove("PAELS_LEGION_CARD");
                    let turns = self.relic_var(&relic, "Turns").expect("var is in the data");
                    self.relic_counters.insert("PAELS_LEGION_COOLDOWN", turns);
                }
                // `LostWisp.AfterCardPlayed`: a Power hurts every enemy that can be hit.
                "LOST_WISP" if kind == CardType::Power => self.relic_hurts_all_enemies(&relic),
                // `IronClub.AfterCardPlayed`: every `Cards`-th card the owner plays, auto-plays
                // included, draws one. The game keeps a raw count (`CardsPlayed`); the sim keeps it
                // modulo `Cards`, which shows the same counter and draws on the same plays.
                "IRON_CLUB" => {
                    self.relics[i].counter = (self.relics[i].counter + 1) % cards;
                    if self.relics[i].counter == 0 {
                        self.draw(1);
                    }
                }
                "MUMMIFIED_HAND" if kind == CardType::Power => self.mummified_hand_frees_a_card(),
                "GAME_PIECE" if kind == CardType::Power => {
                    self.draw(cards as usize);
                }
                "PERMAFROST"
                    if kind == CardType::Power && !self.relic_used.contains("PERMAFROST") =>
                {
                    let block = self.relic_var(&relic, "Block").expect("var is in the data");
                    self.gain_block_to(Slot::Player, block as u32, ValueProp::UNPOWERED, None);
                    self.relic_used.insert("PERMAFROST");
                }
                "RAINBOW_RING" if !self.relic_used.contains("RAINBOW_DONE") => {
                    let bit = match kind {
                        CardType::Attack => Some("RAINBOW_ATTACK"),
                        CardType::Skill => Some("RAINBOW_SKILL"),
                        CardType::Power => Some("RAINBOW_POWER"),
                        _ => None,
                    };
                    if let Some(bit) = bit {
                        self.relic_used.insert(bit);
                    }
                    if RAINBOW_BITS[..3]
                        .iter()
                        .all(|b| self.relic_used.contains(b))
                    {
                        let str_ = self.relic_var(&relic, "StrengthPower").expect("in data");
                        let dex = self.relic_var(&relic, "DexterityPower").expect("in data");
                        self.apply_power_to(Slot::Player, id::STRENGTH, str_, Some(Slot::Player));
                        self.apply_power_to(Slot::Player, id::DEXTERITY, dex, Some(Slot::Player));
                        self.relic_used.insert("RAINBOW_DONE");
                    }
                }
                _ => {}
            }
        }
    }

    /// `MummifiedHand.AfterCardPlayed`: one card of the hand costs 0 this turn, picked with
    /// `NextItem` on the `card_selection` stream from the first non-empty of four lists: cards whose
    /// base cost is above 0 and that still cost energy; any card that still costs energy; cards whose
    /// base cost is above 0; the whole hand. An X-cost card never costs energy here
    /// (`CardModel.CostsEnergyOrStars`). `TODO(4.7f1)`: star costs, which no Ironclad card has.
    fn mummified_hand_frees_a_card(&mut self) {
        let hand: Vec<CardInstance> = self.hand.cards().to_vec();
        let costs_now =
            |c: &Combat, card: &CardInstance| matches!(c.cost(card), Cost::Energy(n) if n > 0);
        let base_above_zero = |c: &Combat, card: &CardInstance| matches!(c.db.stats(card).cost, Cost::Energy(n) if n > 0);
        let lists: [Vec<CardInstance>; 4] = [
            hand.iter()
                .filter(|c| base_above_zero(self, c) && costs_now(self, c))
                .copied()
                .collect(),
            hand.iter()
                .filter(|c| costs_now(self, c))
                .copied()
                .collect(),
            hand.iter()
                .filter(|c| base_above_zero(self, c))
                .copied()
                .collect(),
            hand,
        ];
        for list in lists {
            // `NextItem` rolls for any non-empty list, even one item long.
            if let Some(pick) = self.rngs.card_selection.next_item_index(list.len()) {
                self.add_cost_mod(list[pick].uid, CostMod::FREE_THIS_TURN);
                return;
            }
        }
    }

    /// `Hook.AfterHandEmptied` (`CombatManager.CheckForEmptyHand`): Unceasing Top draws a card, in
    /// the auto-pre-play, play and auto-post-play phases only (`UnceasingTop.IsValidPhase`: not
    /// during the hand draw, nor once the turn has ended, when an auto-played card would always
    /// find the hand empty).
    pub(super) fn relics_after_hand_emptied(&mut self) {
        let valid = matches!(
            self.phase,
            TurnPhase::AutoPrePlay | TurnPhase::Play | TurnPhase::AutoPostPlay
        );
        if valid && self.holds_relic("UNCEASING_TOP") {
            self.draw(1);
        }
    }

    /// `Hook.ModifyHpLost`, after-Osty phase (`CreatureCmd.Damage`, `CreatureCmd.cs:279`): the
    /// HP the player is about to lose (a decimal, after block) passes through its relics in the
    /// order obtained. Tungsten Rod takes `HpLossReduction` off, never below 0
    /// (`TungstenRod.ModifyHpLostAfterOsty`); Beating Remnant lets no more than `MaxHpLoss` through
    /// in a turn (`BeatingRemnant.ModifyHpLostAfterOsty`, only while the fight is on). Both hit
    /// every kind of HP loss, unblockable and self-inflicted too.
    pub(super) fn relics_modify_hp_lost(&self, target: Slot, amount: f64) -> f64 {
        let mut amount = amount;
        let held = self.held_relic_ids();
        if target == Slot::Player {
            for relic in &held {
                match relic.as_str() {
                    "TUNGSTEN_ROD" => {
                        let reduction = self.relic_var(relic, "HpLossReduction").expect("in data");
                        amount = (amount - f64::from(reduction)).max(0.0);
                    }
                    "BEATING_REMNANT" if !self.over() => {
                        let cap = self
                            .relic_var(relic, "MaxHpLoss")
                            .expect("var is in the data");
                        let received = self.relic_counters.get("BEATING_REMNANT").copied();
                        amount = amount.min(f64::from(cap - received.unwrap_or(0)));
                    }
                    _ => {}
                }
            }
        }
        amount
    }

    /// The "Late" pass of `Hook.ModifyHpLost` (`ModifyHpLostAfterOstyLate`), which runs after every
    /// listener's own pass, powers (Buffer) before relics. The Boot: a powered attack of the player
    /// that takes at least 1 and less than `DamageMinimum` HP off another creature takes
    /// `DamageMinimum`.
    pub(super) fn relics_modify_hp_lost_late(
        &self,
        dealer: Option<Slot>,
        target: Slot,
        amount: f64,
        props: ValueProp,
    ) -> f64 {
        let mut amount = amount;
        if dealer == Some(Slot::Player) && target != Slot::Player && props.is_powered() {
            for relic in self.held_relic_ids() {
                if relic == "THE_BOOT" && amount >= 1.0 {
                    let minimum = f64::from(
                        self.relic_var(&relic, "DamageMinimum")
                            .expect("var is in the data"),
                    );
                    amount = amount.max(minimum);
                }
            }
        }
        amount
    }

    /// `Hook.AfterBlockBroken` for the relics (`CreatureCmd.Damage`, `CreatureCmd.cs:398`): a hit
    /// that took all of a creature's block, and at least some damage with it, broke the block.
    /// Hand Drill gives the broken enemy `VulnerablePower` Vulnerable when the player broke it
    /// (`HandDrill.AfterBlockBroken`). `TODO(4.7b1b)`: `CreatureCmd.LoseBlock` also breaks block (only Expose,
    /// Burrowed and Sturdy Clamp call it; no Act 1 monster does).
    pub(super) fn relics_after_block_broken(&mut self, target: Slot, breaker: Option<Slot>) {
        for relic in self.held_relic_ids() {
            if relic == "HAND_DRILL"
                && breaker == Some(Slot::Player)
                && target != Slot::Player
                && !self.creature(target).is_dead()
            {
                let amount = self
                    .relic_var(&relic, "VulnerablePower")
                    .expect("var is in the data");
                self.apply_power_to(target, id::VULNERABLE, amount, Some(Slot::Player));
            }
        }
    }

    /// What follows a hit that took a creature to 0 HP (`CreatureCmd.Kill`,
    /// `KillWithoutCheckingWinCondition`, `CreatureCmd.cs:516-603`). `Hook.ShouldDie` asks
    /// every listener first (Fairy in a Bottle refuses, `ShouldDie`); Lizard Tail
    /// (`ShouldDieLate`) refuses once per run, and
    /// `AfterPreventingDeath` then heals its owner `max(1, (int)(MaxHp * Heal / 100))`
    /// (`LizardTail`), which brings the player back from 0 HP. `Hook.AfterDeath` runs for a death
    /// that happens and for one that was prevented, and it is not stopped by the fight ending
    /// (`Hook.AfterDeath` walks `RunState.IterateHookListeners`): Gremlin Horn gives energy and a
    /// card for an enemy's death (`GremlinHorn.AfterDeath`, which never reads
    /// `wasRemovalPrevented`).
    pub(super) fn resolve_death(&mut self, target: Slot) {
        match target {
            Slot::Player => {
                // `Hook.ShouldDie` asks every listener's `ShouldDie` before any `ShouldDieLate`
                // (`Hook.cs:2238-2260`), so a Fairy in a Bottle (potions listen after relics, in
                // slot order) always goes before Lizard Tail, whichever was obtained first. Only
                // the first preventer acts; the player is alive again.
                let fairy = self
                    .belt
                    .iter()
                    .position(|p| p.as_deref() == Some("FAIRY_IN_A_BOTTLE"));
                if let (Some(slot), true) = (fairy, self.potion_fx.is_some()) {
                    self.use_fairy_in_a_bottle(slot);
                    return;
                }
                let tail = self
                    .relics
                    .iter()
                    .position(|r| r.id == "LIZARD_TAIL" && !r.used_up);
                if let (Some(at), true) = (tail, self.relic_db.is_some()) {
                    self.relics[at].used_up = true;
                    let percent = self.relic_var("LIZARD_TAIL", "Heal").expect("in data");
                    let heal = (self.player.max_hp as i32 * percent / 100).max(1);
                    self.heal_player(heal as u32);
                }
            }
            Slot::Enemy(dead) => {
                // `Hook.BeforeDeath` comes first (`CreatureCmd.cs:536`): Heist's gold goes back.
                self.powers_before_enemy_death(dead);
                // `ShrinkPower.AfterDeath`: the debuff goes when its applier dies.
                self.powers_after_enemy_death(dead);
                for relic in self.held_relic_ids() {
                    if relic == "GREMLIN_HORN" {
                        self.energy += self.relic_var(&relic, "Energy").expect("in data") as u32;
                        let cards = self.relic_var(&relic, "Cards").expect("in data");
                        self.draw(cards as usize);
                    }
                }
                // Illusion, removal from the room and the minions that follow.
                self.enemy_leaves_room(dead);
            }
        }
    }

    /// Ends the fight once it is decided, exactly once. A win runs the end-of-combat hooks (Burning
    /// Blood heals); a loss runs none. Called after every action that can decide the fight, which
    /// is the game's safe point (`CombatManager.CheckWinCondition`, `:1390`). Only a win reaches
    /// `EndCombatInternal`; a loss goes through `ProcessPendingLoss`, which calls no relic hook.
    pub(super) fn settle(&mut self) {
        if self.combat_ended {
            return;
        }
        match self.state() {
            FightState::Ongoing => {}
            FightState::Lost => self.combat_ended = true,
            FightState::Won => {
                self.combat_ended = true;
                self.relics_after_combat_end();
                self.relics_after_combat_victory();
            }
        }
    }

    /// `Hook.AfterCombatVictory` (`Hook.cs:352-361`): the early pass over every relic, then the
    /// normal one. Meat on the Bone heals `Heal` when its owner is alive with at most
    /// `(int)(MaxHp * HpThreshold / 100)` HP (`MeatOnTheBone.AfterCombatVictoryEarly`); Burning
    /// Blood heals its Heal var while its owner is alive (`BurningBlood.AfterCombatVictory`).
    /// `AfterCombatEnd` runs first in the game (`CombatManager.EndCombatInternal`, `:1318`, then
    /// `:1329`); see [`Self::relics_after_combat_end`]. Black Blood heals its Heal var like Burning
    /// Blood (`BlackBlood.AfterCombatVictory`), in the order obtained.
    fn relics_after_combat_victory(&mut self) {
        for relic in self.held_relic_ids() {
            if relic == "MEAT_ON_THE_BONE" && !self.player.is_dead() {
                let percent = self.relic_var(&relic, "HpThreshold").expect("in data");
                let threshold = self.player.max_hp as i32 * percent / 100;
                if self.player.hp as i32 <= threshold {
                    let heal = self.relic_var(&relic, "Heal").expect("var is in the data");
                    self.heal_player(heal as u32);
                }
            }
        }
        for relic in self.held_relic_ids() {
            if (relic == "BURNING_BLOOD" || relic == "BLACK_BLOOD") && !self.player.is_dead() {
                let heal = self.relic_var(&relic, "Heal").expect("var is in the data");
                self.heal_player(heal as u32);
            }
        }
    }

    /// `Hook.AfterCombatEnd` (`Hook.cs:328`): runs on a win before the victory hooks
    /// (`CombatManager.EndCombatInternal`, `:1318`). Chosen Cheese gains `MaxHp` max HP
    /// (`ChosenCheese.AfterCombatEnd`); `CreatureCmd.GainMaxHp` raises max HP, then heals by the
    /// same amount, so Red Skull hears it. The game first revives a dead player to 1 HP
    /// (`Player.ReviveBeforeCombatEnd`), which a won fight in the sim never needs.
    fn relics_after_combat_end(&mut self) {
        for (i, relic) in self.held_relic_ids().into_iter().enumerate() {
            match relic.as_str() {
                "CHOSEN_CHEESE" => {
                    let gain = self.relic_var(&relic, "MaxHp").expect("var is in the data") as u32;
                    self.player.max_hp += gain;
                    self.heal_player(gain);
                }
                // `PumpkinCandle.AfterCombatEnd`: one charge of its extra Energy is gone.
                "PUMPKIN_CANDLE" => self.relics[i].counter = (self.relics[i].counter - 1).max(0),
                _ => {}
            }
        }
    }
}
