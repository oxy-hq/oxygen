//! The engine's side of the columnar wire to a decision module (ruling R-a3),
//! and the JSON the loaders answer ([`loaders`]).
//!
//! The wire itself (one packed little-endian `f64` buffer plus a JSON header
//! naming each column's `[offset, len]` in `f64` elements, both ways) is
//! `oxy_decision_wire::wire`, the same code the isolate's
//! `transport` reads it with. What is here is which columns the engine sends
//! and what it accepts back.
//!
//! **[format]** The groups a batch carries and an answer may hold:
//!
//! | call | in | out |
//! |---|---|---|
//! | policy | `state`, `history` (`rows × historyLength`, oldest first), `known.history` (real values per row), `forecast` (`entities × forecastSteps`), `attributes`, `parameters`, `action` (set so far) | `action` |
//! | businessLogic | `state`, `action`, `inputs`, `attributes`, `parameters`, `causal`, `arrivals` | `state`, `outputs`, `schedule` (qty per delay line), `scheduleLag` (lag per delay line) |
//!
//! `shape` carries `rows`, `candidates`, `scenarios`, `entities`, and for a
//! policy `historyLength` and `forecastSteps`. Every group is sent, empty
//! when it has no columns. `keys` names the rows (each entity's key, each
//! scenario's id): the isolate seeds `batch.random(row)` from them (review M3).

use std::collections::{BTreeMap, BTreeSet};

use oxy_decision::frame::BatchShape;
use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut};
use oxy_decision::spec::StateType;
use oxy_decision::{DecisionSpec, Frame, PolicyBatch};
use oxy_decision_wire::wire::{BatchBuilder, decode_columns};

pub mod loaders;

pub use loaders::{
    CurrentParameters, current_parameters_from_json, decode_candidate, encode_candidate,
    encode_candidates, encode_value, initial_state_from_json,
};

/// A batch at step `t` over `shape`'s rows, which `entities` × `scenarios` name.
fn builder(t: usize, shape: BatchShape, entities: &[String], scenarios: &[u32]) -> BatchBuilder {
    let mut b = BatchBuilder::new(t as f64, shape.rows());
    b.shape("candidates", shape.candidates.into())
        .shape("scenarios", shape.scenarios.into())
        .shape("entities", shape.entities.into())
        .keys(entities, scenarios);
    b
}

fn frame(b: &mut BatchBuilder, group: &str, frame: &Frame) {
    b.group(group);
    for name in frame.names() {
        b.column(group, name, frame.get(name).unwrap_or_default());
    }
}

fn map(b: &mut BatchBuilder, group: &str, map: &BTreeMap<String, Vec<f64>>) {
    b.group(group);
    for (name, values) in map {
        b.column(group, name, values);
    }
}

/// A policy's batch, packed.
pub fn encode_policy_batch(batch: &PolicyBatch<'_>) -> (String, Vec<u8>) {
    let mut b = builder(batch.t, batch.shape, batch.entities, batch.scenarios);
    b.shape("historyLength", batch.history.length.into()).shape(
        "forecastSteps",
        batch.forecast.map_or(0, |f| f.steps).into(),
    );
    frame(&mut b, "state", batch.state);
    map(&mut b, "history", &batch.history.series);
    b.group("known");
    if !batch.history.series.is_empty() {
        let known: Vec<f64> = batch.history.known.iter().map(|&k| f64::from(k)).collect();
        b.column("known", "history", &known);
    }
    b.group("forecast");
    if let Some(forecast) = batch.forecast {
        map(&mut b, "forecast", &forecast.series);
    }
    frame(&mut b, "attributes", batch.attributes);
    frame(&mut b, "parameters", batch.parameters);
    frame(&mut b, "action", batch.actions);
    b.finish()
}

/// Coded business logic's batch, packed.
pub fn encode_business_logic_batch(batch: &BusinessLogicBatch<'_>) -> (String, Vec<u8>) {
    let mut b = builder(batch.t, batch.shape, batch.entities, batch.scenarios);
    frame(&mut b, "state", batch.state);
    frame(&mut b, "action", batch.actions);
    frame(&mut b, "inputs", batch.inputs);
    frame(&mut b, "attributes", batch.attributes);
    frame(&mut b, "parameters", batch.parameters);
    frame(&mut b, "causal", batch.causal);
    map(&mut b, "arrivals", batch.arrivals);
    b.finish()
}

/// An answer's columns by group, every one already checked by the isolate to
/// hold one value per row.
type Groups = BTreeMap<String, BTreeMap<String, Vec<f64>>>;

fn decode_groups(header: &str, data: &[u8]) -> Result<Groups, String> {
    decode_columns(header, data).map(|c| c.into_groups())
}

/// Refuse any group of `groups` not in `allowed`.
fn only_groups(groups: &Groups, allowed: &[&str]) -> Result<(), String> {
    match groups.keys().find(|g| !allowed.contains(&g.as_str())) {
        Some(extra) => Err(format!(
            "returned an unknown column group `{extra}` (expected {})",
            allowed.join(", ")
        )),
        None => Ok(()),
    }
}

fn into_frame(
    rows: usize,
    group: &str,
    columns: BTreeMap<String, Vec<f64>>,
) -> Result<Frame, String> {
    let mut frame = Frame::new(rows);
    for (name, values) in columns {
        frame
            .insert(&name, values)
            .map_err(|e| format!("{group}: {e}"))?;
    }
    Ok(frame)
}

/// A policy's answer: its `action` columns, one value per row. No other group
/// is allowed, and the `action` group must be there.
pub fn decode_frame(header: &str, data: &[u8], rows: usize) -> Result<Frame, String> {
    let mut groups = decode_groups(header, data)?;
    only_groups(&groups, &["action"])?;
    let action = groups
        .remove("action")
        .ok_or_else(|| "returned no `action` columns".to_string())?;
    into_frame(rows, "action", action)
}

/// What coded business logic must answer, from the spec: every `int` /
/// `number` state field and every output, and schedules only on delay lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Contract {
    pub state: BTreeSet<String>,
    pub outputs: BTreeSet<String>,
    pub delay_lines: BTreeSet<String>,
}

impl Contract {
    pub fn of(spec: &DecisionSpec) -> Self {
        let fields = |delay: bool| {
            (spec.state.iter())
                .filter(|(_, ty)| (**ty == StateType::Delay) == delay)
                .map(|(name, _)| name.clone())
                .collect()
        };
        Self {
            state: fields(false),
            outputs: spec.outputs.iter().cloned().collect(),
            delay_lines: fields(true),
        }
    }
}

/// Exactly the `expected` columns: a missing one or an unknown one is named.
fn exactly(
    kind: &str,
    columns: &BTreeMap<String, Vec<f64>>,
    expected: &BTreeSet<String>,
) -> Result<(), String> {
    if let Some(missing) = expected.iter().find(|n| !columns.contains_key(*n)) {
        return Err(format!("returned no {kind} column `{missing}`"));
    }
    if let Some(extra) = columns.keys().find(|n| !expected.contains(*n)) {
        return Err(format!("returned an unknown {kind} column `{extra}`"));
    }
    Ok(())
}

/// Coded business logic's answer: the next state, this step's outputs, and
/// per delay line the `(qty, lag)` to put in flight — `schedule.<line>` and
/// `scheduleLag.<line>`, always both.
pub fn decode_business_logic_out(
    header: &str,
    data: &[u8],
    rows: usize,
    contract: &Contract,
) -> Result<BusinessLogicOut, String> {
    let mut groups = decode_groups(header, data)?;
    only_groups(&groups, &["state", "outputs", "schedule", "scheduleLag"])?;
    let state = groups.remove("state").unwrap_or_default();
    let outputs = groups.remove("outputs").unwrap_or_default();
    exactly("state", &state, &contract.state)?;
    exactly("output", &outputs, &contract.outputs)?;
    let qty = groups.remove("schedule").unwrap_or_default();
    let mut lag = groups.remove("scheduleLag").unwrap_or_default();
    if let Some(line) = lag.keys().find(|l| !qty.contains_key(*l)) {
        return Err(format!(
            "scheduleLag.{line} has no schedule.{line} beside it"
        ));
    }
    let mut schedule = BTreeMap::new();
    for (line, qty) in qty {
        if !contract.delay_lines.contains(&line) {
            return Err(format!("schedule.{line} names no delay line"));
        }
        let lag = lag
            .remove(&line)
            .ok_or_else(|| format!("schedule.{line} has no scheduleLag.{line} beside it"))?;
        schedule.insert(line, (qty, lag));
    }
    Ok(BusinessLogicOut {
        state: into_frame(rows, "state", state)?,
        outputs: into_frame(rows, "outputs", outputs)?,
        schedule,
    })
}
