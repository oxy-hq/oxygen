use super::tests::Case;
use super::*;
use crate::config::DecisionPrediction;
use crate::test_fixtures::{effect, refused};

/// `Case::new()` measures 17.4 ± 3.9, so the interval is [13.5, 21.3].
fn testing(predicted: f64) -> Case {
    let mut c = Case::new();
    c.cfg.outcome.decision = Some(DecisionPrediction {
        name: "ads_replenishment".into(),
        run_id: "907110fc".into(),
        candidate: 2,
        metric: "profit".into(),
        predicted,
        predicted_low: Some(predicted - 10.0),
        predicted_high: Some(predicted + 10.0),
        parameters: Default::default(),
    });
    c
}

#[test]
fn a_design_testing_no_decision_says_nothing_about_one() {
    let v = Case::new().build();
    assert!(v.decision_check.is_none() && v.decision_check_note.is_none());
    let json = serde_json::to_value(&v).unwrap();
    assert!(json.get("decision_check").is_none());
}

#[test]
fn a_prediction_inside_the_measured_interval_agrees() {
    let d = testing(19.0).build().decision_check.expect("compared");
    assert_eq!(d.verdict, DecisionVerdict::Agrees);
    assert_eq!(d.measured, 17.4);
    assert_eq!(d.predicted_interval.low, Some(9.0));
    assert_eq!((d.decision.as_str(), d.candidate), ("ads_replenishment", 2));
    assert!(
        d.statement
            .starts_with("the measurement agrees with decision ads_replenishment")
    );
}

#[test]
fn a_prediction_outside_the_measured_interval_contradicts() {
    let d = testing(38.0).build().decision_check.unwrap();
    assert_eq!(d.verdict, DecisionVerdict::Contradicts);
    assert!(
        d.statement.contains("+38.00 lies outside"),
        "{}",
        d.statement
    );
}

#[test]
fn agreement_with_an_interval_that_holds_zero_says_so() {
    let mut c = testing(2.0);
    c.target = effect(1.0, 4.0);
    let d = c.build().decision_check.unwrap();
    assert_eq!(d.verdict, DecisionVerdict::Agrees);
    assert!(
        d.statement.contains("but so does no effect at all"),
        "{}",
        d.statement
    );
}

#[test]
fn an_unbounded_measured_interval_cannot_tell() {
    let mut c = testing(19.0);
    c.target.ci_high = Some(f64::INFINITY);
    let d = c.build().decision_check.unwrap();
    assert_eq!(d.verdict, DecisionVerdict::CannotTell);
}

#[test]
fn an_aborted_or_refused_run_explains_why_nothing_was_compared() {
    let mut c = testing(19.0);
    c.aborted = true;
    let v = c.build();
    assert!(v.decision_check.is_none());
    assert!(v.decision_check_note.unwrap().contains("aborted"));

    let mut c = testing(19.0);
    c.target = refused("too few units");
    let v = c.build();
    assert!(v.decision_check.is_none());
    assert!(v.decision_check_note.unwrap().contains("too few units"));
}
