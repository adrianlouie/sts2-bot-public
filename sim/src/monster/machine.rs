//! The move state machine of one monster: which move it shows next.
//!
//! Sits under `combat`, over `monster`'s data. A port of `MonsterMoveStateMachine`,
//! `MoveState`, `RandomBranchState` and `ConditionalBranchState`: the game rolls the next move on
//! the `monster_ai` stream when a player turn starts, and the move is shown as the monster's
//! intent until the enemy side performs it. What the data cannot hold, a conditional branch's
//! test and a lambda weight, reaches the machine through [`MoveEnv`].

use std::fmt;

use super::{MonsterDef, RandomBranch, Repeat, StateDef};
use crate::rng::Rng;

/// Why a roll failed. Each is a case where the game throws, or where the sim lacks a translation
/// it must not guess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveError {
    /// A move with no follow-up was asked for its next state (`MoveState.GetNextState` throws
    /// "No valid followup state").
    NoFollowUp(String),
    /// No branch of a conditional node was true (`ConditionalBranchState.GetNextState` throws).
    NoTrueBranch(String),
    /// The sim has no translation of this conditional branch's lambda (`monsters.toml`).
    NoCondition {
        /// The conditional node.
        node: String,
        /// The branch index.
        branch: usize,
    },
    /// The sim has no translation of this random branch's weight lambda.
    NoWeight {
        /// The random node.
        node: String,
        /// The branch index.
        branch: usize,
    },
    /// The graph names a state it does not have (the loader already refuses this).
    MissingState(String),
    /// The weighted pick ran past the last branch, which only float rounding can cause
    /// (`RandomBranchState.GetNextState` throws).
    NoValidState(String),
}

impl fmt::Display for MoveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MoveError::NoFollowUp(s) => write!(f, "move {s} has no follow-up state"),
            MoveError::NoTrueBranch(s) => write!(f, "no branch of {s} is true"),
            MoveError::NoCondition { node, branch } => {
                write!(
                    f,
                    "branch {branch} of {node} has no condition in monsters.toml"
                )
            }
            MoveError::NoWeight { node, branch } => {
                write!(
                    f,
                    "branch {branch} of {node} has no weight in monsters.toml"
                )
            }
            MoveError::MissingState(s) => write!(f, "the graph has no state {s}"),
            MoveError::NoValidState(s) => write!(f, "no valid state found in random node {s}"),
        }
    }
}

impl std::error::Error for MoveError {}

/// What a roll needs from the fight that the data does not hold: the lambdas of the game's graph.
pub trait MoveEnv {
    /// Whether a conditional node's branch is true, or `None` when the sim does not translate it.
    fn condition(&self, node: &str, branch: usize) -> Option<bool>;
    /// The weight of a random node's branch whose weight is a lambda, or `None` when the sim does
    /// not translate it.
    fn weight(&self, node: &str, branch: usize) -> Option<f32>;
}

/// An environment for a monster whose graph has no lambdas.
pub struct NoEnv;

impl MoveEnv for NoEnv {
    fn condition(&self, _node: &str, _branch: usize) -> Option<bool> {
        None
    }

    fn weight(&self, _node: &str, _branch: usize) -> Option<f32> {
        None
    }
}

/// The id of the move `Creature.StunInternal` puts in (`new MoveState("STUNNED", ..)`).
pub const STUNNED: &str = "STUNNED";

/// The id of the move `IllusionPower.AfterDeath` puts in (`new MoveState("REVIVE_MOVE", ..)`).
pub const REVIVE: &str = "REVIVE_MOVE";

/// The state of one monster's move machine (`MonsterMoveStateMachine`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveMachine {
    current: String,
    /// `_performedFirstMove`: until some move has been performed, a monster that starts on a move
    /// stays on it.
    performed_first: bool,
    /// `MoveState._performedAtLeastOnce` of the current move, which `OnExitState` clears.
    performed_current: bool,
    /// `StateLog`: the moves the machine has chosen, oldest first.
    log: Vec<String>,
    /// While a synthetic `STUNNED` or `REVIVE_MOVE` is current, the move it follows up to
    /// (`MoveState.FollowUpStateId`); that move is not part of the data's graph.
    stunned_into: Option<String>,
}

impl MoveMachine {
    /// A machine on its initial state, which is logged if it is a move
    /// (`MonsterMoveStateMachine`'s constructor).
    pub fn new(def: &MonsterDef) -> Self {
        let log = match def.state(&def.graph.initial) {
            Some(s) if s.is_logged() => vec![def.graph.initial.clone()],
            _ => Vec::new(),
        };
        MoveMachine {
            current: def.graph.initial.clone(),
            performed_first: false,
            performed_current: false,
            log,
            stunned_into: None,
        }
    }

    /// The id of the current state; after a roll it is the monster's next move (`NextMove`).
    pub fn current(&self) -> &str {
        &self.current
    }

    /// The moves chosen so far (`StateLog`).
    pub fn log(&self) -> &[String] {
        &self.log
    }

    /// A move starts to run (`MoveState.PerformMove`): it counts as performed *before* its effects
    /// happen (`_performedAtLeastOnce = true` comes first), so a move that must be performed once
    /// may be left. A stun or a forced move that lands during the effects therefore replaces it
    /// with a move that nothing has performed yet.
    pub fn begin_move(&mut self) {
        self.performed_current = true;
    }

    /// The move's effects are done (`MonsterMoveStateMachine.OnMovePerformed`): the first-move
    /// rule no longer holds. It does not touch the current move, which a stun during the effects
    /// may have replaced.
    pub fn end_move(&mut self) {
        self.performed_first = true;
    }

    /// A whole move performed with nothing that could stun it in the middle: [`Self::begin_move`]
    /// then [`Self::end_move`].
    pub fn performed(&mut self) {
        self.begin_move();
        self.end_move();
    }

    /// `CreatureCmd.Stun` on this monster (`Creature.StunInternal`, `MonsterModel.SetMoveImmediate`):
    /// the current move is replaced by a `STUNNED` one that does nothing, must be performed once,
    /// and follows up to the last move the machine logged, which is the one it had announced
    /// (`stateLog.Last()`). Nothing happens, and `false` comes back, while the current move cannot
    /// be left yet: a move that must be performed once and was not, such as a `STUNNED` that was
    /// not performed. `ForceCurrentState` logs nothing.
    pub fn stun(&mut self, def: &MonsterDef) -> Result<bool, MoveError> {
        self.stun_into(def, None)
    }

    /// `CreatureCmd.Stun(creature, nextMoveId)`: a stun whose `STUNNED` move follows up to the move
    /// `next` names, not to the one the monster had announced (`Creature.StunInternal` takes
    /// `nextMoveId` when it is not empty; Terror Eel's Shriek names `TERROR_MOVE`). `None` is
    /// [`MoveMachine::stun`]. A name the graph does not have is [`MoveError::MissingState`], and it
    /// changes nothing.
    pub fn stun_into(&mut self, def: &MonsterDef, next: Option<&str>) -> Result<bool, MoveError> {
        if let Some(id) = next {
            self.state(def, id)?;
        }
        self.force_synthetic(def, STUNNED, next)
    }

    /// `MonsterModel.SetMoveImmediate(state, forceTransition: true)`, which ends in
    /// `MonsterMoveStateMachine.ForceCurrentState`: the monster's next move becomes `id` whatever
    /// the current one is, even a must-perform-once move that was not performed (Steam Eruption's
    /// death forces `ABOUT_TO_BLOW_MOVE` this way). The new move has not been performed, a pending
    /// stun's follow-up is dropped and nothing is logged. A name the graph does not have is
    /// [`MoveError::MissingState`], and it changes nothing.
    pub fn force_state(&mut self, def: &MonsterDef, id: &str) -> Result<(), MoveError> {
        self.state(def, id)?;
        // `SetCurrentState`: `OnExitState` clears the old move's "performed" flag.
        self.performed_current = false;
        self.current = id.to_string();
        self.stunned_into = None;
        Ok(())
    }

    /// Puts the machine on the move a live state announces, for a fight rebuilt mid-way
    /// (`Combat::resume_monster_move`). A real move becomes the current one, unperformed and the
    /// only entry of the log (the history before it is not visible in a state); `performed_first`
    /// says whether some move has already been performed, so the monster may leave a first move
    /// that must otherwise be performed once. `STUNNED` and `REVIVE_MOVE` are not in the graph:
    /// they become the synthetic move, which follows up to the move the machine was on, the move
    /// the rebuild rolled, since a state does not show the announced one. An id the graph lacks is
    /// [`MoveError::MissingState`] and changes nothing.
    pub fn resume_at(
        &mut self,
        def: &MonsterDef,
        id: &str,
        performed_first: bool,
    ) -> Result<(), MoveError> {
        if id == STUNNED || id == REVIVE {
            self.stunned_into = Some(self.current.clone());
        } else {
            let logged = self.state(def, id)?.is_logged();
            self.stunned_into = None;
            self.log = if logged {
                vec![id.to_string()]
            } else {
                Vec::new()
            };
        }
        self.current = id.to_string();
        self.performed_current = false;
        self.performed_first = performed_first;
        Ok(())
    }

    /// `IllusionPower.AfterDeath` on this monster: the current move is replaced by a `REVIVE_MOVE`
    /// that heals, must be performed once and follows up to `StateLog.Last()`, as a stun does
    /// (`MonsterModel.SetMoveImmediate`). `false` while the current move cannot be left.
    pub fn revive(&mut self, def: &MonsterDef) -> Result<bool, MoveError> {
        self.force_synthetic(def, REVIVE, None)
    }

    /// `SetMoveImmediate` with a synthetic must-perform-once move that follows up to `next`, or to
    /// the last move the machine logged when there is none. `name` is the move's id.
    fn force_synthetic(
        &mut self,
        def: &MonsterDef,
        name: &str,
        next: Option<&str>,
    ) -> Result<bool, MoveError> {
        let can_leave = match self.stunned_into {
            Some(_) => self.performed_current,
            None => self.can_transition_away(self.state(def, &self.current)?),
        };
        if !can_leave {
            return Ok(false);
        }
        let follow_up = match next {
            Some(id) => id.to_string(),
            None => self
                .log
                .last()
                .cloned()
                .ok_or_else(|| MoveError::NoFollowUp(name.to_string()))?,
        };
        // `SetCurrentState`: `OnExitState` clears the old move's "performed" flag.
        self.performed_current = false;
        self.current = name.to_string();
        self.stunned_into = Some(follow_up);
        Ok(true)
    }

    /// Rolls the next move (`MonsterMoveStateMachine.RollMove`, `FindNextMoveState`). It does not
    /// leave a move that must be performed once and has not been, nor the first move before any
    /// has been performed; otherwise it walks follow-ups and branches until it reaches a move,
    /// logs the first logged state it passed through, and returns the move's id.
    pub fn roll(
        &mut self,
        def: &MonsterDef,
        rng: &mut Rng,
        env: &dyn MoveEnv,
    ) -> Result<&str, MoveError> {
        // The synthetic `STUNNED` move is a move that must be performed once.
        let (can_leave, is_move) = match self.stunned_into {
            Some(_) => (self.performed_current, true),
            None => {
                let current = self.state(def, &self.current)?;
                (self.can_transition_away(current), current.is_move())
            }
        };
        if !can_leave || (!self.performed_first && is_move) {
            return Ok(&self.current);
        }
        let mut first_logged: Option<String> = None;
        loop {
            let next = match self.stunned_into.take() {
                Some(follow_up) => follow_up,
                None => self.next_state(def, rng, env)?,
            };
            // `SetCurrentState`: `OnExitState` clears a move's "performed" flag.
            self.performed_current = false;
            self.current = next;
            let state = self.state(def, &self.current)?;
            if first_logged.is_none() && state.is_logged() {
                first_logged = Some(self.current.clone());
            }
            if state.is_move() {
                break;
            }
        }
        if let Some(id) = first_logged {
            self.log.push(id);
        }
        Ok(&self.current)
    }

    fn state<'a>(&self, def: &'a MonsterDef, id: &str) -> Result<&'a StateDef, MoveError> {
        def.state(id)
            .ok_or_else(|| MoveError::MissingState(id.to_string()))
    }

    /// `MoveState.CanTransitionAway`; branch states can always be left.
    fn can_transition_away(&self, state: &StateDef) -> bool {
        match state {
            StateDef::Move {
                must_perform_once, ..
            } => !*must_perform_once || self.performed_current,
            _ => true,
        }
    }

    /// `GetNextState` of the current state.
    fn next_state(
        &self,
        def: &MonsterDef,
        rng: &mut Rng,
        env: &dyn MoveEnv,
    ) -> Result<String, MoveError> {
        match self.state(def, &self.current)? {
            StateDef::Move { follow_up, .. } => follow_up
                .clone()
                .ok_or_else(|| MoveError::NoFollowUp(self.current.clone())),
            StateDef::Conditional { branches } => {
                for (i, to) in branches.iter().enumerate() {
                    let holds =
                        env.condition(&self.current, i)
                            .ok_or_else(|| MoveError::NoCondition {
                                node: self.current.clone(),
                                branch: i,
                            })?;
                    if holds {
                        return Ok(to.clone());
                    }
                }
                Err(MoveError::NoTrueBranch(self.current.clone()))
            }
            StateDef::Random { branches } => self.pick_random(branches, rng, env),
        }
    }

    /// `RandomBranchState.GetNextState`: one `NextFloat(sum of weights)` on the `monster_ai`
    /// stream, then the weights are taken off it in order until it is 0 or less. With every
    /// weight 0 the draw is 0 and the first branch wins, as in the game. The game's LINQ `Sum`
    /// over floats accumulates in double and rounds once (the .NET runtime's
    /// `Enumerable.Sum(IEnumerable<float>)`), so the sum is taken the same way.
    fn pick_random(
        &self,
        branches: &[RandomBranch],
        rng: &mut Rng,
        env: &dyn MoveEnv,
    ) -> Result<String, MoveError> {
        let mut weights = Vec::with_capacity(branches.len());
        for (i, b) in branches.iter().enumerate() {
            weights.push(self.branch_weight(b, i, env)?);
        }
        let max = weights.iter().map(|w| f64::from(*w)).sum::<f64>() as f32;
        let mut num = rng.next_float_max(max);
        for (b, w) in branches.iter().zip(&weights) {
            num -= *w;
            if num <= 0.0 {
                return Ok(b.to.clone());
            }
        }
        Err(MoveError::NoValidState(self.current.clone()))
    }

    /// `RandomBranchState.GetStateWeight`: the branch's weight, or 0 when its repeat rule or
    /// cooldown rules it out given the log.
    fn branch_weight(
        &self,
        b: &RandomBranch,
        index: usize,
        env: &dyn MoveEnv,
    ) -> Result<f32, MoveError> {
        let log = &self.log;
        let mut num = 1.0_f32;
        match b.repeat {
            Repeat::UseOnlyOnce => {
                if log.contains(&b.to) {
                    num = 0.0;
                }
            }
            Repeat::CanRepeatForever => {}
            Repeat::CannotRepeat | Repeat::CanRepeatXTimes(_) => {
                let limit = match b.repeat {
                    Repeat::CanRepeatXTimes(n) => n as usize,
                    _ => 1,
                };
                num = if log.len() < limit { 1.0 } else { 0.0 };
                let mut back = 0;
                while log.len() >= limit && back < limit && log.len() > back {
                    if log[log.len() - 1 - back] != b.to {
                        num = 1.0;
                        break;
                    }
                    back += 1;
                }
            }
        }
        if b.cooldown > 0
            && log
                .iter()
                .rev()
                .take(b.cooldown as usize)
                .any(|m| *m == b.to)
        {
            return Ok(0.0);
        }
        let weight = match b.weight {
            Some(w) => w,
            None => env
                .weight(&self.current, index)
                .ok_or_else(|| MoveError::NoWeight {
                    node: self.current.clone(),
                    branch: index,
                })?,
        };
        Ok(num * weight)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::monster::{Graph, Variant};

    fn mv(follow: &str) -> StateDef {
        StateDef::Move {
            follow_up: Some(follow.to_string()),
            must_perform_once: false,
            effect_method: String::new(),
        }
    }

    fn must_perform(follow: &str) -> StateDef {
        StateDef::Move {
            follow_up: Some(follow.to_string()),
            must_perform_once: true,
            effect_method: String::new(),
        }
    }

    fn branch(to: &str, repeat: Repeat) -> RandomBranch {
        RandomBranch {
            to: to.to_string(),
            weight: Some(1.0),
            repeat,
            cooldown: 0,
        }
    }

    fn def(initial: &str, states: Vec<(&str, StateDef)>) -> MonsterDef {
        MonsterDef {
            id: "TEST".to_string(),
            overrides: Vec::new(),
            graph: Graph {
                initial: initial.to_string(),
                states: states
                    .into_iter()
                    .map(|(id, s)| (id.to_string(), s))
                    .collect(),
            },
            variants: vec![Variant {
                min_ascension: 0,
                hp_min: 1,
                hp_max: 1,
                numbers: BTreeMap::new(),
                intents: BTreeMap::new(),
            }],
        }
    }

    #[test]
    fn force_state_ignores_must_perform_once_and_logs_nothing() {
        let d = def(
            "A",
            vec![
                ("A", must_perform("B")),
                ("B", mv("A")),
                ("C", must_perform("A")),
            ],
        );
        let mut m = MoveMachine::new(&d);
        assert!(
            !m.stun(&d).unwrap(),
            "A was not performed: it cannot be left"
        );
        m.force_state(&d, "C").unwrap();
        assert_eq!(m.current(), "C");
        assert_eq!(m.log(), ["A"], "forcing logs nothing");
        let mut rng = Rng::from_seed(1);
        assert_eq!(
            m.roll(&d, &mut rng, &NoEnv).unwrap(),
            "C",
            "C is not performed yet"
        );
        m.performed();
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), "A");
    }

    #[test]
    fn force_state_drops_a_pending_stun_and_refuses_an_unknown_state() {
        let d = def("A", vec![("A", mv("B")), ("B", mv("A"))]);
        let mut m = MoveMachine::new(&d);
        m.performed();
        assert!(m.stun(&d).unwrap());
        assert_eq!(m.current(), STUNNED);
        assert_eq!(
            m.force_state(&d, "NOPE"),
            Err(MoveError::MissingState("NOPE".to_string()))
        );
        assert_eq!(m.current(), STUNNED, "an unknown id changes nothing");
        m.force_state(&d, "B").unwrap();
        let mut rng = Rng::from_seed(1);
        m.performed();
        assert_eq!(
            m.roll(&d, &mut rng, &NoEnv).unwrap(),
            "A",
            "B's follow-up, not the stun's"
        );
    }

    /// Rolls and performs `n` moves, returning their ids.
    fn run(def: &MonsterDef, rng: &mut Rng, n: usize) -> Vec<String> {
        let mut m = MoveMachine::new(def);
        let mut out = Vec::new();
        for _ in 0..n {
            out.push(m.roll(def, rng, &NoEnv).unwrap().to_string());
            m.performed();
        }
        out
    }

    #[test]
    fn a_move_chain_starts_on_its_initial_move_and_follows_up() {
        let d = def("A", vec![("A", mv("B")), ("B", mv("C")), ("C", mv("A"))]);
        assert_eq!(
            run(&d, &mut Rng::from_seed(1), 5),
            ["A", "B", "C", "A", "B"]
        );
    }

    #[test]
    fn a_stun_during_a_move_is_not_marked_performed_by_the_move_that_caused_it() {
        // `MoveState.PerformMove` sets the performed flag before the effects, so the STUNNED a
        // stun puts in mid-move has not been performed: the roll after the move keeps it.
        let d = def("A", vec![("A", mv("B")), ("B", mv("A"))]);
        let mut m = MoveMachine::new(&d);
        let mut rng = Rng::from_seed(1);
        m.roll(&d, &mut rng, &NoEnv).unwrap();
        m.begin_move();
        assert!(m.stun_into(&d, Some("B")).unwrap());
        m.end_move();
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), STUNNED);
        m.performed();
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), "B");
    }

    #[test]
    fn the_first_move_is_not_left_until_some_move_has_been_performed() {
        let d = def("A", vec![("A", mv("B")), ("B", mv("A"))]);
        let mut m = MoveMachine::new(&d);
        let mut rng = Rng::from_seed(1);
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), "A");
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), "A");
        m.performed();
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), "B");
    }

    #[test]
    fn a_move_that_must_be_performed_once_holds_until_it_is() {
        let d = def("A", vec![("A", mv("B")), ("B", must_perform("A"))]);
        let mut m = MoveMachine::new(&d);
        let mut rng = Rng::from_seed(1);
        m.roll(&d, &mut rng, &NoEnv).unwrap();
        m.performed();
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), "B");
        assert_eq!(
            m.roll(&d, &mut rng, &NoEnv).unwrap(),
            "B",
            "B was not performed"
        );
        m.performed();
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), "A");
    }

    #[test]
    fn a_conditional_start_is_walked_on_the_first_roll() {
        // Nibbit starts on a conditional node: the first roll already leaves it.
        struct Env(bool);
        impl MoveEnv for Env {
            fn condition(&self, _: &str, branch: usize) -> Option<bool> {
                Some(if branch == 0 { self.0 } else { true })
            }
            fn weight(&self, _: &str, _: usize) -> Option<f32> {
                None
            }
        }
        let d = def(
            "INIT",
            vec![
                (
                    "INIT",
                    StateDef::Conditional {
                        branches: vec!["X".to_string(), "Y".to_string()],
                    },
                ),
                ("X", mv("Y")),
                ("Y", mv("X")),
            ],
        );
        for (first_branch_true, want) in [(true, "X"), (false, "Y")] {
            let mut m = MoveMachine::new(&d);
            assert!(m.log().is_empty(), "a conditional start is not logged");
            let got = m
                .roll(&d, &mut Rng::from_seed(1), &Env(first_branch_true))
                .unwrap();
            assert_eq!(got, want);
            assert_eq!(m.log(), [want]);
        }
    }

    #[test]
    fn a_conditional_with_no_true_branch_is_an_error_and_so_is_a_missing_translation() {
        struct Never;
        impl MoveEnv for Never {
            fn condition(&self, _: &str, _: usize) -> Option<bool> {
                Some(false)
            }
            fn weight(&self, _: &str, _: usize) -> Option<f32> {
                None
            }
        }
        let d = def(
            "INIT",
            vec![
                (
                    "INIT",
                    StateDef::Conditional {
                        branches: vec!["X".to_string()],
                    },
                ),
                ("X", mv("X")),
            ],
        );
        let mut rng = Rng::from_seed(1);
        assert_eq!(
            MoveMachine::new(&d).roll(&d, &mut rng, &Never),
            Err(MoveError::NoTrueBranch("INIT".to_string()))
        );
        assert_eq!(
            MoveMachine::new(&d).roll(&d, &mut rng, &NoEnv),
            Err(MoveError::NoCondition {
                node: "INIT".to_string(),
                branch: 0
            })
        );
    }

    #[test]
    fn a_move_with_no_follow_up_is_an_error_when_it_must_be_left() {
        let d = def(
            "A",
            vec![(
                "A",
                StateDef::Move {
                    follow_up: None,
                    must_perform_once: false,
                    effect_method: String::new(),
                },
            )],
        );
        let mut m = MoveMachine::new(&d);
        let mut rng = Rng::from_seed(1);
        assert_eq!(m.roll(&d, &mut rng, &NoEnv), Ok("A"));
        m.performed();
        assert_eq!(
            m.roll(&d, &mut rng, &NoEnv),
            Err(MoveError::NoFollowUp("A".to_string()))
        );
    }

    /// A monster that starts on `X` and then picks among `branches` (moves `X`, `Y`, `Z`, each
    /// followed by the random node `R`).
    fn random_def(branches: Vec<RandomBranch>) -> MonsterDef {
        def(
            "X",
            vec![
                ("X", mv("R")),
                ("Y", mv("R")),
                ("Z", mv("R")),
                ("R", StateDef::Random { branches }),
            ],
        )
    }

    #[test]
    fn a_random_branch_draws_one_next_float_of_the_weight_sum_on_the_ai_stream() {
        let d = random_def(vec![
            branch("X", Repeat::CanRepeatForever),
            branch("Y", Repeat::CanRepeatForever),
            branch("Z", Repeat::CanRepeatForever),
        ]);
        for seed in 0..40 {
            let mut mirror = Rng::from_seed(seed);
            let num = mirror.next_float_max(3.0);
            // The weights 1, 1, 1 come off the draw in order until it is 0 or less.
            let want = if num <= 1.0 {
                "X"
            } else if num - 1.0 <= 1.0 {
                "Y"
            } else {
                "Z"
            };
            let mut m = MoveMachine::new(&d);
            let mut rng = Rng::from_seed(seed);
            m.roll(&d, &mut rng, &NoEnv).unwrap();
            m.performed();
            assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), want, "seed {seed}");
            assert_eq!(rng.counter(), 1, "exactly one draw for one random node");
        }
    }

    #[test]
    fn a_move_that_cannot_repeat_has_no_weight_right_after_itself() {
        let d = random_def(vec![
            branch("X", Repeat::CannotRepeat),
            branch("Y", Repeat::CannotRepeat),
        ]);
        for seed in 0..60 {
            let moves = run(&d, &mut Rng::from_seed(seed), 12);
            assert!(
                moves.windows(2).all(|w| w[0] != w[1]),
                "seed {seed} repeated: {moves:?}"
            );
        }
    }

    #[test]
    fn a_move_used_only_once_never_comes_back() {
        let d = random_def(vec![
            branch("Y", Repeat::UseOnlyOnce),
            branch("Z", Repeat::CanRepeatForever),
        ]);
        let mut saw_y = false;
        for seed in 0..60 {
            let moves = run(&d, &mut Rng::from_seed(seed), 12);
            let ys = moves.iter().filter(|m| *m == "Y").count();
            assert!(ys <= 1, "seed {seed}: {moves:?}");
            saw_y |= ys == 1;
        }
        assert!(saw_y, "the branch must be reachable at all");
    }

    #[test]
    fn a_move_that_can_repeat_x_times_stops_at_x_in_a_row() {
        let d = random_def(vec![
            branch("Y", Repeat::CanRepeatXTimes(2)),
            branch("Z", Repeat::CanRepeatForever),
        ]);
        let mut longest = 0;
        for seed in 0..80 {
            let moves = run(&d, &mut Rng::from_seed(seed), 30);
            let mut streak = 0;
            for m in &moves {
                streak = if m == "Y" { streak + 1 } else { 0 };
                longest = longest.max(streak);
            }
        }
        assert_eq!(longest, 2, "Y repeats twice but never three times");
    }

    #[test]
    fn a_cooldown_keeps_a_move_out_for_that_many_moves() {
        let mut cooled = branch("Y", Repeat::CanRepeatForever);
        cooled.cooldown = 3;
        let d = random_def(vec![cooled, branch("Z", Repeat::CanRepeatForever)]);
        for seed in 0..60 {
            let moves = run(&d, &mut Rng::from_seed(seed), 30);
            for (i, m) in moves.iter().enumerate() {
                if m == "Y" {
                    assert!(
                        !moves[i.saturating_sub(3)..i].contains(&"Y".to_string()),
                        "seed {seed}: Y within 3 moves of Y in {moves:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn with_every_weight_zero_the_first_branch_wins_after_one_draw() {
        // `CanRepeatXTimes(0)` is weight 0 whatever the log holds.
        let d = random_def(vec![
            branch("Y", Repeat::CanRepeatXTimes(0)),
            branch("Z", Repeat::CanRepeatXTimes(0)),
        ]);
        let mut m = MoveMachine::new(&d);
        let mut rng = Rng::from_seed(3);
        m.roll(&d, &mut rng, &NoEnv).unwrap();
        m.performed();
        assert_eq!(m.roll(&d, &mut rng, &NoEnv).unwrap(), "Y");
        assert_eq!(rng.counter(), 1);
    }

    #[test]
    fn a_lambda_weight_comes_from_the_environment_or_is_an_error() {
        struct Heavy;
        impl MoveEnv for Heavy {
            fn condition(&self, _: &str, _: usize) -> Option<bool> {
                None
            }
            fn weight(&self, _: &str, branch: usize) -> Option<f32> {
                Some(if branch == 0 { 0.0 } else { 5.0 })
            }
        }
        let lambda = |to: &str| RandomBranch {
            to: to.to_string(),
            weight: None,
            repeat: Repeat::CanRepeatForever,
            cooldown: 0,
        };
        let d = random_def(vec![lambda("Y"), lambda("Z")]);
        let mut m = MoveMachine::new(&d);
        let mut rng = Rng::from_seed(9);
        m.roll(&d, &mut rng, &Heavy).unwrap();
        m.performed();
        // Weights 0 and 5: the draw is in [0, 5], so the first branch is taken only at exactly 0.
        assert_eq!(m.roll(&d, &mut rng, &Heavy).unwrap(), "Z");
        let mut m = MoveMachine::new(&d);
        m.roll(&d, &mut rng, &NoEnv).unwrap();
        m.performed();
        assert_eq!(
            m.roll(&d, &mut rng, &NoEnv),
            Err(MoveError::NoWeight {
                node: "R".to_string(),
                branch: 0
            })
        );
    }

    #[test]
    fn only_moves_are_logged_and_a_move_start_is_logged_at_once() {
        let d = random_def(vec![branch("Y", Repeat::CanRepeatForever)]);
        let mut m = MoveMachine::new(&d);
        assert_eq!(m.log(), ["X"]);
        let mut rng = Rng::from_seed(1);
        m.roll(&d, &mut rng, &NoEnv).unwrap();
        m.performed();
        m.roll(&d, &mut rng, &NoEnv).unwrap();
        assert_eq!(m.log(), ["X", "Y"], "the random node R is never logged");
    }

    /// A ring of three moves, a, b and c, for the stun tests.
    fn ring() -> MonsterDef {
        def("a", vec![("a", mv("b")), ("b", mv("c")), ("c", mv("a"))])
    }

    #[test]
    fn a_resumed_machine_is_on_the_announced_move_and_logs_only_it() {
        let def = ring();
        let mut m = MoveMachine::new(&def);
        m.resume_at(&def, "c", true).unwrap();
        assert_eq!(m.current(), "c");
        assert_eq!(m.log(), ["c"]);
        assert_eq!(
            m.resume_at(&def, "NOPE", true),
            Err(MoveError::MissingState("NOPE".to_string()))
        );
        assert_eq!(m.current(), "c", "an unknown id changes nothing");
    }

    #[test]
    fn a_resumed_machine_leaves_its_first_move_only_once_one_was_performed() {
        let def = ring();
        let mut rng = Rng::from_seed(1);
        let mut fresh = MoveMachine::new(&def);
        fresh.resume_at(&def, "b", false).unwrap();
        assert_eq!(fresh.roll(&def, &mut rng, &NoEnv).unwrap(), "b");
        let mut later = MoveMachine::new(&def);
        later.resume_at(&def, "b", true).unwrap();
        assert_eq!(later.roll(&def, &mut rng, &NoEnv).unwrap(), "c");
    }

    #[test]
    fn a_resumed_stunned_machine_follows_up_to_the_move_it_was_on() {
        let def = ring();
        let mut rng = Rng::from_seed(1);
        let mut m = MoveMachine::new(&def);
        m.resume_at(&def, "b", true).unwrap();
        m.resume_at(&def, STUNNED, true).unwrap();
        assert_eq!(m.current(), STUNNED);
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), STUNNED);
        m.performed();
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), "b");
    }

    #[test]
    fn a_stun_shows_stunned_and_then_resumes_the_announced_move() {
        // `Creature.StunInternal`: `STUNNED` follows up to `stateLog.Last()`, the announced move.
        let def = ring();
        let mut rng = Rng::from_seed(1);
        let mut m = MoveMachine::new(&def);
        m.performed();
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), "b");
        assert!(m.stun(&def).unwrap());
        assert_eq!(m.current(), STUNNED);
        // The stunned turn: nothing was rolled away from it yet.
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), STUNNED);
        m.performed();
        assert_eq!(
            m.roll(&def, &mut rng, &NoEnv).unwrap(),
            "b",
            "the announced move"
        );
        m.performed();
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), "c");
    }

    #[test]
    fn a_stun_into_a_named_move_resumes_that_move_not_the_announced_one() {
        // `Creature.StunInternal` with a `nextMoveId` (Terror Eel's Shriek).
        let def = ring();
        let mut rng = Rng::from_seed(1);
        let mut m = MoveMachine::new(&def);
        m.performed();
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), "b");
        assert!(m.stun_into(&def, Some("c")).unwrap());
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), STUNNED);
        m.performed();
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), "c");
        m.performed();
        assert_eq!(
            m.roll(&def, &mut rng, &NoEnv).unwrap(),
            "a",
            "the ring goes on"
        );
    }

    #[test]
    fn a_stun_into_an_unknown_move_is_an_error_and_changes_nothing() {
        let def = ring();
        let mut rng = Rng::from_seed(1);
        let mut m = MoveMachine::new(&def);
        m.performed();
        m.roll(&def, &mut rng, &NoEnv).unwrap();
        assert_eq!(
            m.stun_into(&def, Some("zzz")),
            Err(MoveError::MissingState("zzz".to_string()))
        );
        assert_eq!(m.current(), "b");
    }

    #[test]
    fn the_resumed_move_is_logged_again_but_stunned_itself_is_not() {
        // `ForceCurrentState` logs nothing, but the roll out of `STUNNED` logs the first logged
        // state it passes, which is the resumed move.
        let def = ring();
        let mut rng = Rng::from_seed(1);
        let mut m = MoveMachine::new(&def);
        m.performed();
        m.roll(&def, &mut rng, &NoEnv).unwrap();
        assert_eq!(m.log(), ["a", "b"]);
        m.stun(&def).unwrap();
        assert_eq!(m.log(), ["a", "b"]);
        m.performed();
        m.roll(&def, &mut rng, &NoEnv).unwrap();
        assert_eq!(m.log(), ["a", "b", "b"]);
    }

    #[test]
    fn a_second_stun_before_the_first_was_performed_changes_nothing() {
        // `SetMoveImmediate` needs `NextMove.CanTransitionAway`, and `STUNNED` must be performed once.
        let def = ring();
        let mut m = MoveMachine::new(&def);
        m.performed();
        assert!(m.stun(&def).unwrap());
        assert!(!m.stun(&def).unwrap());
        assert_eq!(m.current(), STUNNED);
    }

    #[test]
    fn a_move_that_must_be_performed_once_cannot_be_stunned_before_it_was() {
        let def = def("a", vec![("a", must_perform("b")), ("b", mv("a"))]);
        let mut m = MoveMachine::new(&def);
        assert!(!m.stun(&def).unwrap());
        assert_eq!(m.current(), "a");
        m.performed();
        assert!(m.stun(&def).unwrap());
    }

    #[test]
    fn a_stun_before_any_move_was_performed_keeps_stunned_until_it_is() {
        // `FindNextMoveState` does not leave a move before the first one was performed, and the
        // synthetic `STUNNED` is a move, so a roll leaves it where it is.
        let def = ring();
        let mut rng = Rng::from_seed(1);
        let mut m = MoveMachine::new(&def);
        assert!(m.stun(&def).unwrap());
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), STUNNED);
        m.performed();
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), "a");
    }

    #[test]
    fn a_revive_shows_revive_move_and_resumes_the_announced_move() {
        // `IllusionPower.AfterDeath`: `REVIVE_MOVE` follows up to `StateLog.Last()`, like a stun.
        let def = ring();
        let mut rng = Rng::from_seed(1);
        let mut m = MoveMachine::new(&def);
        m.performed();
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), "b");
        assert!(m.revive(&def).unwrap());
        assert_eq!(m.current(), REVIVE);
        // The revive must be performed once before the machine leaves it.
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), REVIVE);
        m.performed();
        assert_eq!(
            m.roll(&def, &mut rng, &NoEnv).unwrap(),
            "b",
            "the announced move"
        );
        m.performed();
        assert_eq!(m.roll(&def, &mut rng, &NoEnv).unwrap(), "c");
    }

    #[test]
    fn a_stun_cannot_replace_a_revive_that_was_not_performed() {
        // `SetMoveImmediate` is ignored while `NextMove` is a must-perform-once move that has not
        // been performed.
        let def = ring();
        let mut m = MoveMachine::new(&def);
        m.performed();
        assert!(m.revive(&def).unwrap());
        assert!(!m.stun(&def).unwrap());
        assert_eq!(m.current(), REVIVE);
        assert!(!m.revive(&def).unwrap());
    }
}
