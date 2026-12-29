//! Monsters in a fight: fielding them, rolling their moves, performing them on the enemy side and
//! showing their intents.
//!
//! Part of `combat`. A monster's data and graph come from [`crate::monster`], what its moves do
//! from `sim/effects/monsters.toml` ([`crate::monster::MonsterEffectDb`]). Everything here follows
//! `CombatManager` and `MonsterModel`: the first move is rolled when the creature is added, every
//! later one when a player turn starts (not an extra turn), and the enemy side performs each
//! living monster's move in slot order, checking for a win after each. A monster can join the
//! fight mid-way (`add_monster`) and leaves it when it dies (`enemy_leaves_room`), except under
//! Illusion, which revives it.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use super::hooks::{ValueProp, id};
use super::{Combat, Side, Slot};
use crate::creature::Creature;
use crate::monster::{
    CardDest, Flags, Intent, IntentKind, MonsterCond, MonsterDb, MonsterDbError, MonsterDef,
    MonsterEffectDb, MonsterOp, MonsterStatus, MoveError, MoveMachine, PowerTarget, ProgramEnv,
    REVIVE, STUNNED,
};

/// `TwoTailedRat._callForBackupLimit`: the most calls for backup a fight allows.
const CALL_FOR_BACKUP_LIMIT: i32 = 3;
/// `TwoTailedRat._callForBackupMoveId`: the move other rats wait out before summoning.
const CALL_FOR_BACKUP_MOVE: &str = "CALL_FOR_BACKUP_MOVE";

/// One monster an encounter fields (`EncounterModel.GenerateMonsters`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonsterSpawn {
    /// The monster id, e.g. `NIBBIT`.
    pub id: String,
    /// `Monster.IsFront`, which the encounter sets for the front slot (`NibbitsNormal`).
    pub front: bool,
    /// `Monster.IsAlone`, which the encounter sets for a monster fielded by itself
    /// (`NibbitsWeak`).
    pub alone: bool,
    /// The other properties the encounter sets on the monster before the fight
    /// (`InkletsNormal`'s `MiddleInklet`, `CorpseSlug.StarterMoveIdx`,
    /// `PunchConstruct.StartsWithFastPunch` and `StartingHpReduction`), by the name the monster's
    /// `flags` in `monsters.toml` declares. One left unset is 0.
    pub flags: Flags,
    /// The encounter slot it stands in (`Creature.SlotName`), which orders `Enemies`.
    pub slot: Option<String>,
    /// The HP the game already rolled, from a live snapshot (`replay`): used as given, without a
    /// draw on `niche`, whose recorded state is already past this roll. `None` rolls it here.
    pub hp: Option<u32>,
}

impl MonsterSpawn {
    /// A monster with no encounter flags.
    pub fn new(id: &str) -> Self {
        MonsterSpawn {
            id: id.to_string(),
            front: false,
            alone: false,
            flags: Flags::new(),
            slot: None,
            hp: None,
        }
    }

    /// The same monster in a named encounter slot (`FogmogNormal`'s `"fogmog"`). The slot's place
    /// in `Combat::with_encounter_slots` decides where it stands among the enemies.
    pub fn in_slot(mut self, slot: &str) -> Self {
        self.slot = Some(slot.to_string());
        self
    }

    /// The same monster with an encounter-set property (`flag` must be one its `monsters.toml`
    /// entry declares, or `Combat::with_monsters` refuses the fight).
    pub fn with_flag(mut self, flag: &str, value: i32) -> Self {
        self.flags.insert(flag.to_string(), value);
        self
    }

    /// The same monster in the front slot (`IsFront`).
    pub fn in_front(mut self) -> Self {
        self.front = true;
        self
    }

    /// The same monster fielded by itself (`IsAlone`).
    pub fn alone(mut self) -> Self {
        self.alone = true;
        self
    }
}

/// Why a fight could not field its monsters.
#[derive(Debug)]
pub enum MonsterSetupError {
    /// The monster is not in the data, or its data is unusable.
    Data(MonsterDbError),
    /// The spawn sets a property the monster's entry does not declare, so nothing would read it.
    UnknownFlag {
        /// The monster id.
        monster: String,
        /// The flag.
        flag: String,
    },
    /// The monster is in the data but the sim has no program for it, so the fight would leave the
    /// modelled rules (`monsters.toml` says why).
    Unimplemented {
        /// The monster id.
        monster: String,
        /// Why it is not simulated.
        reason: String,
    },
}

impl fmt::Display for MonsterSetupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MonsterSetupError::Data(e) => write!(f, "{e}"),
            MonsterSetupError::UnknownFlag { monster, flag } => {
                write!(f, "monster {monster} does not declare the flag {flag:?}")
            }
            MonsterSetupError::Unimplemented { monster, reason } => {
                write!(f, "monster {monster} is not simulated: {reason}")
            }
        }
    }
}

impl std::error::Error for MonsterSetupError {}

/// A fielded monster: the graph it runs, its move machine and the flags its conditions read.
/// Parallel to `Combat::enemies`.
#[derive(Debug, Clone)]
pub(super) struct MonsterSlot {
    id: String,
    /// The data's graph, or the alone version (`MonsterProgram::resolve`).
    def: Arc<MonsterDef>,
    conditions: Arc<BTreeMap<String, Vec<MonsterCond>>>,
    machine: MoveMachine,
    front: bool,
    alone: bool,
    flags: Flags,
    /// `Creature.SlotName`.
    slot_name: Option<String>,
    /// `MonsterModel.SpawnedThisTurn`: a monster added during the enemy side's turn does not act
    /// until the next one (`Creature.TakeTurn`); cleared when the sides switch.
    spawned_this_turn: bool,
}

impl Combat {
    /// Fields the encounter's monsters in place of the fight's enemies, in the game's slot order,
    /// and rolls their first moves. Call before [`Combat::start_turn`]; the creatures it makes
    /// replace whatever the setup's `enemies` held, so a test passes one dummy to build the fight.
    ///
    /// Each monster starts at an HP drawn from the Ascension's range on the `niche` stream, skipping
    /// the HPs the monsters before it hold while any is free (`Creature.SetUniqueMonsterHpValue`,
    /// called from `CombatState.CreateCreature`); one draw per monster. A monster the sim has no
    /// program for is an error naming it, never a silent dummy.
    pub fn with_monsters(
        mut self,
        db: &MonsterDb,
        effects: Arc<MonsterEffectDb>,
        spawns: &[MonsterSpawn],
        ascension: u8,
    ) -> Result<Self, MonsterSetupError> {
        let mut creatures: Vec<Creature> = Vec::new();
        let mut slots = Vec::new();
        for spawn in spawns {
            let def = db.get(&spawn.id).map_err(MonsterSetupError::Data)?;
            let program = match effects.status(&spawn.id) {
                MonsterStatus::Simulated => effects.program(&spawn.id).expect("simulated"),
                MonsterStatus::Unimplemented(reason) => {
                    return Err(MonsterSetupError::Unimplemented {
                        monster: spawn.id.clone(),
                        reason: reason.to_string(),
                    });
                }
            };
            if let Some(flag) = spawn.flags.keys().find(|f| !program.flags.contains(f)) {
                return Err(MonsterSetupError::UnknownFlag {
                    monster: spawn.id.clone(),
                    flag: flag.clone(),
                });
            }
            let variant = def.variant(ascension);
            let taken: Vec<i32> = creatures.iter().map(|c| c.max_hp as i32).collect();
            let hp = match spawn.hp {
                Some(hp) => hp as i32,
                None => self.rngs.niche.next_unique_in_range(
                    variant.hp_min as i32,
                    variant.hp_max as i32,
                    &taken,
                ),
            };
            creatures.push(Creature::new(hp as u32));
            let flags = program.initial_flags(def, ascension, &spawn.flags);
            let (resolved, conditions) = program.resolve(def, spawn.alone, &flags);
            let machine = MoveMachine::new(&resolved);
            slots.push(Some(MonsterSlot {
                id: spawn.id.clone(),
                def: Arc::new(resolved),
                conditions: Arc::new(conditions),
                machine,
                front: spawn.front,
                alone: spawn.alone,
                flags,
                slot_name: spawn.slot.clone(),
                spawned_this_turn: false,
            }));
        }
        self.enemy_order = (0..creatures.len()).collect();
        self.enemies = creatures;
        self.monsters = slots;
        self.sort_enemy_order();
        self.monster_fx = Some(effects);
        self.ascension = ascension;
        // `CombatManager.AfterCreatureAdded` rolls the first move while it is the player's side.
        self.roll_monster_moves();
        Ok(self)
    }

    /// Puts enemy `enemy`'s move machine on the move a live state announces
    /// (`MoveMachine::resume_at`); the plan's step 4.6b uses it after `with_monsters`, which rolled
    /// a first move the state may not agree with. A fight of dummies, or an id the monster's graph
    /// lacks, is an error.
    pub fn resume_monster_move(
        &mut self,
        enemy: usize,
        move_id: &str,
        performed_first: bool,
    ) -> Result<(), MoveError> {
        match self.monsters.get_mut(enemy) {
            Some(Some(slot)) => slot.machine.resume_at(&slot.def, move_id, performed_first),
            _ => Err(MoveError::MissingState(move_id.to_string())),
        }
    }

    /// Tells the fight the slot names of its encounter, in `EncounterModel.Slots` order, which is
    /// the order `Enemies` keeps (`CombatState.SortEnemiesBySlotName`). Call before
    /// [`Combat::with_monsters`]; without it every monster sorts as if its slot were unknown.
    pub fn with_encounter_slots(mut self, slots: &[&str]) -> Self {
        self.encounter_slots = slots.iter().map(|s| s.to_string()).collect();
        self
    }

    /// The enemies in the room in the game's order (`CombatState.Enemies`), as indices into
    /// [`Combat::enemies`]. A monster that died and left the fight is not in it.
    pub fn enemy_order(&self) -> &[usize] {
        &self.enemy_order
    }

    /// The index of an enemy's slot in the encounter's slot list; -1 for no slot or an unknown
    /// one, as `List.IndexOf` gives (`CombatState.SortEnemiesBySlotName`).
    fn slot_index(&self, enemy: usize) -> i32 {
        let name = self
            .monsters
            .get(enemy)
            .and_then(|m| m.as_ref())
            .and_then(|m| m.slot_name.as_deref());
        name.and_then(|n| self.encounter_slots.iter().position(|s| s == n))
            .map_or(-1, |p| p as i32)
    }

    /// Puts `enemy_order` in slot order (`CombatState.SortEnemiesBySlotName`). The sort is stable,
    /// as the game's is for a list this short (insertion sort), so creatures that share a key keep
    /// the order they were added in.
    fn sort_enemy_order(&mut self) {
        let keys: Vec<i32> = (0..self.enemies.len())
            .map(|i| self.slot_index(i))
            .collect();
        self.enemy_order.sort_by_key(|&i| keys[i]);
    }

    /// `CreatureCmd.Stun` on an enemy: its next move becomes a do-nothing `STUNNED` one, followed
    /// by the move it had announced (`MoveMachine::stun`). A dummy is left alone. A machine that
    /// cannot take the stun is recorded in `unmodelled`.
    pub(super) fn stun_monster(&mut self, enemy: usize) {
        self.stun_monster_into(enemy, None);
    }

    /// `CreatureCmd.Stun(creature, nextMoveId)`: as [`Combat::stun_monster`], but the stunned turn
    /// is followed by the move `next` names (`MoveMachine::stun_into`).
    pub(super) fn stun_monster_into(&mut self, enemy: usize, next: Option<&str>) {
        let Some(Some(slot)) = self.monsters.get_mut(enemy) else {
            return;
        };
        if let Err(e) = slot.machine.stun_into(&slot.def, next) {
            self.unmodelled.push(format!("{}: {e}", slot.id));
        }
    }

    /// `MonsterModel.SetMoveImmediate(state, forceTransition: true)`: the enemy's next move becomes
    /// `state` whatever it was doing (`MoveMachine::force_state`). A graph without that state is
    /// recorded in `unmodelled`.
    pub(super) fn force_monster_state(&mut self, enemy: usize, state: &str) {
        let Some(Some(slot)) = self.monsters.get_mut(enemy) else {
            return;
        };
        if let Err(e) = slot.machine.force_state(&slot.def, state) {
            self.unmodelled.push(format!("{}: {e}", slot.id));
        }
    }

    /// The id of the move an enemy will perform next (`MonsterModel.NextMove`), or `None` for an
    /// enemy that is not a monster.
    pub fn next_move(&self, enemy: usize) -> Option<&str> {
        if !self.in_room(enemy) {
            return None;
        }
        self.monsters
            .get(enemy)?
            .as_ref()
            .map(|slot| slot.machine.current())
    }

    /// Whether the enemy is in the room (`CombatState.Enemies`): fielded and neither removed after
    /// its death nor escaped. A dead Illusion still is.
    pub fn in_room(&self, enemy: usize) -> bool {
        self.enemy_order.contains(&enemy)
    }

    /// Whether a card, potion or power can reach the enemy: it is in the room and alive
    /// (`Creature.IsAlive`; a reviving Illusion is dead, `ShouldAllowHitting`). An index the bot
    /// kept from before the creature escaped is refused here, because `enemies` never shrinks.
    pub fn targetable(&self, enemy: usize) -> bool {
        self.in_room(enemy) && self.enemies.get(enemy).is_some_and(|e| !e.is_dead())
    }

    /// The enemies that left the fight alive, in order (`CombatState.EscapedCreatures`), as indices
    /// into [`Combat::enemies`]. Run step 6.2 reads it for the gold proportion
    /// (`GremlinMercNormal.CalculateGoldProportion`).
    pub fn escaped(&self) -> &[usize] {
        &self.escaped
    }

    /// `CreatureCmd.Escape` (`CreatureCmd.cs:612-636`): a living creature drops every power without
    /// a hook (`RemoveAllPowersInternalExcept`), leaves `Enemies` and joins `EscapedCreatures`. It
    /// does not die, so no `BeforeDeath` or `AfterDeath` runs (Heist keeps its gold, Gremlin Horn
    /// gives nothing) and no minion cleanup follows. A creature already dead or gone does nothing.
    pub(super) fn escape_enemy(&mut self, enemy: usize) {
        if !self.targetable(enemy) {
            return;
        }
        self.enemies[enemy].powers.clear();
        self.enemy_order.retain(|&i| i != enemy);
        self.escaped.push(enemy);
    }

    /// `ThieveryPower.Steal`: if the player is alive and has gold, `min(Amount, gold)` is taken
    /// (`PlayerCmd.LoseGold`, which floors the gold at 0) and added to the power's stolen total
    /// (`DynamicVars.Gold`, its `counter`). Nothing happens for a monster without a Thievery.
    pub(super) fn steal_gold(&mut self, enemy: usize) {
        let Some(thievery) = self.enemies[enemy].power_instance_mut(id::THIEVERY) else {
            return;
        };
        if self.player.is_dead() || self.gold == 0 {
            return;
        }
        let taken = (thievery.amount.max(0) as u32).min(self.gold);
        thievery.counter += taken as i32;
        self.gold -= taken;
        self.gold_stolen += taken;
    }

    /// The value of one of a monster's declared flags (`MonsterSlot::flags`): the counters a move
    /// changes (`TwoTailedRat.TurnsUntilSummonable`) and the encounter's settings. `None` for a
    /// creature that is no monster or a flag it never held.
    pub fn monster_flag(&self, enemy: usize, flag: &str) -> Option<i32> {
        self.monsters.get(enemy)?.as_ref()?.flags.get(flag).copied()
    }

    /// The monster id of an enemy, or `None` for a dummy.
    pub fn monster_id(&self, enemy: usize) -> Option<&str> {
        self.monsters
            .get(enemy)?
            .as_ref()
            .map(|slot| slot.id.as_str())
    }

    /// The slot name of an enemy (`Creature.SlotName`), or `None` for a dummy or a monster with no
    /// named slot. The replay pairs a summoned monster with its logged creature by it.
    pub fn slot_name(&self, enemy: usize) -> Option<&str> {
        self.monsters.get(enemy)?.as_ref()?.slot_name.as_deref()
    }

    /// What an enemy's next move shows the player. An attack's damage is the number the game
    /// displays: the base through every modifier the player and the monster have (Strength, Weak,
    /// Vulnerable), whole and never below 0 (`AttackIntent.GetSingleDamage`,
    /// `Hook.ModifyDamage` with `ValueProp.Move`).
    pub fn intents(&self, enemy: usize) -> Vec<Intent> {
        let Some(Some(slot)) = self.monsters.get(enemy) else {
            return Vec::new();
        };
        if !self.in_room(enemy) {
            return Vec::new();
        }
        let variant = slot.def.variant(self.ascension);
        if slot.machine.current() == REVIVE {
            // `HealIntent` of `IllusionPower.AfterDeath`'s `REVIVE_MOVE`.
            return vec![Intent {
                kind: IntentKind::Heal,
                damage: None,
                hits: 0,
            }];
        }
        if slot.machine.current() == STUNNED {
            // `StunIntent`: nothing to show but the stun.
            return vec![Intent {
                kind: IntentKind::Stun,
                damage: None,
                hits: 0,
            }];
        }
        let Some(defs) = variant.intents.get(slot.machine.current()) else {
            return Vec::new();
        };
        // A move whose damage is one of the monster's own properties shows that number: the data
        // holds 0 for it (`SingleAttackIntent(() => CurrentPressureGunDamage)`).
        let own = self
            .monster_fx
            .as_ref()
            .and_then(|fx| fx.program(&slot.id))
            .and_then(|p| p.intent_damage.get(slot.machine.current()))
            .map(|a| a.resolve(variant, self.ascension, &slot.flags).max(0) as u32);
        defs.iter()
            .map(|d| {
                // `DeathBlowIntent : SingleAttackIntent`: powered like any attack.
                if !matches!(d.kind, IntentKind::Attack | IntentKind::DeathBlow) {
                    return Intent {
                        kind: d.kind,
                        damage: None,
                        hits: 0,
                    };
                }
                let damage = own.or(d.damage).map(|base| {
                    let modified = self.modify_damage(
                        Some(Slot::Enemy(enemy)),
                        Some(Slot::Player),
                        f64::from(base),
                        ValueProp::MOVE,
                        None,
                    );
                    modified.max(0.0) as u32
                });
                Intent {
                    kind: d.kind,
                    damage,
                    hits: d.repeats.unwrap_or(1),
                }
            })
            .collect()
    }

    /// Rolls the next move of every monster in the room, in slot order
    /// (`Creature.PrepareForNextTurn`, which the game runs for every creature of `Enemies`, a dead
    /// Illusion included). A monster that has not performed its first move keeps it, so rolling
    /// again on turn 1 changes nothing. A roll that fails (a graph the sim cannot walk) is
    /// recorded in `unmodelled`, so the fight is known to have left the modelled rules, and the
    /// monster keeps its move.
    pub(super) fn roll_monster_moves(&mut self) {
        for i in self.enemy_order.clone() {
            if self.acts(i) {
                self.roll_one(i);
            }
        }
    }

    /// `MonsterModel.RollMove` for one monster, on the `monster_ai` stream.
    fn roll_one(&mut self, i: usize) {
        let can_summon = self.can_summon(i);
        let fx = self.monster_fx.clone();
        let held: Vec<String> = self.enemies[i]
            .powers
            .iter()
            .map(|p| p.id.clone())
            .collect();
        let Some(Some(slot)) = self.monsters.get_mut(i) else {
            return;
        };
        let no_weights = BTreeMap::new();
        let env = ProgramEnv {
            conditions: &slot.conditions,
            front: slot.front,
            alone: slot.alone,
            slot_name: slot.slot_name.as_deref(),
            powers: &held,
            weights: fx
                .as_ref()
                .and_then(|fx| fx.program(&slot.id))
                .map_or(&no_weights, |p| &p.weights),
            can_summon,
        };
        if let Err(e) = slot
            .machine
            .roll(&slot.def, &mut self.rngs.monster_ai, &env)
            .map(drop)
        {
            self.unmodelled.push(format!("{}: {e}", slot.id));
        }
    }

    /// Whether an enemy takes part in the enemy side: it is in the room and alive, or it is dead
    /// under Illusion, which stays in `Enemies` to perform its revive move
    /// (`ExecuteEnemyTurn` runs `TakeTurn` for every creature of the room, alive or not).
    pub(super) fn acts(&self, enemy: usize) -> bool {
        self.enemy_order.contains(&enemy)
            && (!self.enemies[enemy].is_dead() || self.enemies[enemy].power(id::ILLUSION) > 0)
    }

    /// `MonsterModel.AfterAddedToRoom` of every monster, in slot order: its `setup` program runs
    /// with the monster as owner. `CombatManager.StartCombatInternal` runs it for each creature
    /// before `Hook.BeforeCombatStart` (`:586-594`), so a power it applies (Cubex's Artifact) is
    /// already there when a relic's combat start lands a debuff. Each creature's first move is
    /// rolled right after its setup in the game; the sim rolled it in `with_monsters`, which is the
    /// same stream order because a setup draws nothing from `monster_ai` and nothing it does is
    /// read by a first-move branch.
    pub(super) fn monsters_after_added_to_room(&mut self) {
        for enemy in self.enemy_order.clone() {
            self.monster_after_added_to_room(enemy);
        }
    }

    /// One creature's `AfterAddedToRoom`: its `setup` program.
    fn monster_after_added_to_room(&mut self, enemy: usize) {
        let Some(effects) = self.monster_fx.clone() else {
            return;
        };
        let Some(Some(slot)) = self.monsters.get(enemy) else {
            return;
        };
        let (mid, def, flags) = (slot.id.clone(), Arc::clone(&slot.def), slot.flags.clone());
        let program = effects.program(&mid).expect("with_monsters checked it");
        for op in &program.setup {
            self.run_monster_op(enemy, op, &def, &flags);
        }
    }

    /// A slot of the encounter no creature in the room holds: the first
    /// (`EncounterModel.GetNextSlot`, `Slots.FirstOrDefault`) or the last (`TwoTailedRat.CallForBackup`,
    /// `Slots.LastOrDefault`). A dead Illusion still holds its slot; a monster that left does not.
    pub(super) fn free_slot(&self, last: bool) -> Option<String> {
        let free = |name: &&String| {
            !self.enemy_order.iter().any(|&i| {
                self.monsters
                    .get(i)
                    .and_then(|m| m.as_ref())
                    .is_some_and(|m| m.slot_name.as_deref() == Some(name.as_str()))
            })
        };
        let mut slots = self.encounter_slots.iter();
        if last {
            slots.rfind(free).cloned()
        } else {
            slots.find(free).cloned()
        }
    }

    /// `TwoTailedRat.CanSummon`: no turns left before it may summon, fewer than
    /// `_callForBackupLimit` calls so far, a free slot, and no other monster announcing
    /// `CALL_FOR_BACKUP_MOVE`. The other rats' moves are the ones already rolled this round, in
    /// `enemy_order`, as in `PrepareForNextTurn`. False for a monster without these counters.
    pub(super) fn can_summon(&self, enemy: usize) -> bool {
        let Some(Some(me)) = self.monsters.get(enemy) else {
            return false;
        };
        let flag = |name: &str| me.flags.get(name).copied().unwrap_or(0);
        if flag("TurnsUntilSummonable") > 0 || flag("CallForBackupCount") >= CALL_FOR_BACKUP_LIMIT {
            return false;
        }
        if self.free_slot(false).is_none() {
            return false;
        }
        !self.enemy_order.iter().any(|&j| {
            j != enemy
                && matches!(self.monsters.get(j), Some(Some(m)) if m.machine.current() == CALL_FOR_BACKUP_MOVE)
        })
    }

    /// `CreatureCmd.Add<T>(state, slot)` on the enemy side (`CreatureCmd.cs:53-82`):
    /// [`Combat::create_monster`], then [`Combat::insert_monster`]. Returns the new enemy's index,
    /// or `None` for a monster with no program. The enemy list is append-only, so no index held
    /// elsewhere moves. `set` is what the summoner sets on the new monster before it joins
    /// (`Wriggler.StartStunned`); a plain summon passes none.
    pub(super) fn add_monster(
        &mut self,
        monster: &str,
        slot: Option<String>,
        set: &Flags,
    ) -> Option<usize> {
        let (creature, slot) = self.create_monster(monster, slot, set)?;
        Some(self.insert_monster(creature, slot))
    }

    /// `CombatState.CreateCreature` (`CombatState.cs:233-248`): the creature and its monster data,
    /// not yet in the fight. Its HP is rolled on `niche`, different from the max HP of every enemy
    /// in the room while a value is free; a summon that creates the creature first and adds it
    /// later (`SurprisePower.AfterDeath`) rolls here, before whatever it adds in between.
    pub(super) fn create_monster(
        &mut self,
        monster: &str,
        slot: Option<String>,
        set: &Flags,
    ) -> Option<(Creature, MonsterSlot)> {
        let effects = self.monster_fx.clone()?;
        let (Some(def), Some(program)) = (effects.def(monster), effects.program(monster)) else {
            self.unmodelled
                .push(format!("{monster}: added without a program"));
            return None;
        };
        let variant = def.variant(self.ascension);
        let taken: Vec<i32> = self
            .enemy_order
            .iter()
            .map(|&i| self.enemies[i].max_hp as i32)
            .collect();
        let hp = self.rngs.niche.next_unique_in_range(
            variant.hp_min as i32,
            variant.hp_max as i32,
            &taken,
        );
        let flags = program.initial_flags(def, self.ascension, set);
        let (resolved, conditions) = program.resolve(def, false, &flags);
        let machine = MoveMachine::new(&resolved);
        let monster_slot = MonsterSlot {
            id: monster.to_string(),
            def: Arc::new(resolved),
            conditions: Arc::new(conditions),
            machine,
            front: false,
            alone: false,
            flags,
            slot_name: slot,
            spawned_this_turn: true,
        };
        Some((Creature::new(hp as u32), monster_slot))
    }

    /// `CreatureCmd.Add(creature)` for a creature [`Combat::create_monster`] made, in the game's
    /// order:
    /// 1. The creature joins `Enemies`, which is sorted by slot.
    /// 2. `AfterAddedToRoom`, the monster's setup.
    /// 3. On the player's side the first move is rolled now; on the enemy side it is not, and the
    ///    monster does not act this turn (`SpawnedThisTurn`): its first roll comes at the next
    ///    player turn.
    /// 4. `Hook.AfterCreatureAddedToCombat`.
    pub(super) fn insert_monster(&mut self, creature: Creature, slot: MonsterSlot) -> usize {
        let index = self.enemies.len();
        self.enemies.push(creature);
        self.monsters.push(Some(slot));
        self.enemy_order.push(index);
        self.sort_enemy_order();
        self.monster_after_added_to_room(index);
        if self.side == Side::Player {
            self.roll_one(index);
        }
        self.relics_after_creature_added_to_combat(index);
        index
    }

    /// `MonsterModel.OnSideSwitch`: the sides change, so a monster added this turn may act from
    /// the next one on.
    pub(super) fn clear_spawned_this_turn(&mut self) {
        for slot in self.monsters.iter_mut().flatten() {
            slot.spawned_this_turn = false;
        }
    }

    /// `CreatureCmd.Kill` on an enemy: its HP goes to 0 and the whole death follows, so every
    /// `AfterDeath` listener hears it.
    pub(super) fn kill_enemy(&mut self, enemy: usize) {
        if self.enemies[enemy].is_dead() {
            return;
        }
        self.enemies[enemy].hp = 0;
        self.resolve_death(Slot::Enemy(enemy));
    }

    /// What follows an enemy's death once the `AfterDeath` hooks ran (`CreatureCmd.cs:515-606`):
    /// 1. `IllusionPower.AfterDeath`: the owner's move becomes a `REVIVE_MOVE`, and
    ///    `IllusionPower.ShouldCreatureBeRemovedFromCombatAfterDeath` keeps it in the room. Any
    ///    other creature leaves it (`CombatManager.RemoveCreature`, after `BeforeRemovedFromRoom`).
    /// 2. Its powers go, except the ones that keep themselves: `MinionPower` always, and under
    ///    Illusion every buff and every temporary power (`IllusionPower.ShouldPowerBeRemovedOnDeath`).
    /// 3. A primary enemy's death with only minions left kills them (`CreatureCmd.cs:571-577`).
    pub(super) fn enemy_leaves_room(&mut self, dead: usize) {
        let illusion = self.enemies[dead].power(id::ILLUSION) > 0;
        let primary = self.enemies[dead].power(id::MINION) <= 0;
        // `SteamEruptionPower.ShouldCreatureBeRemovedFromCombatAfterDeath` and
        // `ShouldPowerBeRemovedAfterOwnerDeath`: the revived Giant stays, keeping this power.
        let steam = self.enemies[dead].power(id::STEAM_ERUPTION) > 0;
        if illusion {
            if let Some(Some(slot)) = self.monsters.get_mut(dead)
                && let Err(e) = slot.machine.revive(&slot.def)
            {
                self.unmodelled.push(format!("{}: {e}", slot.id));
            }
        } else if !steam {
            self.enemy_order.retain(|&i| i != dead);
        }
        let drop: Vec<String> = self.enemies[dead]
            .powers
            .iter()
            .filter(|p| {
                if p.id == id::MINION || (steam && p.id == id::STEAM_ERUPTION) {
                    return false;
                }
                if !illusion {
                    return true;
                }
                let temporary = super::hooks::TEMPORARY_STATS
                    .iter()
                    .any(|(t, _, _)| *t == p.id);
                self.is_debuff_amount(&p.id, p.amount) && !temporary
            })
            .map(|p| p.id.clone())
            .collect();
        self.enemies[dead].powers.retain(|p| !drop.contains(&p.id));
        if primary {
            let alive: Vec<usize> = self
                .enemy_order
                .iter()
                .copied()
                .filter(|&i| !self.enemies[i].is_dead())
                .collect();
            if !alive.is_empty() && alive.iter().all(|&i| self.enemies[i].power(id::MINION) > 0) {
                for i in alive {
                    self.kill_enemy(i);
                }
            }
        }
    }

    /// The enemy side's moves (`CombatManager.ExecuteEnemyTurn`): each monster still in the fight
    /// performs its move in slot order, with a win check after each. It stops once the fight is
    /// decided, and the caller then skips the end of the side's turn.
    pub(super) fn run_enemy_moves(&mut self) {
        self.clear_spawned_this_turn();
        for i in self.enemy_order.clone() {
            if self.over() {
                return;
            }
            // A creature that left the room (killed by an earlier move) does not act, and neither
            // does one added during this side's turn (`Creature.TakeTurn`).
            let spawned = matches!(self.monsters.get(i), Some(Some(m)) if m.spawned_this_turn);
            if !self.enemy_order.contains(&i) || !self.acts(i) || spawned {
                continue;
            }
            self.perform_monster_move(i);
            self.settle();
        }
    }

    /// One monster's move (`MonsterModel.PerformMove`): the ops of its program in order, then the
    /// machine learns the move was performed. The player dying stops the rest of the move.
    fn perform_monster_move(&mut self, enemy: usize) {
        let Some(Some(slot)) = self.monsters.get(enemy) else {
            return;
        };
        let (id, move_id, def) = (
            slot.id.clone(),
            slot.machine.current().to_string(),
            Arc::clone(&slot.def),
        );
        let effects = self
            .monster_fx
            .clone()
            .expect("monsters imply their effects");
        let program = effects.program(&id).expect("with_monsters checked it");
        let flags = self.monsters[enemy]
            .as_ref()
            .map(|slot| slot.flags.clone())
            .unwrap_or_default();
        // The stunned turn runs `StunnedMove`, which only plays an animation for Ravenous.
        let no_ops = Vec::new();
        let ops = if move_id == STUNNED || move_id == REVIVE {
            &no_ops
        } else {
            &program.moves[&move_id]
        };
        // `MoveState.PerformMove` marks the move performed before it runs, so a stun during it
        // (Thorns past Shriek) leaves the new STUNNED for the next turn.
        if let Some(Some(slot)) = self.monsters.get_mut(enemy) {
            slot.machine.begin_move();
        }
        for op in ops {
            if self.over() {
                break;
            }
            self.run_monster_op(enemy, op, &def, &flags);
        }
        if move_id == REVIVE {
            // `IllusionPower.ReviveMove`: `CreatureCmd.Heal(owner, MaxHp - CurrentHp)`.
            let creature = &mut self.enemies[enemy];
            creature.hp = creature.max_hp;
        }
        if let Some(Some(slot)) = self.monsters.get_mut(enemy) {
            slot.machine.end_move();
        }
    }

    /// `TwoTailedRat.CallForBackup`'s last lines: every monster of `enemy`'s id in the room (the one
    /// just summoned included) gets `max(flag) + 1`. The room is `enemy_order`, the game's
    /// `Enemies`.
    fn raise_shared_flag(&mut self, enemy: usize, flag: &str) {
        let Some(Some(me)) = self.monsters.get(enemy) else {
            return;
        };
        let id = me.id.clone();
        let same: Vec<usize> = self
            .enemy_order
            .iter()
            .copied()
            .filter(|&i| matches!(self.monsters.get(i), Some(Some(m)) if m.id == id))
            .collect();
        let value = same
            .iter()
            .filter_map(|&i| self.monsters[i].as_ref())
            .map(|m| m.flags.get(flag).copied().unwrap_or(0) + 1)
            .max()
            .unwrap_or(0);
        for i in same {
            if let Some(Some(m)) = self.monsters.get_mut(i) {
                m.flags.insert(flag.to_string(), value);
            }
        }
    }

    /// One op of a monster's program, with the monster as the owner and the player as its target.
    /// Shared by a move and by the start-of-fight setup (`AfterAddedToRoom`).
    fn run_monster_op(&mut self, enemy: usize, op: &MonsterOp, def: &MonsterDef, flags: &Flags) {
        let variant = def.variant(self.ascension);
        let ascension = self.ascension;
        match op {
            MonsterOp::Attack { damage, hits } => {
                let damage = damage.resolve(variant, ascension, flags).max(0) as u32;
                let hits = hits
                    .as_ref()
                    .map_or(1, |h| h.resolve(variant, ascension, flags).max(0) as u32);
                self.enemy_attack(enemy, damage, hits);
            }
            MonsterOp::Block { amount } => {
                let amount = amount.resolve(variant, ascension, flags).max(0) as u32;
                self.gain_block_to(Slot::Enemy(enemy), amount, ValueProp::MOVE, None);
            }
            MonsterOp::ApplyPower { power, amount, to } => {
                let amount = amount.resolve(variant, ascension, flags);
                let targets = match to {
                    PowerTarget::SelfCreature => vec![Slot::Enemy(enemy)],
                    PowerTarget::Player => vec![Slot::Player],
                    // `Enemies` as it stands when the move starts: a creature the move adds
                    // (there is none yet) would not be in the list the game passed.
                    PowerTarget::Teammates => self
                        .enemy_order
                        .clone()
                        .into_iter()
                        .map(Slot::Enemy)
                        .collect(),
                };
                for target in targets {
                    self.apply_power_to(target, power, amount, Some(Slot::Enemy(enemy)));
                }
            }
            MonsterOp::AddCards { card, count, pile } => {
                let count = count.resolve(variant, ascension, flags).max(0);
                let Ok(def) = self.db.idx(card) else {
                    return;
                };
                match pile {
                    CardDest::Draw => self.add_to_draw_at_random(Some(def), count as usize),
                    CardDest::Hand => {
                        for _ in 0..count {
                            let card = self.new_instance(def, 0);
                            self.add_to_hand(card);
                        }
                    }
                    CardDest::Discard => {
                        for _ in 0..count {
                            let card = self.new_instance(def, 0);
                            self.discard.push_bottom(card);
                            self.after_card_entered_combat(&card);
                        }
                    }
                }
            }
            MonsterOp::LowerHp { amount } => {
                // `Creature.SetCurrentHpInternal`: no hook runs and nothing is recorded.
                let amount = amount.resolve(variant, ascension, flags).max(0) as u32;
                let creature = &mut self.enemies[enemy];
                creature.hp = creature.hp.saturating_sub(amount).max(1);
            }
            MonsterOp::Summon {
                monster,
                slot,
                count,
            } => {
                let times = count
                    .as_ref()
                    .map_or(1, |c| c.resolve(variant, ascension, flags))
                    .max(0);
                for _ in 0..times {
                    // `GetNextSlot` gives nothing once every slot is taken: nothing is added.
                    let target = match slot.as_str() {
                        "next" | "last" => match self.free_slot(slot == "last") {
                            Some(name) => name,
                            None => continue,
                        },
                        name => name.to_string(),
                    };
                    self.add_monster(monster, Some(target), &Flags::new());
                }
            }
            MonsterOp::KillSelf => self.kill_enemy(enemy),
            MonsterOp::Escape => self.escape_enemy(enemy),
            MonsterOp::Steal => self.steal_gold(enemy),
            MonsterOp::AddFlag { flag, amount } => {
                let amount = amount.resolve(variant, ascension, flags);
                if let Some(Some(slot)) = self.monsters.get_mut(enemy) {
                    *slot.flags.entry(flag.clone()).or_insert(0) += amount;
                }
            }
            MonsterOp::RaiseSharedFlag { flag } => self.raise_shared_flag(enemy, flag),
            MonsterOp::Heal { amount } => {
                // `CreatureCmd.Heal` does nothing for an enemy once the fight is ending.
                if self.over() {
                    return;
                }
                let amount = amount.resolve(variant, ascension, flags).max(0) as u32;
                self.enemies[enemy].heal(amount);
            }
            MonsterOp::SetFlag { flag, amount } => {
                let amount = amount.resolve(variant, ascension, flags);
                if let Some(Some(slot)) = self.monsters.get_mut(enemy) {
                    slot.flags.insert(flag.clone(), amount);
                }
            }
            MonsterOp::SpendPowerIntoFlag { power, flag } => {
                let stacks = self.enemies[enemy].power(power);
                if let Some(Some(slot)) = self.monsters.get_mut(enemy) {
                    slot.flags.insert(flag.clone(), stacks);
                }
                self.enemies[enemy].powers.retain(|p| p.id != *power);
            }
        }
    }
}
