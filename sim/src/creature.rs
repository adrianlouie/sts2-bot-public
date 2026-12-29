//! A creature in a fight: the player or one enemy, with HP, block and power stacks.
//!
//! Sits under `combat`: card effects (`effect`) change creatures only through these methods, so
//! the order "block first, then HP" lives in one place. Powers are held in application order
//! (`power`); what they do lives in `combat`, keyed by id (step 4.3a).

use crate::power::PowerInstance;

/// What one hit did to a creature (`DamageResult`, `CreatureCmd.Damage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageResult {
    /// Damage soaked up by block.
    pub blocked: u32,
    /// HP actually lost.
    pub hp_lost: u32,
    /// True if this hit took the creature to 0 HP.
    pub killed: bool,
}

/// One creature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Creature {
    /// Current HP; 0 means dead.
    pub hp: u32,
    /// Maximum HP.
    pub max_hp: u32,
    /// Block; the player's is cleared at the start of the player's turn, an enemy's at the start
    /// of its own.
    pub block: u32,
    /// The powers in the order they were applied, which is the order the game runs their hooks
    /// (`CombatState.IterateHookListeners`). A power at 0 stacks is removed.
    pub powers: Vec<PowerInstance>,
}

impl Creature {
    /// A creature at full HP with no block and no powers.
    pub fn new(max_hp: u32) -> Self {
        Creature {
            hp: max_hp,
            max_hp,
            block: 0,
            powers: Vec::new(),
        }
    }

    /// True once HP is 0.
    pub fn is_dead(&self) -> bool {
        self.hp == 0
    }

    /// Adds exactly this much block (`Creature.GainBlockInternal`). Dexterity and Frail change the
    /// amount first, in `Combat::gain_block_to` (`Hook.ModifyBlock`).
    pub fn gain_block(&mut self, amount: u32) {
        self.block = self.block.saturating_add(amount);
    }

    /// Deals a whole number of damage: block soaks it up first, the rest takes HP
    /// (`CreatureCmd.Damage`, `CreatureCmd.cs:283-292`). Dead creatures take nothing.
    pub fn take_damage(&mut self, amount: u32) -> DamageResult {
        self.take_hit(f64::from(amount), false)
    }

    /// Deals modified damage, which can have a fraction (7 Vulnerable is 10.5). The game keeps it as
    /// a decimal and truncates twice: the block removed is `(int)min(block, damage)`
    /// (`Creature.DamageBlockInternal`, `Creature.cs:431-436`) and the HP lost is
    /// `(int)(damage - blocked)` (`Creature.LoseHpInternal`, `Creature.cs:446-458`), so 10.5 into
    /// 10 block takes all 10 and loses no HP. Unblockable damage skips block. Dead creatures take
    /// nothing.
    pub fn take_hit(&mut self, amount: f64, unblockable: bool) -> DamageResult {
        if self.is_dead() {
            return DamageResult {
                blocked: 0,
                hp_lost: 0,
                killed: false,
            };
        }
        let soaked = self.absorb_block(amount, unblockable);
        let mut result = self.lose_hp_decimal((amount - soaked).max(0.0));
        result.blocked = soaked as u32;
        result
    }

    /// The block half of a hit (`Creature.DamageBlockInternal`, `Creature.cs:431-436`): removes
    /// `(int)min(block, damage)` block (none when unblockable) and returns the damage it soaked up,
    /// which keeps its fraction. The HP half is [`Creature::lose_hp_decimal`]; the two are apart
    /// because relics modify the HP loss between them (`Hook.ModifyHpLost`).
    pub fn absorb_block(&mut self, amount: f64, unblockable: bool) -> f64 {
        let soaked = if unblockable {
            0.0
        } else {
            amount.min(f64::from(self.block))
        };
        self.block -= soaked as u32;
        soaked
    }

    /// The HP half of a hit (`Creature.LoseHpInternal`, `Creature.cs:446-458`): loses the whole
    /// part of `amount` (never below 0), capped at the HP left. `blocked` in the result is 0; the
    /// caller that soaked block up sets it. A dead creature loses nothing.
    pub fn lose_hp_decimal(&mut self, amount: f64) -> DamageResult {
        if self.is_dead() {
            return DamageResult {
                blocked: 0,
                hp_lost: 0,
                killed: false,
            };
        }
        let hp_lost = (amount.max(0.0) as u32).min(self.hp);
        self.hp -= hp_lost;
        DamageResult {
            blocked: 0,
            hp_lost,
            killed: self.hp == 0,
        }
    }

    /// Loses HP directly, ignoring block (`CreatureCmd.LoseHp`, as Bloodletting does).
    pub fn lose_hp(&mut self, amount: u32) -> u32 {
        let lost = amount.min(self.hp);
        self.hp -= lost;
        lost
    }

    /// Heals up to max HP and returns how much was restored (`CreatureCmd.Heal`).
    pub fn heal(&mut self, amount: u32) -> u32 {
        let healed = amount.min(self.max_hp - self.hp);
        self.hp += healed;
        healed
    }

    /// Raises max HP and current HP by the same amount (`CreatureCmd.GainMaxHp`, Feed).
    pub fn gain_max_hp(&mut self, amount: u32) {
        self.max_hp += amount;
        self.hp += amount;
    }

    /// Adds power stacks, creating the power at the end of the list if it is new, and drops it at
    /// 0. This is the low level used by fixtures: it does not know which powers may go negative
    /// (`PowerModel.AllowNegative`), so `Combat` applies powers through the data instead.
    pub fn apply_power(&mut self, power: &str, amount: i32) {
        match self.powers.iter().position(|p| p.id == power) {
            Some(i) => {
                self.powers[i].amount += amount;
                if self.powers[i].amount == 0 {
                    self.powers.remove(i);
                }
            }
            None if amount != 0 => self.powers.push(PowerInstance {
                id: power.to_string(),
                amount,
                skip_next_tick: false,
                self_damage: 0,
                counter: 0,
                pending_strength: Default::default(),
                applier: None,
            }),
            None => {}
        }
    }

    /// Stacks of a power, 0 if absent.
    pub fn power(&self, power: &str) -> i32 {
        self.power_instance(power).map_or(0, |p| p.amount)
    }

    /// The power itself, if the creature has it.
    pub fn power_instance(&self, power: &str) -> Option<&PowerInstance> {
        self.powers.iter().find(|p| p.id == power)
    }

    /// The power itself, mutably.
    pub fn power_instance_mut(&mut self, power: &str) -> Option<&mut PowerInstance> {
        self.powers.iter_mut().find(|p| p.id == power)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_goes_through_block_before_hp() {
        let mut c = Creature::new(50);
        c.gain_block(5);
        let r = c.take_damage(8);
        assert_eq!(
            r,
            DamageResult {
                blocked: 5,
                hp_lost: 3,
                killed: false
            }
        );
        assert_eq!((c.hp, c.block), (47, 0));
    }

    #[test]
    fn damage_fully_blocked_loses_no_hp() {
        let mut c = Creature::new(50);
        c.gain_block(10);
        let r = c.take_damage(6);
        assert_eq!((r.blocked, r.hp_lost), (6, 0));
        assert_eq!((c.hp, c.block), (50, 4));
    }

    #[test]
    fn lethal_damage_kills_and_overkill_is_not_counted() {
        let mut c = Creature::new(4);
        let r = c.take_damage(9);
        assert_eq!(r.hp_lost, 4);
        assert!(r.killed && c.is_dead());
        assert_eq!(c.take_damage(5).hp_lost, 0, "the dead take nothing");
        assert!(!c.take_damage(5).killed, "a corpse is not killed twice");
    }

    #[test]
    fn fractional_damage_truncates_the_block_taken_and_the_hp_lost() {
        let mut c = Creature::new(50);
        c.gain_block(10);
        let r = c.take_hit(10.5, false);
        assert_eq!((r.blocked, r.hp_lost, c.block, c.hp), (10, 0, 0, 50));
        let mut c = Creature::new(50);
        c.gain_block(3);
        let r = c.take_hit(10.5, false);
        assert_eq!((r.blocked, r.hp_lost, c.hp), (3, 7, 43));
        let mut c = Creature::new(50);
        c.gain_block(20);
        let r = c.take_hit(4.5, false);
        assert_eq!(
            (r.blocked, c.block),
            (4, 16),
            "block loses the truncated part"
        );
    }

    #[test]
    fn unblockable_damage_skips_block() {
        let mut c = Creature::new(50);
        c.gain_block(10);
        assert_eq!(c.take_hit(6.0, true).hp_lost, 6);
        assert_eq!(c.block, 10);
    }

    #[test]
    fn lose_hp_ignores_block() {
        let mut c = Creature::new(20);
        c.gain_block(10);
        assert_eq!(c.lose_hp(3), 3);
        assert_eq!((c.hp, c.block), (17, 10));
    }

    #[test]
    fn heal_stops_at_max_hp_and_max_hp_gain_raises_both() {
        let mut c = Creature::new(20);
        c.lose_hp(5);
        assert_eq!(c.heal(10), 5);
        assert_eq!(c.hp, 20);
        c.gain_max_hp(3);
        assert_eq!((c.hp, c.max_hp), (23, 23));
    }

    #[test]
    fn power_stacks_add_and_vanish_at_zero() {
        let mut c = Creature::new(20);
        c.apply_power("VulnerablePower", 2);
        c.apply_power("VulnerablePower", 1);
        assert_eq!(c.power("VulnerablePower"), 3);
        c.apply_power("VulnerablePower", -3);
        assert!(c.powers.is_empty());
        assert_eq!(c.power("VulnerablePower"), 0);
    }

    #[test]
    fn power_stacks_keep_application_order() {
        let mut c = Creature::new(20);
        c.apply_power("B_POWER", 1);
        c.apply_power("A_POWER", 1);
        c.apply_power("B_POWER", 2);
        let ids: Vec<&str> = c.powers.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            ["B_POWER", "A_POWER"],
            "hook order is application order"
        );
        c.apply_power("B_POWER", -3);
        c.apply_power("B_POWER", 1);
        let ids: Vec<&str> = c.powers.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            ["A_POWER", "B_POWER"],
            "a re-applied power goes to the end"
        );
    }
}
