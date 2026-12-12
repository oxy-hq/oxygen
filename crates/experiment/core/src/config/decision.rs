//! `outcome.decision`: the decision run whose suggestion this experiment tests, and the
//! gain it predicted, frozen with the design so the report can set it against the
//! measurement (`internal-docs/experiments.md` § Testing a decision's suggestion).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A decision's predicted effect of its candidate over the then-live parameters, already
/// expressed in the experiment's estimand: the target's own units per unit-period (per
/// unit-day at day grain). The conversion from the decision's simulated metric is the
/// author's, made before registration; the platform checks only that the numbers are
/// usable and that the outcome is read in units, not as a share.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionPrediction {
    /// The decision's `name:`.
    pub name: String,
    /// The optimize (or evaluate) run the candidate came from.
    pub run_id: String,
    /// The candidate's ordinal in that run (0 is the baseline, so never 0 here).
    pub candidate: u32,
    /// The decision metric the prediction was taken from, for the record.
    pub metric: String,
    /// The predicted effect per unit-period, in the target's units.
    pub predicted: f64,
    /// The simulated range around it, when the run gave one. Both or neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicted_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicted_high: Option<f64>,
    /// The parameters the candidate changes, each from its live value to the
    /// candidate's, frozen so the lever applies exactly what was predicted: an
    /// `on` flip hands the automation every `to`, an `off` flip every `from`, as
    /// `{{ parameters }}`. Empty: the lever's automations carry the values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, ParameterChange>,
}

/// One parameter's move: the live value and the candidate's. Each is a number,
/// a string or a boolean, as the decision's control schema types it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParameterChange {
    pub from: Value,
    pub to: Value,
}

impl DecisionPrediction {
    /// The values a lever flip to `on` (the candidate's) or `off` (the live ones)
    /// applies; `None` when the design froze none.
    pub fn parameters_for(&self, on: bool) -> Option<BTreeMap<&str, &Value>> {
        (!self.parameters.is_empty()).then(|| {
            self.parameters
                .iter()
                .map(|(k, c)| (k.as_str(), if on { &c.to } else { &c.from }))
                .collect()
        })
    }
}
