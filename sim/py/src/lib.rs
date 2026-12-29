//! Python bindings for the combat simulator (plan step 4.6a).
//!
//! Sits at the end of the offline data flow (data -> sim -> **this module** -> `bot/agents`): the
//! Phase 5 search agents drive the Rust sim from Python through it. The Python module is called
//! `sts2_sim`, not `sim`, so it cannot be mistaken for the repo's `sim/` directory.
//!
//! 4.6a builds a fight from a recorded fixture (the offline replay entry); 4.6b builds one from a
//! live bridge state (`Combat.from_live_state`, the play entry, which never sees the true draw
//! order or the game's RNG).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyAny;
use serde_json::{Value, json};
use sim_core::combat::{Combat as SimCombat, FightState, PlayOutcome};
use sim_core::live;
use sim_core::replay::{self, Dbs as SimDbs, EnemyView, SlotMap, Snapshot, View};

/// The game version the simulator's data and fixtures are for.
#[pyfunction]
fn game_version() -> &'static str {
    replay::VERSION
}

/// The version of the simulator crate, which results are tagged with beside the game version.
#[pyfunction]
fn crate_version() -> &'static str {
    sim_core::crate_version()
}

fn value_error(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn to_py(py: Python<'_>, value: &Value) -> PyResult<Py<PyAny>> {
    pythonize::pythonize(py, value)
        .map(Bound::unbind)
        .map_err(value_error)
}

fn cards_json(cards: &[(String, u8)]) -> Value {
    cards.iter().map(|(id, up)| json!([id, up])).collect()
}

fn enemy_json(e: &EnemyView) -> Value {
    json!({ "hp": e.hp, "block": e.block, "move_id": e.move_id, "powers": e.powers })
}

/// A [`View`] as plain JSON, one shape for the sim's view and a logged state's, so Python can
/// compare the two with `==`. Cards are `[id, upgrade]` pairs and enemies are keyed by combat id.
fn view_json(v: &View) -> Value {
    let enemies: serde_json::Map<String, Value> = v
        .enemies
        .iter()
        .map(|(id, e)| (id.to_string(), enemy_json(e)))
        .collect();
    let potions: serde_json::Map<String, Value> = v
        .potions
        .iter()
        .map(|(slot, id)| (slot.to_string(), json!(id)))
        .collect();
    json!({
        "hp": v.hp, "max_hp": v.max_hp, "block": v.block, "energy": v.energy,
        "hand": cards_json(&v.hand), "draw": cards_json(&v.draw),
        "discard": cards_json(&v.discard), "exhaust": cards_json(&v.exhaust),
        "powers": v.powers, "potions": potions,
        "choice": v.choice.as_deref().map(cards_json),
        "enemies": enemies,
    })
}

/// The game data and effect programs, loaded once and shared by every fight.
#[pyclass]
struct Dbs {
    inner: Arc<SimDbs>,
}

#[pymethods]
impl Dbs {
    /// Loads the data of [`game_version`]; `sim_root` is the repo's `sim/` directory.
    #[new]
    fn new(sim_root: &str) -> PyResult<Self> {
        let inner = SimDbs::load(Path::new(sim_root)).map_err(value_error)?;
        Ok(Dbs {
            inner: Arc::new(inner),
        })
    }

    /// The game version the loaded data is for.
    #[getter]
    fn version(&self) -> &'static str {
        replay::VERSION
    }
}

/// One fight of the simulator, with the map from the game's combat ids to its enemy indices.
#[pyclass]
struct Combat {
    inner: SimCombat,
    map: SlotMap,
}

fn outcome_text(outcome: &PlayOutcome) -> &'static str {
    match outcome {
        PlayOutcome::Done => "done",
        PlayOutcome::NeedsChoice(_) => "needs_choice",
    }
}

#[pymethods]
impl Combat {
    /// Builds the fight a recorded fixture starts with, before turn 1 (call `start_turn`).
    ///
    /// The fixture carries the game's own RNG streams, so the fight has the true draw order: this
    /// is the offline replay entry and must never be used to play (4.6b's `from_live_state` is
    /// the play entry, which hides the draw order).
    #[staticmethod]
    fn from_fixture(path: &str, dbs: &Dbs) -> PyResult<Self> {
        let fight = replay::load(&PathBuf::from(path)).map_err(value_error)?;
        let inner = replay::setup(&fight, &dbs.inner).map_err(value_error)?;
        Ok(Combat {
            map: SlotMap::of(&fight),
            inner,
        })
    }

    /// Builds the fight a bridge state in the player's play phase shows (the play entry).
    ///
    /// `state` is the bridge's state with the mod's `debug` blocks and `snapshot` the fight's
    /// `GET /combat_snapshot`, used only for what is fixed and public (encounter, room, monster
    /// flags, potion slots, enchantments). The draw pile is its cards shuffled with `seed`, and all
    /// RNG streams are seeded from it: the true draw order and the game's RNG are never read.
    /// Do not call `start_turn`; the fight is already in the player's turn. A state outside the
    /// play phase, another game version, or a card, power or monster the sim lacks is a
    /// `ValueError` naming it.
    #[staticmethod]
    fn from_live_state(
        state: &Bound<'_, PyAny>,
        snapshot: &Bound<'_, PyAny>,
        seed: u64,
        dbs: &Dbs,
    ) -> PyResult<Self> {
        let state: Value = pythonize::depythonize(state).map_err(value_error)?;
        let snapshot: Snapshot = pythonize::depythonize(snapshot).map_err(value_error)?;
        let (inner, map) =
            live::from_live_state(&state, &snapshot, seed, &dbs.inner).map_err(value_error)?;
        Ok(Combat { inner, map })
    }

    /// Begins turn 1: draws the hand and rolls the monsters' first moves.
    fn start_turn(&mut self) {
        self.inner.start_turn();
    }

    /// Plays the hand card at `hand_index` on the enemy at sim index `target`, if it takes one.
    /// Returns `"done"`, or `"needs_choice"` when the card asks for a pick (`pending_choice`).
    #[pyo3(signature = (hand_index, target=None))]
    fn play(&mut self, hand_index: usize, target: Option<usize>) -> PyResult<&'static str> {
        let out = self.inner.play(hand_index, target).map_err(value_error)?;
        Ok(outcome_text(&out))
    }

    /// Uses the potion in belt `slot`; outcomes as for `play`.
    #[pyo3(signature = (slot, target=None))]
    fn use_potion(&mut self, slot: usize, target: Option<usize>) -> PyResult<&'static str> {
        let out = self.inner.use_potion(slot, target).map_err(value_error)?;
        Ok(outcome_text(&out))
    }

    /// Ends the player's turn and runs the enemies' turn and the next turn's start.
    fn end_turn(&mut self) -> PyResult<&'static str> {
        let out = self.inner.end_turn().map_err(value_error)?;
        Ok(outcome_text(&out))
    }

    /// Answers the open choice with the cards (by uid) picked; an empty list skips where allowed.
    fn choose(&mut self, picks: Vec<u32>) -> PyResult<&'static str> {
        let out = self.inner.choose(&picks).map_err(value_error)?;
        Ok(outcome_text(&out))
    }

    /// The open choice as `{kind, options: [{uid, id, upgrade}], single_pick}`, or `None`.
    fn pending_choice(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let Some(choice) = self.inner.pending_choice() else {
            return Ok(None);
        };
        let options: Vec<Value> = replay::sim_choice_cards(&self.inner)
            .into_iter()
            .map(|(uid, id, upgrade)| json!({ "uid": uid, "id": id, "upgrade": upgrade }))
            .collect();
        let value = json!({
            "kind": format!("{:?}", choice.kind),
            "options": options,
            "single_pick": choice.single_pick(),
        });
        to_py(py, &value).map(Some)
    }

    /// What the fight shows, in the shape `view_of_logged` returns for a logged state.
    fn view(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_py(py, &view_json(&replay::view_of_sim(&self.inner, &self.map)))
    }

    /// `"ongoing"`, `"won"` or `"lost"`.
    fn state(&self) -> &'static str {
        match self.inner.state() {
            FightState::Ongoing => "ongoing",
            FightState::Won => "won",
            FightState::Lost => "lost",
        }
    }

    /// The sim enemy index of the game's creature `combat_id`, or `None` if the fight lacks it.
    fn enemy_index(&self, combat_id: u32) -> Option<usize> {
        self.map.index(combat_id)
    }

    /// An independent copy of the fight, for search.
    fn copy(&self) -> Combat {
        Combat {
            inner: self.inner.clone(),
            map: self.map.clone(),
        }
    }

    /// What the sim could not model so far, as it reports it.
    fn unmodelled(&self) -> Vec<String> {
        self.inner.unmodelled().to_vec()
    }
}

/// The view of a logged compact state, or `None` if the state has no combat view.
#[pyfunction]
fn view_of_logged(py: Python<'_>, state: &Bound<'_, PyAny>) -> PyResult<Option<Py<PyAny>>> {
    let state: Value = pythonize::depythonize(state).map_err(value_error)?;
    replay::view_of_logged(&state)
        .map(|v| to_py(py, &view_json(&v)))
        .transpose()
}

/// Replays a whole fixture against the sim and reports the agreement: `name`, `encounter`,
/// `planned`, `compared`, `agreed`, `divergence` (`None` or `{state, action, diffs}`),
/// `unmodelled` and `group` (`[character, act]`).
#[pyfunction]
fn replay_fight(py: Python<'_>, path: &str, dbs: &Dbs) -> PyResult<Py<PyAny>> {
    let path = PathBuf::from(path);
    let fight = replay::load(&path).map_err(value_error)?;
    let name = path
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let r = replay::replay_fight(&name, &fight, &dbs.inner).map_err(value_error)?;
    let divergence = r
        .divergence
        .as_ref()
        .map(|d| json!({ "state": d.state, "action": d.action, "diffs": d.diffs }));
    to_py(
        py,
        &json!({
            "name": r.name, "encounter": r.encounter, "planned": r.planned,
            "compared": r.compared, "agreed": r.agreed, "divergence": divergence,
            "unmodelled": r.unmodelled,
            "group": [r.group.character, r.group.act],
        }),
    )
}

/// The `(character, act)` group of a fixture file (a schema 2 file is Act 1).
#[pyfunction]
fn fixture_group(path: &str) -> PyResult<(String, u8)> {
    let group = replay::load(&PathBuf::from(path))
        .map_err(value_error)?
        .group();
    Ok((group.character, group.act))
}

/// The groups whose 99% floor the differential test asserts
/// (`sim/tests/fixtures/<version>/asserted_groups.json`), as `(character, act)` pairs; `sim_root`
/// is the `sim/` directory.
#[pyfunction]
fn asserted_groups(sim_root: &str) -> PyResult<Vec<(String, u8)>> {
    let asserted = replay::asserted_groups(&PathBuf::from(sim_root)).map_err(value_error)?;
    Ok(asserted
        .groups
        .into_iter()
        .map(|g| (g.character, g.act))
        .collect())
}

/// The `sts2_sim` Python module.
#[pymodule]
fn sts2_sim(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(game_version, m)?)?;
    m.add_function(wrap_pyfunction!(crate_version, m)?)?;
    m.add_function(wrap_pyfunction!(view_of_logged, m)?)?;
    m.add_function(wrap_pyfunction!(replay_fight, m)?)?;
    m.add_function(wrap_pyfunction!(fixture_group, m)?)?;
    m.add_function(wrap_pyfunction!(asserted_groups, m)?)?;
    m.add_class::<Dbs>()?;
    m.add_class::<Combat>()?;
    Ok(())
}
