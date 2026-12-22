//! What a run reads before its first batch, and the proof a resume reads the same (ruling
//! R-a4): `initialState` and `currentParameters` are called once per attempt, hashed, and on
//! a re-claim compared with the hashes the first attempt stored, with the module's and the
//! definition's (`spec_hash`) and the control schema's (`control_schema_revision`). A mismatch fails the run
//! rather than mixing two data snapshots in one answer.

use chrono::{DateTime, Utc};
use entity::decision_runs;
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionModuleSession};
use serde_json::{Value, json};

use super::definition::{Definition, hash_json, parameter_space};
use super::store::PinnedInputs;

pub const INITIAL_STATE: &str = "initialState";
pub const CURRENT_PARAMETERS: &str = "currentParameters";

/// The resume refusal (ruling R-a4).
pub const INPUTS_CHANGED: &str = "inputs changed since the run started; start a new run";
/// The same, for the spec: a recompile of the run's revision resolved another one.
pub const SPEC_CHANGED: &str = "the decision changed since the run started; start a new run";
/// The same, for the control schema the decision's parameters resolve against.
pub const CONTROL_SCHEMA_CHANGED: &str =
    "the control schema changed since the run started; start a new run";
/// The same, for the module: a resume must not finish a run with a different build's code.
pub const MODULE_CHANGED: &str =
    "the decision module changed since the run started; start a new run";

/// The loaders' answers, as read.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub initial: Value,
    pub current: Value,
    pub read_at: DateTime<Utc>,
}

/// Call both loaders. Blocks. `opts`, when given, is each loader's last argument: a
/// backtest's `{ asOf }` (`currentParameters(ctx, opts)`, `initialState(ctx, entities,
/// opts)`); a run of today passes none, as before.
pub fn read_loaders(
    session: &mut dyn DecisionModuleSession,
    entities: &[String],
    opts: Option<Value>,
) -> Result<Loaded, DecisionCallError> {
    let read_at = Utc::now();
    let (current_args, initial_args) = match opts {
        Some(o) => (json!([o]), json!([entities, o])),
        None => (json!([]), json!([entities])),
    };
    let current = session.call_json(CURRENT_PARAMETERS, current_args)?;
    let initial = session.call_json(INITIAL_STATE, initial_args)?;
    Ok(Loaded {
        initial,
        current,
        read_at,
    })
}

/// What this attempt read, as the run row stores it.
pub fn pinned(def: &Definition, module_hash: &str, loaded: &Loaded) -> PinnedInputs {
    let at = loaded.read_at.to_rfc3339();
    let inputs_as_of = json!({ INITIAL_STATE: at, CURRENT_PARAMETERS: at });
    PinnedInputs {
        seed: def.spec.seed as i64,
        spec_hash: def.spec_hash.clone(),
        control_schema_revision: def.control_schema_revision.clone(),
        module_hash: module_hash.to_string(),
        initial_state_hash: hash_json(&loaded.initial),
        current_parameters_hash: hash_json(&loaded.current),
        issued_at: super::airdynamic_record::issued_at(&inputs_as_of, loaded.read_at),
        inputs_as_of,
        parameter_space: parameter_space(&def.spec),
    }
}

/// What to do with this attempt's reads, given the run row.
#[derive(Debug, PartialEq, Eq)]
pub enum PinStep {
    /// The first start: store them.
    Store,
    /// A resume that read the same.
    Same,
    /// A resume that read something else: fail with this.
    Changed(&'static str),
}

/// A run whose hashes are still empty (as queued) has never started.
pub fn compare(run: &decision_runs::Model, now: &PinnedInputs) -> PinStep {
    if run.initial_state_hash.is_empty() {
        return PinStep::Store;
    }
    if run.module_hash != now.module_hash {
        return PinStep::Changed(MODULE_CHANGED);
    }
    if run.spec_hash != now.spec_hash {
        return PinStep::Changed(SPEC_CHANGED);
    }
    if run.control_schema_revision != now.control_schema_revision {
        return PinStep::Changed(CONTROL_SCHEMA_CHANGED);
    }
    let same = run.initial_state_hash == now.initial_state_hash
        && run.current_parameters_hash == now.current_parameters_hash;
    match same {
        true => PinStep::Same,
        false => PinStep::Changed(INPUTS_CHANGED),
    }
}
