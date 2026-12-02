//! `outcome.decision`: a decision's frozen prediction must be a number the report
//! can set against the measurement.

use super::ConfigError;
use serde_json::Value;

use crate::config::{DecisionPrediction, ExperimentConfig, Scale};

fn refuse(out: &mut Vec<ConfigError>, field: &str, problem: &str) {
    out.push(ConfigError::DecisionPrediction {
        field: format!("outcome.decision.{field}"),
        problem: problem.to_string(),
    });
}

pub(super) fn check_decision(c: &ExperimentConfig, out: &mut Vec<ConfigError>) {
    let Some(d) = &c.outcome.decision else {
        return;
    };
    for (field, value) in [
        ("name", &d.name),
        ("run_id", &d.run_id),
        ("metric", &d.metric),
    ] {
        if value.trim().is_empty() {
            refuse(out, field, "is empty");
        }
    }
    if d.candidate == 0 {
        refuse(
            out,
            "candidate",
            "is 0, the baseline: the live parameters are what the test compares against",
        );
    }
    if !d.predicted.is_finite() {
        refuse(out, "predicted", "is not a finite number");
    }
    check_range(d.predicted, d.predicted_low, d.predicted_high, out);
    check_parameters(d, out);
    // The prediction is in the target's units per unit-period; a share is another
    // estimand, and comparing the two would read a unit mismatch as a verdict.
    if c.outcome.denominator.is_some() {
        refuse(
            out,
            "predicted",
            "is in the target's units, but outcome.denominator reads the outcome as a share",
        );
    }
    // Under `assign_by` the estimate is per group-period (a group's value is the sum of
    // its members'), so a per-unit prediction would read as a contradiction by the group
    // size alone.
    if c.assign_by.is_some() {
        refuse(
            out,
            "predicted",
            "is per unit-period, but assign_by reads the effect per group-period",
        );
    }
    if c.outcome.scale == Scale::Proportional {
        refuse(
            out,
            "predicted",
            "is in the target's units, but outcome.scale: proportional reads the outcome as a share",
        );
    }
}

fn check_range(predicted: f64, low: Option<f64>, high: Option<f64>, out: &mut Vec<ConfigError>) {
    match (low, high) {
        (None, None) => {}
        (Some(lo), Some(hi)) => {
            if !lo.is_finite() || !hi.is_finite() {
                refuse(
                    out,
                    "predicted_low",
                    "and predicted_high must be finite numbers",
                );
            } else if !(lo <= predicted && predicted <= hi) {
                refuse(
                    out,
                    "predicted_low",
                    "and predicted_high must bracket predicted (low ≤ predicted ≤ high)",
                );
            }
        }
        _ => refuse(
            out,
            "predicted_low",
            "and predicted_high are set together or not at all",
        ),
    }
}

/// A frozen parameter is what the lever hands its automation, so it must be a
/// value one can apply: a scalar, and an actual change.
fn check_parameters(d: &DecisionPrediction, out: &mut Vec<ConfigError>) {
    let scalar = |v: &Value| v.is_number() || v.is_string() || v.is_boolean();
    for (name, change) in &d.parameters {
        let field = format!("parameters.{name}");
        if name.trim().is_empty() {
            refuse(out, "parameters", "names a parameter with an empty name");
        } else if !scalar(&change.from) || !scalar(&change.to) {
            refuse(
                out,
                &field,
                "must move from one number, string or boolean to another",
            );
        } else if change.from == change.to {
            refuse(
                out,
                &field,
                "does not change: from and to are the same value",
            );
        }
    }
}
