//! What powers do to a fight: the damage and block pipelines and power application.
//!
//! A submodule of `combat` so it can reach the fight's private state. The game asks every hook
//! listener in turn (`Hook.ModifyDamage`, `Hook.cs:2516-2565`; `Hook.ModifyBlock`, `Hook.cs:1322`):
//! all additive modifiers first, then all multiplicative ones, in the order of
//! `CombatState.IterateHookListeners` (`CombatState.cs:411`), which for powers is the player's
//! first, in application order, then each enemy's. A power's behaviour is a branch on its id here,
//! and its numbers come from [`PowerDb`]. Without a `PowerDb` a fight has no modifiers at all, as
//! in the 4.1 turn scripts.
//!
//! The card-event, play-count and auto-play powers are in `event_hooks` (and Howl from Beyond's
//! end-of-turn auto-play in `card_hooks`).
//! Relics change the same pipelines: Strike Dummy adds damage, Paper Phrog and Paper Krane change
//! Vulnerable's and Weak's multipliers (`relic_hooks`).

use std::ops::BitOr;

use super::{Combat, HistoryKind, MAX_HAND, Side, Slot};
use crate::card::CardType;
use crate::creature::{Creature, DamageResult};
use crate::monster::Flags;
use crate::power::{PowerDb, PowerInstance, PowerKind, StackType};

/// What kind of damage or block a value is (`ValueProp`, `ValueProp.cs`).
///
/// A *powered* value (`Move` without `Unpowered`) is what Strength, Vulnerable, Weak, Dexterity
/// and Frail change (`ValuePropExtensions.IsPoweredAttack`, `IsPoweredCardOrMonsterMoveBlock`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueProp(u8);

impl ValueProp {
    /// Block does not soak it up (HP loss such as Poison, or a card's own HP cost).
    pub const UNBLOCKABLE: ValueProp = ValueProp(1);
    /// Comes from a relic, potion or power, so attack modifiers leave it alone.
    pub const UNPOWERED: ValueProp = ValueProp(2);
    /// The damage of an Attack card or a monster's attack, and the block of a card or a move.
    pub const MOVE: ValueProp = ValueProp(4);

    /// True if every flag of `other` is set.
    pub fn contains(self, other: ValueProp) -> bool {
        self.0 & other.0 == other.0
    }

    /// `Move` and not `Unpowered`: the modifiers of the five core powers apply.
    pub fn is_powered(self) -> bool {
        self.contains(ValueProp::MOVE) && !self.contains(ValueProp::UNPOWERED)
    }
}

/// The card play a block gain comes from (`cardSource` and `cardPlay` of `CreatureCmd.GainBlock`):
/// Unmovable counts plays, Vambrace follows the card.
#[derive(Debug, Clone, Copy)]
pub(super) struct BlockSource {
    /// The play ([`super::PlayCtx::play_id`]).
    pub(super) play_id: u32,
    /// The card being played.
    pub(super) card_uid: u32,
}

impl BitOr for ValueProp {
    type Output = ValueProp;

    fn bitor(self, rhs: ValueProp) -> ValueProp {
        ValueProp(self.0 | rhs.0)
    }
}

/// The Wrigglers a dying Phrog Parasite leaves (`InfestedPower.AfterDeath`: `for (int i = 0; i < 4;`).
const INFESTED_WRIGGLERS: u32 = 4;

/// The powers whose `ShouldStopCombatFromEnding` is true: a creature in the room holding one keeps
/// the fight going even with no primary enemy alive.
pub(super) const STOPS_COMBAT_ENDING: [&str; 3] = [id::SURPRISE, id::INFESTED, id::STEAM_ERUPTION];

/// The HP the Waterfall Giant is revived with (`WaterfallGiant.TriggerAboutToBlowState`,
/// `CreatureCmd.SetMaxAndCurrentHp(creature, 999999999m)`): it cannot die before it explodes.
const ABOUT_TO_BLOW_HP: u32 = 999_999_999;

/// How the ids of the powers with behaviour in this step are spelled in `powers.json`.
pub(super) mod id {
    pub const STRENGTH: &str = "STRENGTH_POWER";
    pub const VIGOR: &str = "VIGOR_POWER";
    pub const DEXTERITY: &str = "DEXTERITY_POWER";
    pub const VULNERABLE: &str = "VULNERABLE_POWER";
    pub const WEAK: &str = "WEAK_POWER";
    pub const FRAIL: &str = "FRAIL_POWER";
    pub const CRIMSON_MANTLE: &str = "CRIMSON_MANTLE_POWER";
    pub const INFERNO: &str = "INFERNO_POWER";
    pub const TANK: &str = "TANK_POWER";
    pub const COLOSSUS: &str = "COLOSSUS_POWER";
    pub const CRUELTY: &str = "CRUELTY_POWER";
    pub const ARTIFACT: &str = "ARTIFACT_POWER";
    pub const SLIPPERY: &str = "SLIPPERY_POWER";
    pub const INTANGIBLE: &str = "INTANGIBLE_POWER";
    pub const ASLEEP: &str = "ASLEEP_POWER";
    pub const TANGLED: &str = "TANGLED_POWER";
    pub const CONSTRICT: &str = "CONSTRICT_POWER";
    pub const RAVENOUS: &str = "RAVENOUS_POWER";
    pub const MINION: &str = "MINION_POWER";
    pub const ILLUSION: &str = "ILLUSION_POWER";
    pub const THIEVERY: &str = "THIEVERY_POWER";
    pub const HEIST: &str = "HEIST_POWER";
    pub const SURPRISE: &str = "SURPRISE_POWER";
    pub const SMOGGY: &str = "SMOGGY_POWER";
    pub const PLOW: &str = "PLOW_POWER";
    pub const THE_GAMBIT: &str = "THE_GAMBIT_POWER";
    pub const STEAM_ERUPTION: &str = "STEAM_ERUPTION_POWER";
    pub const RINGING: &str = "RINGING_POWER";
    pub const SUCK: &str = "SUCK_POWER";
    pub const UNMOVABLE: &str = "UNMOVABLE_POWER";
    pub const BARRICADE: &str = "BARRICADE_POWER";
    pub const BLUR: &str = "BLUR_POWER";
    pub const DEMON_FORM: &str = "DEMON_FORM_POWER";
    pub const PLATING: &str = "PLATING_POWER";
    pub const PYRE: &str = "PYRE_POWER";
    pub const FRIENDSHIP: &str = "FRIENDSHIP_POWER";
    pub const AGGRESSION: &str = "AGGRESSION_POWER";
    pub const NO_DRAW: &str = "NO_DRAW_POWER";
    pub const CONFUSED: &str = "CONFUSED_POWER";
    pub const FLAME_BARRIER: &str = "FLAME_BARRIER_POWER";
    pub const SETUP_STRIKE: &str = "SETUP_STRIKE_POWER";
    pub const MANGLE: &str = "MANGLE_POWER";
    pub const FLEX_POTION: &str = "FLEX_POTION_POWER";
    pub const SHACKLING_POTION: &str = "SHACKLING_POTION_POWER";
    pub const SPEED_POTION: &str = "SPEED_POTION_POWER";
    pub const REPTILE_TRINKET: &str = "REPTILE_TRINKET_POWER";
    pub const CORRUPTION: &str = "CORRUPTION_POWER";
    pub const FREE_ATTACK: &str = "FREE_ATTACK_POWER";
    pub const SLOW: &str = "SLOW_POWER";
    pub const TERRITORIAL: &str = "TERRITORIAL_POWER";
    pub const SKITTISH: &str = "SKITTISH_POWER";
    pub const SHRIEK: &str = "SHRIEK_POWER";
    pub const INFESTED: &str = "INFESTED_POWER";
    pub const HARDENED_SHELL: &str = "HARDENED_SHELL_POWER";
    pub const HARD_TO_KILL: &str = "HARD_TO_KILL_POWER";
    pub const TENDER: &str = "TENDER_POWER";
    pub const CURL_UP: &str = "CURL_UP_POWER";
    pub const FEEL_NO_PAIN: &str = "FEEL_NO_PAIN_POWER";
    pub const DARK_EMBRACE: &str = "DARK_EMBRACE_POWER";
    pub const RAGE: &str = "RAGE_POWER";
    pub const ONE_TWO_PUNCH: &str = "ONE_TWO_PUNCH_POWER";
    pub const HELLRAISER: &str = "HELLRAISER_POWER";
    pub const STAMPEDE: &str = "STAMPEDE_POWER";
    pub const RUPTURE: &str = "RUPTURE_POWER";
    pub const JUGGLING: &str = "JUGGLING_POWER";
    pub const JUGGERNAUT: &str = "JUGGERNAUT_POWER";
    pub const VICIOUS: &str = "VICIOUS_POWER";
    pub const SELF_FORMING_CLAY: &str = "SELF_FORMING_CLAY_POWER";
    pub const THORNS: &str = "THORNS_POWER";
    pub const BUFFER: &str = "BUFFER_POWER";
    pub const RITUAL: &str = "RITUAL_POWER";
    pub const REGEN: &str = "REGEN_POWER";
    pub const CLARITY: &str = "CLARITY_POWER";
    pub const AMBERGRIS: &str = "AMBERGRIS_POWER";
    pub const RADIANCE: &str = "RADIANCE_POWER";
    pub const RETAIN_HAND: &str = "RETAIN_HAND_POWER";
    pub const DUPLICATION: &str = "DUPLICATION_POWER";
    pub const GIGANTIFICATION: &str = "GIGANTIFICATION_POWER";
    pub const SHRINK: &str = "SHRINK_POWER";
    pub const DEMISE: &str = "DEMISE_POWER";
    pub const BLOCK_NEXT_TURN: &str = "BLOCK_NEXT_TURN_POWER";
}

/// The powers that are Strength or Dexterity for one turn (`TemporaryStrengthPower`,
/// `TemporaryDexterityPower`: the same class twice), with the stat they apply and its sign:
/// Setup Strike and Flex Potion give Strength, Mangle and Shackling Potion take it away, Speed
/// Potion gives Dexterity, Reptile Trinket gives Strength. Applying one applies that stat at once (`BeforeApplied`,
/// `AfterPowerAmountChanged`) and the end of its owner's side turn removes the power and applies
/// the opposite amount (`AfterSideTurnEnd`).
pub(super) const TEMPORARY_STATS: [(&str, &str, i32); 6] = [
    (id::SETUP_STRIKE, id::STRENGTH, 1),
    (id::MANGLE, id::STRENGTH, -1),
    (id::FLEX_POTION, id::STRENGTH, 1),
    (id::SHACKLING_POTION, id::STRENGTH, -1),
    (id::SPEED_POTION, id::DEXTERITY, 1),
    (id::REPTILE_TRINKET, id::STRENGTH, 1),
];

/// The powers that wear off by one at the end of the enemy turn
/// (`PowerCmd.TickDownDuration` from `AfterSideTurnEnd`).
const TICKING_DEBUFFS: [&str; 3] = [id::VULNERABLE, id::WEAK, id::FRAIL];

/// Colossus's stacks are turns, and one wears off at the end of each enemy turn
/// (`ColossusPower.AfterSideTurnEnd`, `PowerCmd.Decrement`).
const DECREMENTING_BUFFS: [&str; 2] = [id::COLOSSUS, id::INTANGIBLE];

/// What Crimson Mantle and Inferno do to their owner at the start of its turn is damage with these
/// props, which no modifier touches (`DamageVar("SelfDamage", 0m, Unblockable | Unpowered)`).
const SELF_DAMAGE: ValueProp = ValueProp(1 | 2);

/// Gigantification's multiplier is a literal in `GigantificationPower.ModifyDamageMultiplicative`
/// (`return 3m`).
const GIGANTIFICATION_MULTIPLIER: f64 = 3.0;

/// Frail's multiplier is a literal in `FrailPower.ModifyBlockMultiplicative`, not a var.
const FRAIL_BLOCK_MULTIPLIER: f64 = 0.75;

/// What Paper Phrog adds to the Vulnerable multiplier of its owner's powered attacks, a literal in
/// `PaperPhrog.ModifyVulnerableMultiplier` (`+ 0.25m`).
const PAPER_PHROG_BONUS: f64 = 0.25;

/// What Paper Krane takes off the Weak multiplier of attacks on its owner, a literal in
/// `PaperKrane.ModifyWeakMultiplier` (`- 0.15m`).
const PAPER_KRANE_PENALTY: f64 = 0.15;

impl Combat {
    /// Gives the fight its power data. Call after [`Combat::with_effects`] so every power a card
    /// applies is checked against the data now: an id the data lacks is an error here, not a
    /// silent stack in the middle of a fight.
    pub fn with_powers(
        mut self,
        powers: std::sync::Arc<PowerDb>,
    ) -> Result<Self, crate::power::PowerDbError> {
        if let Some(fx) = &self.effects {
            for id in fx.referenced_powers() {
                powers.get(&id)?;
            }
        }
        self.powers = Some(powers);
        Ok(self)
    }

    /// The creature in a slot.
    pub(super) fn creature(&self, slot: Slot) -> &Creature {
        match slot {
            Slot::Player => &self.player,
            Slot::Enemy(i) => &self.enemies[i],
        }
    }

    /// The creature in a slot, mutably.
    pub(super) fn creature_mut(&mut self, slot: Slot) -> &mut Creature {
        match slot {
            Slot::Player => &mut self.player,
            Slot::Enemy(i) => &mut self.enemies[i],
        }
    }

    /// Every power in the fight with its owner, in the game's listener order.
    fn power_listeners(&self) -> Vec<(Slot, &PowerInstance)> {
        let player = self.player.powers.iter().map(|p| (Slot::Player, p));
        let enemies = self
            .enemies
            .iter()
            .enumerate()
            .flat_map(|(i, e)| e.powers.iter().map(move |p| (Slot::Enemy(i), p)));
        player.chain(enemies).collect()
    }

    /// The damage a hit really does before block (`Hook.ModifyDamage`, `Hook.cs:2516-2565`):
    /// Strength adds to its owner's powered attacks, then Vulnerable multiplies what its owner
    /// takes and Weak what its owner deals, Tank multiplies what its owner takes by 1.5 and Colossus
    /// halves what its owner takes from a Vulnerable dealer. Cruelty raises the Vulnerable
    /// multiplier of its owner's attacks (`VulnerablePower.ModifyDamageMultiplicative`).
    /// The caps come last (`IntangiblePower.ModifyDamageCap`, `HardToKillPower.ModifyDamageCap`).
    pub(super) fn modify_damage(
        &self,
        dealer: Option<Slot>,
        target: Option<Slot>,
        amount: f64,
        props: ValueProp,
        card_source: Option<u32>,
    ) -> f64 {
        // The card's own enchantment comes before every listener (`Hook.ModifyDamage`).
        let amount = self.enchant_damage(card_source, amount, props);
        // Relics add in the same additive pass as Strength (`Hook.ModifyDamage`).
        let relic_bonus = self.relics_damage_bonus(props, card_source);
        // Pen Nib's doubling is multiplicative, so it commutes with the powers' multipliers and
        // can be applied last (`Hook.ModifyDamage` multiplies in listener order).
        let relic_multiplier = self.relics_damage_multiplier(dealer, props, card_source);
        let Some(db) = &self.powers else {
            return (amount + relic_bonus) * relic_multiplier;
        };
        let listeners = self.power_listeners();
        let mut value = amount + relic_bonus;
        for (owner, p) in &listeners {
            // Vigor adds to every hit of the attack it is spent on (`VigorPower.ModifyDamageAdditive`);
            // `attack` takes it back afterwards. The class also checks the damage belongs to the
            // attack command it locked on, which only differs from this for an attack nested in
            // another one (`TODO(4.7b1a)`).
            if (p.id == id::STRENGTH || p.id == id::VIGOR)
                && Some(*owner) == dealer
                && props.is_powered()
            {
                value += f64::from(p.amount);
            }
        }
        for (owner, p) in &listeners {
            if !props.is_powered() {
                break;
            }
            match p.id.as_str() {
                id::VULNERABLE if Some(*owner) == target => {
                    let mut multiplier = db.var(id::VULNERABLE, "DamageIncrease").expect("in data");
                    // Paper Phrog is read from the dealer, for a target that is not its owner.
                    if dealer == Some(Slot::Player)
                        && *owner != Slot::Player
                        && self.holds_relic("PAPER_PHROG")
                    {
                        multiplier += PAPER_PHROG_BONUS;
                    }
                    // Cruelty is read from the dealer, whose own Vulnerable it never touches.
                    if let Some(d) = dealer {
                        multiplier += f64::from(self.creature(d).power(id::CRUELTY)) / 100.0;
                    }
                    value *= multiplier;
                }
                // `SlowPower.ModifyDamageMultiplicative`: 1 + 0.1 per card played since its owner's
                // side last started, kept in `PowerInstance::counter` (the class's `SlowAmount`).
                // Tenths are divided once so the multiplier is the nearest double to the
                // decimal the game multiplies by.
                id::SLOW if Some(*owner) == target => {
                    value *= f64::from(10 + p.counter) / 10.0;
                }
                id::TANK if Some(*owner) == target => {
                    value *= db.var(id::TANK, "DamageIncrease").expect("in data");
                }
                id::COLOSSUS
                    if Some(*owner) == target
                        && dealer.is_some_and(|d| self.creature(d).power(id::VULNERABLE) > 0) =>
                {
                    value *= db.var(id::COLOSSUS, "DamageDecrease").expect("in data");
                }
                // `ShrinkPower.ModifyDamageMultiplicative`: its owner deals (100 - DamageDecrease)%.
                id::SHRINK if Some(*owner) == dealer => {
                    value *=
                        (100.0 - db.var(id::SHRINK, "DamageDecrease").expect("in data")) / 100.0;
                }
                // `GigantificationPower.ModifyDamageMultiplicative`: x3 for its owner's powered card
                // damage while nothing is locked or the card is the locked one.
                id::GIGANTIFICATION
                    if Some(*owner) == dealer
                        && card_source.is_some()
                        && self
                            .gigantified
                            .is_none_or(|locked| Some(locked) == card_source) =>
                {
                    value *= GIGANTIFICATION_MULTIPLIER;
                }
                id::WEAK if Some(*owner) == dealer => {
                    let mut multiplier = db.var(id::WEAK, "DamageDecrease").expect("in data");
                    // Paper Krane is read from the target, when that is its owner.
                    if target == Some(Slot::Player) && self.holds_relic("PAPER_KRANE") {
                        multiplier -= PAPER_KRANE_PENALTY;
                    }
                    value *= multiplier;
                }
                _ => {}
            }
        }
        // `Hook.ModifyDamageInternal` ends with the cap pass (`Hook.cs:2548-2562`): the lowest
        // `ModifyDamageCap` among the listeners. `IntangiblePower` caps what its owner takes at 1
        // and `HardToKillPower` at its `Amount`, for any dealer and any props, and a damage of 0
        // stays 0.
        let value = value * relic_multiplier;
        let Some(t) = target else {
            return value;
        };
        let owner = self.creature(t);
        let mut capped = value;
        if owner.power(id::INTANGIBLE) > 0 {
            capped = capped.min(1.0);
        }
        if owner.power(id::HARD_TO_KILL) > 0 {
            capped = capped.min(f64::from(owner.power(id::HARD_TO_KILL)));
        }
        capped
    }

    /// The block a gain really gives (`Hook.ModifyBlock`, `Hook.cs:1322-1351`): Dexterity adds, then
    /// Frail multiplies by 0.75 and Unmovable by 2, in listener order, and the result is never below
    /// 0. In a one-player fight a card's block always goes to its own player, so the owner test of
    /// `DexterityPower` is a slot test. `play_id` is the card play the block comes from, if any.
    ///
    /// Unmovable doubles block from a card or a move, powered or not, for its first `amount` card
    /// plays of the turn that gained block: it counts the block gains of other plays this turn
    /// (`UnmovablePower.ModifyBlockMultiplicative`), so every gain of one play doubles together.
    /// The relics' multipliers (Vambrace) come after every power's, as in the listener order.
    pub(super) fn modify_block(
        &self,
        target: Slot,
        amount: f64,
        props: ValueProp,
        source: Option<BlockSource>,
    ) -> f64 {
        let play_id = source.map(|s| s.play_id);
        // The card's own enchantment comes before every listener (`Hook.ModifyBlock`).
        let mut value = self.enchant_block(source, amount);
        let relics =
            self.vambrace_multiplier(props, source) * self.paels_legion_multiplier(props, source);
        if self.powers.is_none() {
            return value * relics;
        }
        let listeners = self.power_listeners();
        if props.is_powered() {
            for (owner, p) in &listeners {
                if p.id == id::DEXTERITY && *owner == target {
                    value += f64::from(p.amount);
                }
            }
        }
        for (owner, p) in &listeners {
            match p.id.as_str() {
                id::FRAIL if props.is_powered() && *owner == target => {
                    value *= FRAIL_BLOCK_MULTIPLIER;
                }
                id::UNMOVABLE
                    if target == Slot::Player
                        && *owner == Slot::Player
                        && props.contains(ValueProp::MOVE) =>
                {
                    let earlier_plays = self
                        .block_gains
                        .iter()
                        .filter(|g| {
                            g.round == self.round
                                && g.turn == self.turn
                                && g.side == self.side
                                && Some(g.play_id) != play_id
                        })
                        .count();
                    if (earlier_plays as i32) < p.amount {
                        value *= 2.0;
                    }
                }
                _ => {}
            }
        }
        value *= relics;
        value.max(0.0)
    }

    /// Gives a creature block through the modifiers (`CreatureCmd.GainBlock`,
    /// `CreatureCmd.cs:670-700`). The block is a whole number: the fraction is dropped when it is
    /// added (`Creature.GainBlockInternal`). Does nothing once the fight is decided, nor before it
    /// is in progress (`CombatManager.IsOverOrEnding` is `!IsInProgress`, which is false while the
    /// monsters' `AfterAddedToRoom` runs: Cubex Construct's opening Block is lost).
    pub(super) fn gain_block_to(
        &mut self,
        target: Slot,
        amount: u32,
        props: ValueProp,
        source: Option<BlockSource>,
    ) {
        if self.over() || !self.in_progress || self.creature(target).is_dead() {
            return;
        }
        let vambrace = self.vambrace_multiplier(props, source) != 1.0;
        let legion = self.paels_legion_multiplier(props, source) != 1.0;
        let modified = self.modify_block(target, f64::from(amount), props, source);
        if let (true, Some(source)) = (modified > 0.0, source) {
            if vambrace {
                self.vambrace_triggered_by(source.card_uid);
            }
            if legion {
                self.paels_legion_triggered_by(source.card_uid);
            }
        }
        self.creature_mut(target).gain_block(modified as u32);
        // `CombatHistory.BlockGained` is written for a gain above 0 before it is truncated
        // (`CreatureCmd.cs:684`), so a gain of 0.75 counts although it adds no block.
        if let (true, Some(source)) = (modified > 0.0, source) {
            self.block_gains.push(super::CardBlockGain {
                round: self.round,
                turn: self.turn,
                side: self.side,
                play_id: source.play_id,
            });
        }
        self.after_block_gained(target, modified);
    }

    /// One hit (`CreatureCmd.Damage`, `CreatureCmd.cs:258-330`): the damage is modified, block
    /// soaks it up unless it is unblockable, and the rest takes HP. A dead dealer or target means
    /// nothing happens. A loss of the player's HP is put in the history.
    pub(super) fn deal_damage(
        &mut self,
        dealer: Option<Slot>,
        target: Slot,
        amount: f64,
        props: ValueProp,
        card_source: Option<u32>,
    ) -> DamageResult {
        let nothing = DamageResult {
            blocked: 0,
            hp_lost: 0,
            killed: false,
        };
        if dealer.is_some_and(|d| self.creature(d).is_dead()) || self.creature(target).is_dead() {
            return nothing;
        }
        let modified = self.modify_damage(dealer, Some(target), amount, props, card_source);
        // `Hook.BeforeDamageReceived` comes after the modifiers and before block
        // (`CreatureCmd.cs:285`).
        self.before_damage_received(dealer, target, props);
        // Block first, then the HP-loss modifiers (`Hook.ModifyHpLost`, `CreatureCmd.cs:277-292`):
        // the relics' own pass, then the "Late" pass, powers (Buffer) before relics (The Boot);
        // then the HP itself.
        let soaked = self
            .creature_mut(target)
            .absorb_block(modified, props.contains(ValueProp::UNBLOCKABLE));
        let block_broken = soaked > 0.0 && self.creature(target).block == 0;
        let unblocked =
            self.powers_modify_hp_lost_before_osty_late(target, (modified - soaked).max(0.0));
        let unblocked = self.relics_modify_hp_lost(target, unblocked);
        let unblocked = self.powers_modify_hp_lost_after_osty(target, unblocked);
        let unblocked = self.powers_modify_hp_lost_late(target, unblocked);
        let unblocked = self.relics_modify_hp_lost_late(dealer, target, unblocked, props);
        let mut result = self.creature_mut(target).lose_hp_decimal(unblocked);
        result.blocked = soaked as u32;
        if block_broken {
            self.relics_after_block_broken(target, dealer);
        }
        if target == Slot::Player && result.hp_lost > 0 {
            self.record(HistoryKind::PlayerLostHp);
        }
        // `CreatureCmd.Damage` calls `AfterCurrentHpChanged` (Red Skull) before
        // `AfterDamageReceived` (`CreatureCmd.cs:404`, `:416`).
        if target == Slot::Player && result.hp_lost > 0 {
            self.relics_after_current_hp_changed();
        }
        self.after_damage_received(dealer, target, result, props, card_source);
        self.relics_after_damage_received(target, result, props);
        // `CreatureCmd.Kill` comes last (`CreatureCmd.cs:431`). `TODO(4.7b1a)`: the game kills every
        // creature a hit reached after all their hooks ran; this resolves each death at once.
        if result.killed {
            self.resolve_death(target);
        }
        result
    }

    /// `Hook.BeforeDamageReceived` for the powers: Thorns hits the dealer of a powered attack on
    /// its owner for its stacks, as damage no modifier changes (`ThornsPower`,
    /// `Damage(dealer, Amount, Unpowered | SkipHurtAnim, owner)`). It fires before block, so a
    /// fully blocked hit still pays, and the original hit goes on whether or not the dealer
    /// died. `TODO(4.7c1)`: the class also fires for the Regent card Omnislice.
    fn before_damage_received(&mut self, dealer: Option<Slot>, target: Slot, props: ValueProp) {
        let Some(dealer) = dealer else {
            return;
        };
        let stacks = self.creature(target).power(id::THORNS);
        if self.powers.is_none() || stacks <= 0 || !props.is_powered() {
            return;
        }
        self.deal_damage(
            Some(target),
            dealer,
            f64::from(stacks),
            ValueProp::UNPOWERED,
            None,
        );
    }

    /// `Hook.ModifyHpLost`, the "BeforeOsty Late" pass, for the powers: Hardened Shell lets no more
    /// than its stacks of HP through in a turn (`HardenedShellPower.ModifyHpLostBeforeOstyLate`,
    /// `min(loss, Amount - damageReceivedThisTurn)`, kept in `PowerInstance::counter`). The whole
    /// BeforeOsty phase runs before the AfterOsty one, so it comes before the relics' pass and
    /// Slippery (`CreatureCmd.Damage`, `CreatureCmd.cs:288-291`). Unblockable and Unpowered losses
    /// are capped too: the class does not look at the props. A loss of 0 is left alone.
    fn powers_modify_hp_lost_before_osty_late(&self, target: Slot, amount: f64) -> f64 {
        if self.powers.is_none() || amount == 0.0 {
            return amount;
        }
        let Some(shell) = self.creature(target).power_instance(id::HARDENED_SHELL) else {
            return amount;
        };
        // The cap cannot go below 0 while the stacks only grow; clamp for the day they shrink.
        amount.min(f64::from((shell.amount - shell.counter).max(0)))
    }

    /// `Hook.ModifyHpLost`, after-Osty pass, for the powers: Slippery makes any loss of 1 or more
    /// exactly 1 for its owner (`SlipperyPower.ModifyHpLostAfterOsty`); a loss below 1 is left
    /// alone. It runs after the relics' pass and before Buffer's "Late" one.
    fn powers_modify_hp_lost_after_osty(&self, target: Slot, amount: f64) -> f64 {
        // `IntangiblePower.ModifyHpLostAfterOsty` does the same while the fight is in progress.
        let capped = self.creature(target).power(id::SLIPPERY) > 0
            || (self.creature(target).power(id::INTANGIBLE) > 0 && !self.over());
        if self.powers.is_none() || !capped || amount < 1.0 {
            return amount;
        }
        1.0
    }

    /// The "Late" pass of `Hook.ModifyHpLost` for the powers: Buffer sets its owner's HP loss to 0
    /// and loses a stack, but only when it changed the whole-number amount
    /// (`Hook.ModifyHpLost` compares the truncated values; `BufferPower.ModifyHpLostAfterOstyLate`,
    /// `AfterModifyingHpLostAfterOsty`). A hit that block or another modifier already took below 1
    /// does not spend it.
    fn powers_modify_hp_lost_late(&mut self, target: Slot, amount: f64) -> f64 {
        if self.powers.is_none() || self.creature(target).power(id::BUFFER) <= 0 {
            return amount;
        }
        if amount.trunc() == 0.0 {
            return amount;
        }
        self.apply_power_to(target, id::BUFFER, -1, None);
        0.0
    }

    /// Applies a power to the player as the game does (see `apply_power_to`), for a test, with no
    /// applier (a monster's move is its own applier, `apply_power_to`), unlike `Creature::apply_power`, which
    /// is a bare stack count.
    pub fn apply_player_power(&mut self, power: &str, amount: i32) {
        self.apply_power_to(Slot::Player, power, amount, None);
    }

    /// Applies a power to an enemy as the game does; see [`Combat::apply_player_power`].
    pub fn apply_enemy_power(&mut self, enemy: usize, power: &str, amount: i32) {
        self.apply_power_to(Slot::Enemy(enemy), power, amount, None);
    }

    /// `SurprisePower.AfterDeath` for its owner `dead`, while it still holds its powers:
    /// 1. The Fat Gremlin is created in slot `"fat"`, which rolls its HP first.
    /// 2. It gets a Heist of the gold the owner's Thievery stole, if any (`PowerCmd.Apply` ignores
    ///    an amount of 0). It is not in the fight yet, so nothing listens to the apply.
    /// 3. The Sneaky Gremlin is added in slot `"sneaky"`, then the Fat Gremlin.
    ///
    /// `GremlinMercNormal` has no slots, so both keep insertion order. `MarkGoldStolen` is
    /// [`Combat::gold_stolen`] being above 0, which run step 6.2 reads.
    fn surprise_after_death(&mut self, dead: usize) {
        let Some((mut fat, fat_slot)) =
            self.create_monster("FAT_GREMLIN", Some("fat".to_string()), &Flags::new())
        else {
            return;
        };
        let stolen = self.enemies[dead]
            .power_instance(id::THIEVERY)
            .map_or(0, |t| t.counter);
        if stolen > 0 {
            fat.apply_power(id::HEIST, stolen);
        }
        self.add_monster("SNEAKY_GREMLIN", Some("sneaky".to_string()), &Flags::new());
        self.insert_monster(fat, fat_slot);
    }

    /// `InfestedPower.AfterDeath`: four Wrigglers join the fight, one after the other, in the
    /// slots `wriggler1` to `wriggler4` (`PhrogParasiteElite.GetWrigglerSlotName`), each with
    /// `StartStunned` set before it is added so that it opens on `SPAWNED_MOVE`. Each is added
    /// whole (HP rolled on `niche`, setup, relics) before the next is created, so their HP picks
    /// follow in order. The class hides their nodes until the death animation ends; that is
    /// visual only.
    fn infested_after_death(&mut self) {
        let mut stunned = Flags::new();
        stunned.insert("StartStunned".to_string(), 1);
        for n in 1..=INFESTED_WRIGGLERS {
            self.add_monster("WRIGGLER", Some(format!("wriggler{n}")), &stunned);
        }
    }

    /// `Hook.BeforeDeath` for the powers, when enemy `dead` is about to die: a Heist on it hands its
    /// gold back as an extra reward (`HeistPower.BeforeDeath`). It runs for a kill only, never for
    /// `CreatureCmd.Escape`.
    pub(super) fn powers_before_enemy_death(&mut self, dead: usize) {
        if self.powers.is_none() {
            return;
        }
        let heist = self.enemies[dead].power(id::HEIST);
        if heist > 0 {
            self.gold_returned += heist as u32;
        }
    }

    /// `Hook.AfterDeath` for the powers, when enemy `dead` has died (`wasRemovalPrevented` is false
    /// for every enemy): Shrink or Constrict on any creature is removed if `dead` applied it
    /// (`ShrinkPower.AfterDeath`, `ConstrictPower.AfterDeath`).
    pub(super) fn powers_after_enemy_death(&mut self, dead: usize) {
        if self.powers.is_none() {
            return;
        }
        let slots: Vec<Slot> = std::iter::once(Slot::Player)
            .chain(self.enemy_order.clone().into_iter().map(Slot::Enemy))
            .collect();
        for slot in slots {
            self.creature_mut(slot).powers.retain(|p| {
                !((p.id == id::SHRINK || p.id == id::CONSTRICT) && p.applier == Some(dead))
            });
        }
        if self.enemies[dead].power(id::SURPRISE) > 0 {
            self.surprise_after_death(dead);
        }
        if self.enemies[dead].power(id::INFESTED) > 0 {
            self.infested_after_death();
        }
        if self.enemies[dead].power(id::STEAM_ERUPTION) > 0 {
            self.steam_eruption_after_death(dead);
        }
        // `RavenousPower.AfterDeath`: when another creature on its owner's side dies and the owner
        // is alive, the owner is stunned (it keeps the move it had announced) and gains its stacks
        // as Strength. A second death before the stunned turn changes nothing about the stun, but
        // the Strength comes again.
        for i in self.enemy_order.clone() {
            let stacks = self.enemies[i].power(id::RAVENOUS);
            if i == dead || stacks <= 0 || self.enemies[i].is_dead() {
                continue;
            }
            self.stun_monster(i);
            self.apply_power_to(Slot::Enemy(i), id::STRENGTH, stacks, Some(Slot::Enemy(i)));
        }
    }

    /// Whether `amount` of a power is a debuff (`PowerModel.GetTypeForAmount`): a negative amount of
    /// a counter that allows negatives is one, a negative amount of a debuff that does not is a
    /// buff, anything else is the power's own kind.
    pub(super) fn is_debuff_amount(&self, power: &str, amount: i32) -> bool {
        let Some(def) = self.powers.as_ref().and_then(|db| db.get(power).ok()) else {
            return false;
        };
        if def.stack_type == StackType::Counter && def.allow_negative && amount < 0 {
            return true;
        }
        if !def.allow_negative && def.kind == PowerKind::Debuff && amount < 0 {
            return false;
        }
        def.kind == PowerKind::Debuff
    }

    /// Adds stacks of a power (`PowerCmd.Apply` and `ModifyAmount`, `PowerCmd.cs:71-258`). A new
    /// debuff on the player skips its first duration tick. A power drops off at 0, or at 0 or
    /// below unless it allows negative stacks (`PowerModel.ShouldRemoveDueToAmount`). Without
    /// power data this is a plain stack count.
    pub(super) fn apply_power_to(
        &mut self,
        target: Slot,
        power: &str,
        amount: i32,
        applier: Option<Slot>,
    ) {
        self.apply_power_from(target, power, amount, applier, None);
    }

    /// [`Combat::apply_power_to`] for a power a card gives: `card_source` is the card's uid
    /// (`cardSource` of `PowerCmd.Apply`), which Unsettling Lamp follows. The hooks run in the
    /// game's order: `BeforePowerAmountChanged`, the amount the applier gives
    /// (`ModifyPowerAmountGiven`, only with an applier), the amount the target receives
    /// (`ModifyPowerAmountReceived`), then a temporary power applies its Strength
    /// (`TemporaryStrengthPower.BeforeApplied`, with the modified amount and the same applier and
    /// card), and last the stacks are added.
    pub(super) fn apply_power_from(
        &mut self,
        target: Slot,
        power: &str,
        amount: i32,
        applier: Option<Slot>,
        card_source: Option<u32>,
    ) {
        let Some(db) = self.powers.clone() else {
            self.creature_mut(target).apply_power(power, amount);
            return;
        };
        if amount == 0 || self.creature(target).is_dead() {
            return;
        }
        let def = db
            .get(power)
            .expect("`with_powers` checked every power a card applies");
        self.relics_before_power_amount_changed(target, power, amount, applier, card_source);
        let amount = if applier.is_some() {
            self.relics_modify_power_amount_given(power, amount, card_source)
        } else {
            amount
        };
        // Ruined Helmet doubles the first Strength its owner receives (`Hook.ModifyPowerAmountReceived`,
        // `PowerCmd.cs:131`), before the stacks are added.
        let amount = self.relics_modify_power_amount_received(target, power, amount);
        // `ArtifactPower.TryModifyPowerAmountReceived`: a debuff for its owner becomes 0 and, as
        // `AfterModifyingPowerAmountReceived`, Artifact loses one stack. With 0 `PowerCmd.Apply`
        // adds nothing and runs no `AfterApplied` or `AfterPowerAmountChanged`, a temporary
        // power applies 0 of its stat, and `ModifyAmount` on an existing instance adds 0
        // (`PowerCmd.cs:122-160`, `:219-258`). Every power in the data is visible
        // (`PowerModel.IsVisibleInternal`; only the player's Ambergris is not), which the rule
        // also asks for. `TODO(4.7c2)`: Ambergris.
        if self.creature(target).power(id::ARTIFACT) > 0 && self.is_debuff_amount(power, amount) {
            self.apply_power_from(target, id::ARTIFACT, -1, None, None);
            return;
        }
        if let Some((_, stat, sign)) = TEMPORARY_STATS.iter().find(|(p, _, _)| *p == power) {
            self.apply_power_from(target, stat, sign * amount, applier, card_source);
        }
        let mut created = false;
        let creature = self.creature_mut(target);
        if let Some(existing) = creature.power_instance_mut(power) {
            existing.amount += amount;
            let remove = if def.allow_negative {
                existing.amount == 0
            } else {
                existing.amount <= 0
            };
            if remove {
                creature.powers.retain(|p| p.id != power);
            }
        } else {
            creature.apply_power(power, amount);
            created = true;
            // `PowerCmd.Apply` sets `power.Applier` when it makes the instance; a later stack
            // keeps the first applier (`ModifyAmount` does not change it).
            if let Some(Slot::Enemy(i)) = applier {
                creature
                    .power_instance_mut(power)
                    .expect("just applied")
                    .applier = Some(i);
            }
            // `RitualPower.AfterApplied`: an enemy owner skips the turn end that follows the
            // application (`WasJustAppliedByEnemy`), kept in `counter`.
            if power == id::RITUAL && target != Slot::Player {
                creature
                    .power_instance_mut(power)
                    .expect("just applied")
                    .counter = 1;
            }
            if def.kind == PowerKind::Debuff && target == Slot::Player {
                creature
                    .power_instance_mut(power)
                    .expect("just applied")
                    .skip_next_tick = true;
            }
        }
        if power == id::JUGGLING {
            self.juggling_after_applied(target);
        }
        // `AfterApplied` runs once, when the instance is made, before `AfterPowerAmountChanged`.
        if created && power == id::TANGLED && target == Slot::Player {
            self.tangled_after_applied();
        }
        // `RingingPower.AfterApplied`: every card with no affliction is afflicted.
        if created && power == id::RINGING && target == Slot::Player {
            self.ringing_after_applied();
        }
        // `IllusionPower.AfterApplied`: its owner is a minion too, unless it already is one.
        if created && power == id::ILLUSION && self.creature(target).power(id::MINION) <= 0 {
            self.apply_power_from(target, id::MINION, 1, None, None);
        }
        self.after_power_amount_changed(power, amount, applier);
    }

    /// `Hook.AfterDamageReceived`, called for every hit unless it killed its target
    /// (`CreatureCmd.Damage`, `CreatureCmd.cs:402`), even a fully blocked one. Inferno hits every
    /// living enemy for its stacks, as damage no modifier changes, whenever its owner loses HP on
    /// its own side's turn (`InfernoPower.AfterDamageReceived`). Flame Barrier hits the dealer back
    /// for its stacks after a powered attack, blocked or not (`FlameBarrierPower`).
    fn after_damage_received(
        &mut self,
        dealer: Option<Slot>,
        target: Slot,
        result: DamageResult,
        props: ValueProp,
        card_source: Option<u32>,
    ) {
        if self.powers.is_none() || (result.killed && self.creature(target).is_dead()) {
            return;
        }
        self.rupture_after_damage_received(target, result, card_source);
        self.curl_up_after_damage_received(target, props, card_source);
        self.shriek_after_damage_received(target, result);
        self.asleep_after_damage_received(target, result);
        self.plow_after_damage_received(target, result);
        self.the_gambit_after_damage_received(target, result, props);
        // `HardenedShellPower.AfterDamageReceived`: the HP its owner lost counts against this
        // turn's cap (a fully blocked hit lost none).
        if let Some(shell) = self
            .creature_mut(target)
            .power_instance_mut(id::HARDENED_SHELL)
        {
            shell.counter += result.hp_lost as i32;
        }
        // `SlipperyPower.AfterDamageReceived`: an unblocked loss of 1 or more takes a stack.
        if result.hp_lost >= 1 && self.creature(target).power(id::SLIPPERY) > 0 {
            self.apply_power_to(target, id::SLIPPERY, -1, None);
        }
        let barrier = self.creature(target).power(id::FLAME_BARRIER);
        if let (Some(dealer), true, true) = (dealer, barrier > 0, props.is_powered()) {
            self.deal_damage(
                Some(target),
                dealer,
                f64::from(barrier),
                ValueProp::UNPOWERED,
                None,
            );
        }
        let owns_turn = target == Slot::Player && self.side == Side::Player;
        let stacks = self.creature(target).power(id::INFERNO);
        if result.hp_lost == 0 || !owns_turn || stacks == 0 {
            return;
        }
        for i in self.enemy_order.clone() {
            self.deal_damage(
                Some(target),
                Slot::Enemy(i),
                f64::from(stacks),
                ValueProp::UNPOWERED,
                None,
            );
        }
    }

    /// `Hook.BeforeSideTurnStart` for the player's side, before block is cleared
    /// (`CombatManager.cs:721`). Aggression moves up to its stacks of random Attacks from the
    /// discard pile to the hand and upgrades them (`AggressionPower.BeforeSideTurnStart`): one
    /// shuffle of every Attack in the discard pile with the `card_selection` stream, then the
    /// first ones. With a full hand a card stays in the discard pile (`CardPileCmd.Add`) but is
    /// upgraded all the same.
    pub(super) fn before_player_turn_start(&mut self) {
        let stacks = self.player.power(id::AGGRESSION);
        if self.powers.is_none() || stacks <= 0 {
            return;
        }
        let mut attacks: Vec<_> = self
            .discard
            .cards()
            .iter()
            .filter(|c| self.db.def(c.def).card_type == CardType::Attack)
            .copied()
            .collect();
        self.rngs.card_selection.unstable_shuffle(&mut attacks);
        attacks.truncate(stacks as usize);
        for card in attacks {
            let pos = self
                .discard
                .cards()
                .iter()
                .position(|c| c.uid == card.uid)
                .expect("picked from the discard pile");
            let moved = self.discard.remove_at(pos).expect("position is in range");
            if self.hand.len() < MAX_HAND {
                self.hand.push_bottom(moved);
            } else {
                self.discard.push_bottom(moved);
            }
            let upgradable = self.upgradable(&moved);
            let pile = if self.hand.cards().iter().any(|c| c.uid == moved.uid) {
                &mut self.hand
            } else {
                &mut self.discard
            };
            if let (true, Some(c)) = (
                upgradable,
                pile.cards_mut().iter_mut().find(|c| c.uid == moved.uid),
            ) {
                c.upgrade = 1;
            }
        }
    }

    /// Whether a creature's block is cleared at the start of its turn (`Hook.ShouldClearBlock`,
    /// `Hook.cs:2202`): Barricade and Blur keep their owner's (`BlurPower.ShouldClearBlock`).
    pub(super) fn should_clear_block(&self, slot: Slot) -> bool {
        let creature = self.creature(slot);
        self.powers.is_none()
            || (creature.power(id::BARRICADE) <= 0 && creature.power(id::BLUR) <= 0)
    }

    /// `Hook.AfterBlockCleared` for the player's side, after `AfterTurnStart` cleared its block or
    /// Barricade or Blur refused to (`CombatManager.cs:754-770`), on every turn including the first.
    /// Self-Forming Clay's power gives its stacks as unpowered block and removes itself
    /// (`SelfFormingClayPower.AfterBlockCleared`); Block Next Turn does the same.
    pub(super) fn after_block_cleared(&mut self) {
        if self.powers.is_none() {
            return;
        }
        // The game walks a list built before the first hook ran, in application order.
        let ids: Vec<String> = self.player.powers.iter().map(|p| p.id.clone()).collect();
        for power in ids {
            let stacks = self.player.power(&power);
            if stacks <= 0 {
                continue;
            }
            match power.as_str() {
                id::SELF_FORMING_CLAY | id::BLOCK_NEXT_TURN => {
                    // Block Next Turn is the same effect (`BlockNextTurnPower.AfterBlockCleared`).
                    self.gain_block_to(Slot::Player, stacks as u32, ValueProp::UNPOWERED, None);
                    self.player.powers.retain(|p| p.id != power);
                }
                _ => {}
            }
        }
    }

    /// The cards the hand draw gets from powers (`Hook.ModifyHandDraw`): Clarity adds one for its
    /// owner, once per power and not per stack (`ClarityPower.ModifyHandDraw`). Powers listen before
    /// relics.
    pub(super) fn powers_modify_hand_draw(&self, count: usize) -> usize {
        if self.powers.is_some() && self.player.power(id::CLARITY) > 0 {
            count + 1
        } else {
            count
        }
    }

    /// `Hook.AfterEnergyReset` for the powers (`Hook.cs:515`, before the relics): Radiance gives its
    /// `Energy` var and loses a stack (`RadiancePower.AfterEnergyReset`).
    pub(super) fn powers_after_energy_reset(&mut self) {
        let Some(db) = self.powers.clone() else {
            return;
        };
        if self.player.power(id::RADIANCE) > 0 {
            self.energy += db.var(id::RADIANCE, "Energy").expect("in data") as u32;
            self.apply_power_to(Slot::Player, id::RADIANCE, -1, None);
        }
    }

    /// `Hook.ShouldFlush` for the powers: Retain Hand keeps the whole hand
    /// (`RetainHandPower.ShouldFlush`). Every listener must agree for the hand to be flushed.
    pub(super) fn powers_should_flush(&self) -> bool {
        self.powers.is_none() || self.player.power(id::RETAIN_HAND) <= 0
    }

    /// The energy the player gets each turn: the base plus Pyre (`Hook.ModifyMaxEnergy`,
    /// `PyreStack.ModifyMaxEnergy`) and Friendship (`FriendshipPower.ModifyMaxEnergy`, the same
    /// kind of amount). Relics add to it too (Bread).
    pub fn max_energy(&self) -> u32 {
        let from_powers = if self.powers.is_some() {
            (self.player.power(id::PYRE) + self.player.power(id::FRIENDSHIP)).max(0) as u32
        } else {
            0
        };
        self.max_energy + from_powers + self.relics_max_energy_bonus()
    }

    /// Whether a draw happens (`Hook.ShouldDraw`): No Draw stops every draw but the hand draw at
    /// the start of the turn (`NoDrawPower.ShouldDraw`). Every listener must agree, powers before
    /// relics (`Hook.ShouldDraw`, `Hook.cs:2278`, which stops at the first that refuses).
    pub(super) fn should_draw(&self, from_hand_draw: bool) -> bool {
        let no_draw =
            !from_hand_draw && self.powers.is_some() && self.player.power(id::NO_DRAW) > 0;
        !no_draw && self.relics_should_draw(from_hand_draw)
    }

    /// `Hook.ShouldTakeExtraTurn` for the player's powers: Ambergris asks while it has stacks
    /// (`AmbergrisPower.ShouldTakeExtraTurn`).
    pub(super) fn powers_should_take_extra_turn(&self) -> bool {
        self.powers.is_some() && self.player.power(id::AMBERGRIS) > 0
    }

    /// `Hook.AfterTakingExtraTurn` for the player's powers: Ambergris loses one stack
    /// (`AmbergrisPower.AfterTakingExtraTurn`, `PowerCmd.Decrement`, which removes it at 0).
    pub(super) fn powers_after_taking_extra_turn(&mut self) {
        if self.powers.is_some() && self.player.power(id::AMBERGRIS) > 0 {
            self.apply_power_to(Slot::Player, id::AMBERGRIS, -1, None);
        }
    }

    /// `Hook.AfterSideTurnStart` for the player's side, after the hand is drawn and
    /// `AfterPlayerTurnStart` ran (`CombatManager.cs:783`). Demon Form gives its stacks as
    /// Strength; Plating loses a stack, except on the first turn; Blur loses one
    /// (`DemonFormPower`, `PlatingPower`, `BlurPower`).
    /// An enemy's Plating acts at its own side's boundaries: see `enemy_powers_after_side_turn_start`.
    pub(super) fn after_player_side_turn_start(&mut self) {
        if self.powers.is_none() {
            return;
        }
        let ids: Vec<String> = self.player.powers.iter().map(|p| p.id.clone()).collect();
        for power in ids {
            let stacks = self.player.power(&power);
            match power.as_str() {
                id::DEMON_FORM => self.apply_power_to(Slot::Player, id::STRENGTH, stacks, None),
                id::PLATING if self.turn != 1 => {
                    self.apply_power_to(Slot::Player, id::PLATING, -1, None)
                }
                // `BlurPower.AfterSideTurnStart`: one stack off, after the block was kept.
                id::BLUR => self.apply_power_to(Slot::Player, id::BLUR, -1, None),
                // `ClarityPower.AfterSideTurnStart`: one stack off.
                id::CLARITY => self.apply_power_to(Slot::Player, id::CLARITY, -1, None),
                _ => {}
            }
        }
    }

    /// `Hook.BeforeSideTurnEndEarly` for the player's side, after auto-play and before the hand is
    /// flushed (`CombatManager.cs:1559`): Plating gives its stacks as block that Dexterity and
    /// Frail leave alone (`PlatingPower.BeforeSideTurnEndEarly`).
    pub(super) fn before_player_turn_end_early(&mut self) {
        if self.powers.is_none() {
            return;
        }
        let ids: Vec<String> = self.player.powers.iter().map(|p| p.id.clone()).collect();
        for power in ids {
            let stacks = self.player.power(&power);
            match power.as_str() {
                id::PLATING if stacks > 0 => {
                    self.gain_block_to(Slot::Player, stacks as u32, ValueProp::UNPOWERED, None);
                }
                // `RegenPower.BeforeSideTurnEndEarly`: heal its stacks, then lose one.
                id::REGEN if stacks > 0 && !self.player.is_dead() => {
                    self.heal_player(stacks as u32);
                    self.apply_power_to(Slot::Player, id::REGEN, -1, None);
                }
                _ => {}
            }
        }
    }

    /// `Hook.AfterSideTurnEnd` for the player's side, once the hand is flushed
    /// (`CombatManager.cs:1774`), for each of the player's powers in the order they were applied:
    /// No Draw wears off (`NoDrawPower.AfterSideTurnEnd`), a Temporary Strength power gives its
    /// Strength back, and Dark Embrace draws for the Ethereal cards that were exhausted this turn
    /// (`DarkEmbracePower.AfterSideTurnEnd`). The order matters: Dark Embrace draws only if No Draw
    /// is already gone.
    pub(super) fn after_player_turn_end(&mut self) {
        if self.powers.is_none() {
            return;
        }
        // `SkittishPower.AfterSideTurnEnd`, for the side that is not its owner's: it may give block
        // again on the next player turn.
        for i in self.enemy_order.clone() {
            if let Some(skittish) = self.enemies[i].power_instance_mut(id::SKITTISH) {
                skittish.counter = 0;
            }
        }
        let ids: Vec<String> = self.player.powers.iter().map(|p| p.id.clone()).collect();
        for power in ids {
            if self.player.power_instance(&power).is_none() {
                continue;
            }
            match power.as_str() {
                id::NO_DRAW => self.player.powers.retain(|p| p.id != id::NO_DRAW),
                // `RitualPower.AfterSideTurnEnd`: Strength for its owner, who is the applier.
                id::RITUAL => {
                    let stacks = self.player.power(id::RITUAL);
                    self.apply_power_to(Slot::Player, id::STRENGTH, stacks, Some(Slot::Player));
                }
                // `ShrinkPower.AfterSideTurnEnd`: one stack off, unless it is infinite (negative).
                // `DuplicationPower.AfterSideTurnEnd` removes it.
                id::DUPLICATION => self.player.powers.retain(|p| p.id != id::DUPLICATION),
                id::SHRINK if self.player.power(id::SHRINK) > 0 => {
                    self.apply_power_to(Slot::Player, id::SHRINK, -1, None);
                }
                // `DemisePower.AfterSideTurnEnd`: its stacks as damage to its owner, past block.
                id::DEMISE => self.demise_hits(Slot::Player),
                // `RetainHandPower.AfterSideTurnEnd`: one stack off.
                id::RETAIN_HAND => self.apply_power_to(Slot::Player, id::RETAIN_HAND, -1, None),
                id::RAGE => self.player.powers.retain(|p| p.id != id::RAGE),
                // `TenderPower.AfterSideTurnEnd`: gives back one Strength and one Dexterity for
                // each card played this turn, whatever Artifact stopped of the drain, and starts
                // the count again.
                id::TENDER => self.tender_after_side_turn_end(),
                // `SmoggyPower.AfterSideTurnEnd`: the Smog goes, the power stays.
                id::SMOGGY => self.smoggy_after_side_turn_end(),
                // `TangledPower.AfterSideTurnEnd` removes it on its owner's side;
                // `AfterRemoved` clears every Entangled card.
                id::TANGLED => {
                    self.player.powers.retain(|p| p.id != id::TANGLED);
                    self.tangled_after_removed();
                }
                // `RingingPower.AfterSideTurnEnd` removes it on its owner's side;
                // `AfterRemoved` clears every Ringing card.
                id::RINGING => {
                    self.player.powers.retain(|p| p.id != id::RINGING);
                    self.ringing_after_removed();
                }
                // `ConstrictPower.AfterSideTurnEnd`: its stacks as unpowered damage to its owner,
                // from its owner, so block soaks it and Strength and Vulnerable do not touch it.
                id::CONSTRICT => {
                    let stacks = self.player.power(id::CONSTRICT);
                    self.deal_damage(
                        Some(Slot::Player),
                        Slot::Player,
                        f64::from(stacks),
                        ValueProp::UNPOWERED,
                        None,
                    );
                }
                // `OneTwoPunchPower.AfterSideTurnEnd` removes it on its owner's side.
                id::ONE_TWO_PUNCH => self.player.powers.retain(|p| p.id != id::ONE_TWO_PUNCH),
                id::JUGGLING => {
                    self.player
                        .power_instance_mut(id::JUGGLING)
                        .expect("checked")
                        .counter = 0;
                }
                id::DARK_EMBRACE => {
                    let instance = self
                        .player
                        .power_instance_mut(id::DARK_EMBRACE)
                        .expect("checked");
                    let owed = instance.amount * instance.counter;
                    instance.counter = 0;
                    if owed > 0 && !self.over() {
                        self.draw(owed as usize);
                    }
                }
                _ => {
                    if let Some((_, stat, sign)) =
                        TEMPORARY_STATS.iter().find(|(p, _, _)| *p == power)
                    {
                        self.end_temporary_stat_of(Slot::Player, &power, stat, *sign);
                    }
                }
            }
        }
    }

    /// Removes one temporary power and applies the opposite of its stat
    /// (`TemporaryStrengthPower.AfterSideTurnEnd`: remove first, then apply).
    fn end_temporary_stat_of(&mut self, slot: Slot, power: &str, stat: &str, sign: i32) {
        let stacks = self.creature(slot).power(power);
        if stacks == 0 {
            return;
        }
        self.creature_mut(slot).powers.retain(|p| p.id != power);
        self.apply_power_to(slot, stat, -sign * stacks, None);
    }

    /// Ends the temporary Strength and Dexterity powers of one side's creatures at its turn end.
    fn end_temporary_stats(&mut self, side: Side) {
        let slots: Vec<Slot> = match side {
            Side::Player => vec![Slot::Player],
            Side::Enemy => self
                .enemy_order
                .clone()
                .into_iter()
                .map(Slot::Enemy)
                .collect(),
        };
        for slot in slots {
            for (power, stat, sign) in TEMPORARY_STATS {
                self.end_temporary_stat_of(slot, power, stat, sign);
            }
        }
    }

    /// `Hook.AfterPlayerTurnStart`, after the hand is drawn (`CombatManager.cs:926`). Crimson
    /// Mantle and Inferno hurt their owner first; Mantle then gives its stacks as block that
    /// Dexterity and Frail leave alone (`CrimsonMantlePower`, `InfernoPower.AfterPlayerTurnStart`).
    pub(super) fn after_player_turn_start(&mut self) {
        if self.powers.is_none() {
            return;
        }
        // The game walks a list built before the first hook ran.
        let ids: Vec<String> = self.player.powers.iter().map(|p| p.id.clone()).collect();
        for power in ids {
            let Some(instance) = self.player.power_instance(&power) else {
                continue;
            };
            let (stacks, self_damage) = (instance.amount, instance.self_damage);
            match power.as_str() {
                id::CRIMSON_MANTLE => {
                    self.deal_damage(
                        Some(Slot::Player),
                        Slot::Player,
                        f64::from(self_damage),
                        SELF_DAMAGE,
                        None,
                    );
                    self.gain_block_to(Slot::Player, stacks as u32, ValueProp::UNPOWERED, None);
                }
                id::INFERNO => {
                    self.deal_damage(
                        Some(Slot::Player),
                        Slot::Player,
                        f64::from(self_damage),
                        SELF_DAMAGE,
                        None,
                    );
                }
                _ => {}
            }
        }
    }

    /// `Hook.AfterSideTurnEnd` for the enemy side: Vulnerable, Weak and Frail lose one stack and
    /// are gone at 0 (`PowerCmd.TickDownDuration`, `PowerCmd.cs:194-204`), wherever they sit, but a
    /// debuff put on the player this turn skips this one tick.
    pub(super) fn after_enemy_turn_end(&mut self) {
        if self.powers.is_none() {
            return;
        }
        self.player.powers.retain(|p| p.id != id::FLAME_BARRIER);
        self.end_temporary_stats(Side::Enemy);
        self.enemy_powers_after_side_turn_end();
        let slots: Vec<Slot> = std::iter::once(Slot::Player)
            .chain(self.enemy_order.clone().into_iter().map(Slot::Enemy))
            .collect();
        for slot in slots {
            let creature = self.creature_mut(slot);
            for power in DECREMENTING_BUFFS {
                let Some(p) = creature.power_instance_mut(power) else {
                    continue;
                };
                p.amount -= 1;
                if p.amount <= 0 {
                    creature.powers.retain(|q| q.id != power);
                }
            }
            for power in TICKING_DEBUFFS {
                let Some(p) = creature.power_instance_mut(power) else {
                    continue;
                };
                if p.skip_next_tick {
                    p.skip_next_tick = false;
                } else {
                    p.amount -= 1;
                    if p.amount <= 0 {
                        creature.powers.retain(|q| q.id != power);
                    }
                }
            }
        }
    }

    /// What Demise does at its owner's side turn end: its stacks as `Unblockable | Unpowered`
    /// damage with no dealer (`DemisePower.AfterSideTurnEnd`). It never loses a stack.
    fn demise_hits(&mut self, owner: Slot) {
        let stacks = self.creature(owner).power(id::DEMISE);
        self.deal_damage(
            None,
            owner,
            f64::from(stacks),
            ValueProp::UNBLOCKABLE | ValueProp::UNPOWERED,
            None,
        );
    }

    /// `Hook.BeforeSideTurnStart` for the player's side, enemy owners: Plating gives them its
    /// stacks as block (`ValueProp.Unpowered`) while the round is 1 or less, so an enemy that
    /// starts with Plating starts the fight with block (`PlatingPower.BeforeSideTurnStart`). An
    /// extra turn in round 1 runs it again, as the game does: nothing checks the turn number.
    ///
    /// Every Hardened Shell is reset here too: its `BeforeSideTurnStart` does not look at the side
    /// (`HardenedShellPower.BeforeSideTurnStart`), so it runs at both sides' starts and in every
    /// round, extra turns included.
    pub(super) fn enemy_powers_before_player_turn_start(&mut self) {
        self.reset_hardened_shells();
        if self.powers.is_none() || self.round > 1 {
            return;
        }
        for i in self.enemy_order.clone() {
            // `AsleepPower.BeforeSideTurnEndVeryEarly`, which runs before every `Early` hook: on
            // the turn its last stack goes, the owner's Plating is removed before it can give block.
            if self.enemies[i].power(id::ASLEEP) == 1 {
                self.enemies[i].powers.retain(|p| p.id != id::PLATING);
            }
            let stacks = self.enemies[i].power(id::PLATING);
            if stacks > 0 && !self.enemies[i].is_dead() {
                self.gain_block_to(Slot::Enemy(i), stacks as u32, ValueProp::UNPOWERED, None);
            }
        }
    }

    /// `SkittishPower.AfterAttack`, for an attack the player's card just finished: each Skittish
    /// owner that is alive and has not gained block this turn gains its stacks as `Unpowered`
    /// block when the **first** damage result the attack gave it took HP (`first_hp_lost`, one entry
    /// per enemy hit, in hit order). A later hit changes nothing, and a first hit that block
    /// swallowed leaves the power ready for the next attack. The class asks for `Move` damage from a
    /// card, which `Combat::attack` always is.
    pub(super) fn skittish_after_card_attack(&mut self, first_hp_lost: &[(usize, u32)]) {
        if self.powers.is_none() {
            return;
        }
        for i in self.enemy_order.clone() {
            let Some(&(_, lost)) = first_hp_lost.iter().find(|(j, _)| *j == i) else {
                continue;
            };
            if lost == 0 || self.enemies[i].is_dead() {
                continue;
            }
            let Some(skittish) = self.enemies[i].power_instance_mut(id::SKITTISH) else {
                continue;
            };
            if skittish.counter != 0 {
                continue;
            }
            skittish.counter = 1;
            let stacks = skittish.amount.max(0) as u32;
            self.gain_block_to(Slot::Enemy(i), stacks, ValueProp::UNPOWERED, None);
        }
    }

    /// `ShriekPower.AfterDamageReceived`: once a hit that took HP leaves its owner at or under its
    /// stacks, the owner is stunned into `TERROR_MOVE` (`CreatureCmd.Stun(owner, ...)`, the move
    /// it had announced is skipped) and the power is gone. It reads the HP after the loss, from any
    /// dealer, and never fires on the hit that kills (`after_damage_received` is not reached then).
    fn shriek_after_damage_received(&mut self, target: Slot, result: DamageResult) {
        let Slot::Enemy(i) = target else {
            return;
        };
        let Some(shriek) = self.enemies[i].power_instance(id::SHRIEK) else {
            return;
        };
        if result.hp_lost == 0 || i64::from(self.enemies[i].hp) > i64::from(shriek.amount) {
            return;
        }
        self.stun_monster_into(i, Some("TERROR_MOVE"));
        self.enemies[i].powers.retain(|p| p.id != id::SHRIEK);
    }

    /// `AsleepPower.AfterDamageReceived`: a hit that took HP from its owner removes the owner's
    /// Plating, stuns it into `SLASH_MOVE` (`WakeUpMove` only sets `IsAwake`) and removes Asleep.
    /// A hit that block absorbed does nothing.
    fn asleep_after_damage_received(&mut self, target: Slot, result: DamageResult) {
        let Slot::Enemy(i) = target else {
            return;
        };
        if result.hp_lost == 0 || self.enemies[i].power(id::ASLEEP) <= 0 {
            return;
        }
        self.enemies[i].powers.retain(|p| p.id != id::PLATING);
        self.stun_monster_into(i, Some("SLASH_MOVE"));
        self.enemies[i].powers.retain(|p| p.id != id::ASLEEP);
    }

    /// `SteamEruptionPower.AfterDeath` for its owner `dead`, the Waterfall Giant
    /// (`WaterfallGiant.TriggerAboutToBlowState`): max and current HP become 999999999 and its move
    /// is forced to ABOUT_TO_BLOW_MOVE, even from a move it was performing
    /// (`SetMoveImmediate(forceTransition: true)`). `Combat::enemy_leaves_room` then keeps it in the
    /// room with this power (`ShouldCreatureBeRemovedFromCombatAfterDeath`,
    /// `ShouldPowerBeRemovedAfterOwnerDeath`).
    fn steam_eruption_after_death(&mut self, dead: usize) {
        let giant = &mut self.enemies[dead];
        giant.max_hp = ABOUT_TO_BLOW_HP;
        giant.hp = ABOUT_TO_BLOW_HP;
        self.force_monster_state(dead, "ABOUT_TO_BLOW_MOVE");
    }

    /// `PlowPower.AfterDamageReceived`: unblocked damage that leaves its owner at or below the
    /// power's amount removes every Temporary Strength power and then Strength, stuns the owner and
    /// removes Plow. Ceremonial Beast's stun names BEAST_CRY_MOVE as the move that follows
    /// (`ceremonialBeast.BeastCryState.StateId`); any other owner is stunned into the move it had
    /// announced (`CreatureCmd.Stun(owner)`). A lethal hit never gets here.
    fn plow_after_damage_received(&mut self, target: Slot, result: DamageResult) {
        let Slot::Enemy(i) = target else {
            return;
        };
        let plow = self.enemies[i].power(id::PLOW);
        if plow <= 0 || result.hp_lost == 0 || i64::from(self.enemies[i].hp) > i64::from(plow) {
            return;
        }
        self.enemies[i].powers.retain(|p| {
            let temporary_strength = TEMPORARY_STATS
                .iter()
                .any(|(t, stat, _)| *t == p.id && *stat == id::STRENGTH);
            !temporary_strength && p.id != id::STRENGTH
        });
        let beast = self.monster_id(i) == Some("CEREMONIAL_BEAST");
        if beast {
            self.stun_monster_into(i, Some("BEAST_CRY_MOVE"));
        } else {
            self.stun_monster(i);
        }
        self.enemies[i].powers.retain(|p| p.id != id::PLOW);
    }

    /// `TheGambitPower.AfterDamageReceived`: a powered attack that gets through the owner's block
    /// removes the power and kills the owner (`CreatureCmd.Kill`, so Fairy in a Bottle and Lizard
    /// Tail still get their say in `resolve_death`). A lethal hit never gets here.
    fn the_gambit_after_damage_received(
        &mut self,
        target: Slot,
        result: DamageResult,
        props: ValueProp,
    ) {
        if target != Slot::Player
            || !props.is_powered()
            || result.hp_lost == 0
            || self.player.power(id::THE_GAMBIT) <= 0
        {
            return;
        }
        self.player.powers.retain(|p| p.id != id::THE_GAMBIT);
        self.player.hp = 0;
        self.resolve_death(Slot::Player);
    }

    /// `Hook.BeforeSideTurnStart` for the enemy side, after its block was cleared
    /// (`CombatManager.StartTurn`, `CombatManager.cs:719-721`): Hardened Shell's count of the HP
    /// its owner lost starts again.
    pub(super) fn enemy_powers_before_side_turn_start(&mut self) {
        self.reset_hardened_shells();
    }

    /// `HardenedShellPower.BeforeSideTurnStart`: every holder's HP-lost-this-turn count goes to 0.
    fn reset_hardened_shells(&mut self) {
        if self.powers.is_none() {
            return;
        }
        let slots: Vec<Slot> = std::iter::once(Slot::Player)
            .chain(self.enemy_order.clone().into_iter().map(Slot::Enemy))
            .collect();
        for slot in slots {
            if let Some(shell) = self
                .creature_mut(slot)
                .power_instance_mut(id::HARDENED_SHELL)
            {
                shell.counter = 0;
            }
        }
    }

    /// `Hook.AfterSideTurnStart` for the enemy side, after its block was cleared
    /// (`CombatManager.cs:760-775`): Slow forgets the cards counted so far
    /// (`SlowPower.AfterSideTurnStart`, its owner's side only, every round), and Plating loses
    /// `Decrement` stacks, the player count, which is 1 in a one-player run, except in round 1
    /// (`PlatingPower.AfterSideTurnStart`).
    pub(super) fn enemy_powers_after_side_turn_start(&mut self) {
        if self.powers.is_none() {
            return;
        }
        for i in self.enemy_order.clone() {
            if let Some(slow) = self.enemies[i].power_instance_mut(id::SLOW) {
                slow.counter = 0;
            }
        }
        if self.round == 1 {
            return;
        }
        for i in self.enemy_order.clone() {
            if self.enemies[i].power(id::PLATING) > 0 && !self.enemies[i].is_dead() {
                self.apply_power_to(Slot::Enemy(i), id::PLATING, -1, None);
            }
        }
    }

    /// `Hook.BeforeSideTurnEnd` (the early pass) for the enemy side, once every monster has moved:
    /// Plating gives its owner its stacks as `Unpowered` block, so Frail and Dexterity-like
    /// modifiers leave it alone, and the block stays through the player's turn
    /// (`PlatingPower.BeforeSideTurnEndEarly`).
    pub(super) fn enemy_powers_before_side_turn_end_early(&mut self) {
        if self.powers.is_none() {
            return;
        }
        for i in self.enemy_order.clone() {
            // `AsleepPower.BeforeSideTurnEndVeryEarly`, which runs before every `Early` hook: on
            // the turn its last stack goes, the owner's Plating is removed before it can give block.
            if self.enemies[i].power(id::ASLEEP) == 1 {
                self.enemies[i].powers.retain(|p| p.id != id::PLATING);
            }
            let stacks = self.enemies[i].power(id::PLATING);
            if stacks > 0 && !self.enemies[i].is_dead() {
                self.gain_block_to(Slot::Enemy(i), stacks as u32, ValueProp::UNPOWERED, None);
            }
        }
    }

    /// `AfterSideTurnEnd` of the powers the enemies own, each enemy's in application order. Shrink
    /// loses a stack, Demise hurts its owner, and Ritual gives its owner Strength, except at the first turn end after an enemy applied it
    /// (`RitualPower`: `WasJustAppliedByEnemy`, kept in `PowerInstance::counter`).
    fn enemy_powers_after_side_turn_end(&mut self) {
        for i in self.enemy_order.clone() {
            let slot = Slot::Enemy(i);
            let ids: Vec<String> = self.enemies[i]
                .powers
                .iter()
                .map(|p| p.id.clone())
                .collect();
            for power in ids {
                if self.creature(slot).is_dead() {
                    break;
                }
                let Some(instance) = self.creature(slot).power_instance(&power) else {
                    continue;
                };
                let stacks = instance.amount;
                if power == id::SHRINK && stacks > 0 {
                    self.apply_power_to(slot, id::SHRINK, -1, None);
                } else if power == id::DEMISE {
                    self.demise_hits(slot);
                } else if power == id::ASLEEP {
                    // `AsleepPower.AfterSideTurnEnd`: `PowerCmd.Decrement`; at 0 `WakeUpMove` only
                    // sets `IsAwake`.
                    self.apply_power_to(slot, id::ASLEEP, -1, None);
                } else if power == id::TERRITORIAL {
                    // `TerritorialPower.AfterSideTurnEnd`: its owner gains its stacks as Strength.
                    self.apply_power_to(slot, id::STRENGTH, stacks, Some(slot));
                } else if power == id::RITUAL {
                    if instance.counter != 0 {
                        self.creature_mut(slot)
                            .power_instance_mut(&power)
                            .expect("checked")
                            .counter = 0;
                    } else {
                        self.apply_power_to(slot, id::STRENGTH, stacks, Some(slot));
                    }
                }
            }
        }
    }
}

impl Combat {
    /// `TenderPower.AfterSideTurnEnd` for the player's side: `_cardsPlayedThisTurn` Strength and
    /// Dexterity back (silent), then the count is 0. The applier is the monster that gave it.
    fn tender_after_side_turn_end(&mut self) {
        let Some(tender) = self.player.power_instance_mut(id::TENDER) else {
            return;
        };
        let (played, applier) = (tender.counter, tender.applier);
        tender.counter = 0;
        let applier = applier.map(Slot::Enemy);
        self.apply_power_to(Slot::Player, id::STRENGTH, played, applier);
        self.apply_power_to(Slot::Player, id::DEXTERITY, played, applier);
    }

    /// `TenderPower.AfterCardPlayed`: each card its owner plays counts and drains one Strength and
    /// one Dexterity (silent, from the monster that applied it).
    pub(super) fn tender_after_card_played(&mut self) {
        let Some(tender) = self.player.power_instance_mut(id::TENDER) else {
            return;
        };
        tender.counter += 1;
        let applier = tender.applier.map(Slot::Enemy);
        self.apply_power_to(Slot::Player, id::STRENGTH, -1, applier);
        self.apply_power_to(Slot::Player, id::DEXTERITY, -1, applier);
    }
}

impl Combat {
    /// `CurlUpPower.AfterDamageReceived`: a powered attack from a card on the power's owner makes it
    /// remember that card, unless it already remembers another one. The uid is kept plus one in
    /// `PowerInstance::counter`, so 0 means none.
    fn curl_up_after_damage_received(
        &mut self,
        target: Slot,
        props: ValueProp,
        card_source: Option<u32>,
    ) {
        let (Some(uid), true) = (card_source, props.is_powered()) else {
            return;
        };
        let Some(curl) = self.creature_mut(target).power_instance_mut(id::CURL_UP) else {
            return;
        };
        let mark = uid as i32 + 1;
        if curl.counter == 0 || curl.counter == mark {
            curl.counter = mark;
        }
    }

    /// `CurlUpPower.AfterCardPlayed`: once the card it remembers has been played, its owner gains
    /// `Amount` Unpowered block and the power removes itself (the Louse's `Curled` flag only
    /// drives its animation).
    pub(super) fn curl_up_after_card_played(&mut self, card: &crate::card::CardInstance) {
        let mark = card.uid as i32 + 1;
        for i in self.enemy_order.clone() {
            let Some(curl) = self.enemies[i].power_instance_mut(id::CURL_UP) else {
                continue;
            };
            if curl.counter != mark {
                continue;
            }
            let block = curl.amount.max(0) as u32;
            curl.counter = 0;
            self.gain_block_to(Slot::Enemy(i), block, ValueProp::UNPOWERED, None);
            self.enemies[i].powers.retain(|p| p.id != id::CURL_UP);
        }
    }
}
