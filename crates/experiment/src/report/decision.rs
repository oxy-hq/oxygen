//! A decision's frozen prediction against the measured effect: the check that tells
//! whether the decision model was right about the change it suggested.

use crate::config::DecisionPrediction;

use super::build::{finite, interval, num};
use super::types::*;

/// `(comparison, why-not)`. No `outcome.decision` is nothing to say; a frozen
/// prediction that cannot be compared is always explained.
pub fn decision_check(i: &ReportInput<'_>) -> (Option<DecisionCheckView>, Option<String>) {
    let Some(d) = &i.config.outcome.decision else {
        return (None, None);
    };
    let unavailable = |why: &str| {
        let note = format!(
            "decision {}'s prediction ({} per unit-period) was not compared: {why}",
            d.name,
            signed(d.predicted)
        );
        (None, Some(note))
    };
    if i.aborted {
        return unavailable("the run was aborted, and a truncated measurement is not a test of it");
    }
    if let Some(why) = &i.target.refusal {
        return unavailable(&format!("the target estimate was refused: {why}"));
    }
    let Some(measured) = finite(i.target.estimate) else {
        return unavailable("the measured effect is not a finite number");
    };
    let measured_interval = interval(i.target.ci_low, i.target.ci_high);
    let verdict = match (measured_interval.low, measured_interval.high) {
        (Some(lo), Some(hi)) if lo <= d.predicted && d.predicted <= hi => DecisionVerdict::Agrees,
        (Some(_), Some(_)) => DecisionVerdict::Contradicts,
        _ => DecisionVerdict::CannotTell,
    };
    let view = DecisionCheckView {
        decision: d.name.clone(),
        run_id: d.run_id.clone(),
        candidate: d.candidate,
        metric: d.metric.clone(),
        predicted: d.predicted,
        predicted_interval: interval(d.predicted_low, d.predicted_high),
        measured,
        statement: statement(d, verdict, &measured_interval),
        measured_interval,
        verdict,
    };
    (Some(view), None)
}

fn signed(x: f64) -> String {
    if x >= 0.0 {
        format!("+{}", num(x))
    } else {
        num(x)
    }
}

fn statement(d: &DecisionPrediction, verdict: DecisionVerdict, m: &Interval) -> String {
    let predicted = signed(d.predicted);
    let set = match (m.low, m.high) {
        (Some(lo), Some(hi)) => format!("[{}, {}]", signed(lo), signed(hi)),
        _ => "(unbounded)".to_string(),
    };
    let zero_inside = matches!((m.low, m.high), (Some(lo), Some(hi)) if lo <= 0.0 && 0.0 <= hi);
    match verdict {
        DecisionVerdict::Agrees if zero_inside => format!(
            "the measurement does not contradict decision {}: its prediction {predicted} lies inside the \
             measured interval {set}, but so does no effect at all",
            d.name
        ),
        DecisionVerdict::Agrees => format!(
            "the measurement agrees with decision {}: its prediction {predicted} lies inside the measured \
             interval {set}",
            d.name
        ),
        DecisionVerdict::Contradicts => format!(
            "the measurement contradicts decision {}: its prediction {predicted} lies outside the measured \
             interval {set}",
            d.name
        ),
        DecisionVerdict::CannotTell => format!(
            "the measured interval {set} is unbounded, so it cannot say whether decision {}'s prediction \
             {predicted} was right",
            d.name
        ),
    }
}
