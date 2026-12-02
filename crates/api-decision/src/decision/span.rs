//! What a run's metric totals sum over. A metric is a per-scenario total over every entity the
//! run simulated and every step of its horizon; an experiment reads an effect per unit-period,
//! so whoever turns one into the other needs both counts. The entities are the ones the run
//! pinned on its first start ([`store::pinned_entities`]), the horizon the spec it ran.

use entity::decision_runs;
use oxy_decision::DecisionSpec;
use oxy_decision::spec::StepUnit;
use serde::Serialize;

use super::{definition, store};

/// `run.span` on the poll view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunSpan {
    /// How many entities the run simulated; `null` when withheld from a caller narrowed away
    /// from some of them (it is a count over every one).
    pub entities: Option<usize>,
    /// The decision's `entities.key`: what one entity is.
    pub entity_key: String,
    /// Horizon steps each scenario ran.
    pub periods: usize,
    /// `hour` | `day` | `week`.
    pub step: &'static str,
}

/// The span of `run` under `spec`, the spec it ran. `None` before the run pins its entities,
/// and for a backtest, which replays a window rather than `spec`'s horizon.
pub fn span_of(run: &decision_runs::Model, spec: &DecisionSpec) -> Option<RunSpan> {
    if run.mode == "backtest" {
        return None;
    }
    let entities = store::pinned_entities(run).ok().flatten()?;
    Some(RunSpan {
        entities: Some(entities.len()),
        entity_key: spec.entities.key.clone(),
        periods: spec.horizon.length,
        step: step_name(spec.horizon.step),
    })
}

fn step_name(step: StepUnit) -> &'static str {
    match step {
        StepUnit::Hour => "hour",
        StepUnit::Day => "day",
        StepUnit::Week => "week",
    }
}

/// [`span_of`] with the spec read at the run's revision. A definition that no longer loads
/// leaves the span unknown rather than failing the read.
pub async fn load(run: &decision_runs::Model) -> Option<RunSpan> {
    // Nothing to count yet, or nothing the spec's horizon describes: skip the read.
    if run.entities.is_none() || run.mode == "backtest" {
        return None;
    }
    match definition::load(run.revision_id, &run.decision_name).await {
        Ok(def) => span_of(run, &def.spec),
        Err(e) => {
            tracing::debug!(run_id = %run.run_id, error = %e, "decision run span: spec unreadable");
            None
        }
    }
}
