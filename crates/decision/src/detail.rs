//! Per-entity, per-step detail summarized across scenarios (design §4.6).
//!
//! A run keeps a [`Detail`] per candidate: rows `scenario × entities + entity` in every
//! frame of every step. The planner sees one [`DetailRow`] per candidate × entity × step ×
//! field instead, holding the type-7 quantiles of that cell over the scenarios.

use std::collections::BTreeMap;

use crate::metrics::{quantile, quantile_key};
use crate::spec::DecisionSpec;
use crate::step::{Detail, StepRecord};

/// One field of one entity at one step, across scenarios.
#[derive(Clone, Debug, PartialEq)]
pub struct DetailRow {
    /// The position in `details`: 0 is the baseline, then the others in order.
    pub candidate: usize,
    pub entity: String,
    pub t: usize,
    /// `state.x` (after the step), `inputs.x`, `actions.x` or `outputs.x`.
    pub field: String,
    /// By [`quantile_key`] (`p50`); `None` when the cell is not a finite number.
    pub quantiles: BTreeMap<String, Option<f64>>,
}

/// Summarize `details` (one per candidate, rows `scenario × entities + entity`) over the
/// spec's scenarios. Rows come candidate by candidate, then entity, step, field.
pub fn summarize_detail(
    spec: &DecisionSpec,
    entities: &[String],
    details: &[Detail],
    quantiles: &[f64],
) -> Vec<DetailRow> {
    let scenarios = spec.scenarios as usize;
    let mut rows = vec![];
    for (candidate, detail) in details.iter().enumerate() {
        for (e, entity) in entities.iter().enumerate() {
            for step in &detail.steps {
                for (field, col) in fields(step) {
                    let mut values: Vec<f64> = (0..scenarios)
                        .filter_map(|s| col.get(s * entities.len() + e).copied())
                        .collect();
                    values.sort_by(f64::total_cmp);
                    rows.push(DetailRow {
                        candidate,
                        entity: entity.clone(),
                        t: step.t,
                        field,
                        quantiles: quantiles
                            .iter()
                            .map(|&q| {
                                let v = quantile(&values, q).filter(|v| v.is_finite());
                                (quantile_key(q), v)
                            })
                            .collect(),
                    });
                }
            }
        }
    }
    rows
}

/// Every column of the step with its field name.
fn fields(step: &StepRecord) -> Vec<(String, &[f64])> {
    let scoped = [
        ("state", &step.state_after),
        ("inputs", &step.inputs),
        ("actions", &step.actions),
        ("outputs", &step.outputs),
    ];
    let mut out = vec![];
    for (scope, frame) in scoped {
        for name in frame.names() {
            out.push((
                format!("{scope}.{name}"),
                frame.get(name).unwrap_or_default(),
            ));
        }
    }
    out
}
