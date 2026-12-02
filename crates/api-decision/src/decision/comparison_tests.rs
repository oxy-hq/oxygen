use serde_json::json;

use super::*;
use crate::decision::read::{CandidateView, RunView};

fn side(name: &str, hold: &[&str]) -> Side {
    Side {
        name: name.into(),
        hold: hold.iter().map(|s| s.to_string()).collect(),
    }
}

#[test]
fn decision_comparison_sides_are_checked() {
    assert!(check_sides(&[side("joint", &[]), side("ads", &["reorder"])]).is_ok());
    assert!(
        check_sides(&[side("joint", &[])])
            .unwrap_err()
            .contains("2 to 4")
    );
    let five: Vec<Side> = (0..5).map(|i| side(&format!("s{i}"), &[])).collect();
    assert!(check_sides(&five).is_err());
    let twice = [side("a", &[]), side("a", &["x"])];
    assert!(check_sides(&twice).unwrap_err().contains("twice"));
    assert!(check_sides(&[side(" ", &[]), side("b", &[])]).is_err());
}

fn view_with(vs: Option<Value>, per_entity: Option<Value>) -> RunView {
    let mut v: RunView = super::super::tests::poll_view();
    v.candidates = vec![CandidateView {
        ordinal: Some(1),
        role: Some("top".into()),
        parameters: json!({}),
        scenarios_scored: Some(10),
        score: json!(null),
        metrics: json!(null),
        vs_baseline: vs,
    }];
    v.sensitivity = per_entity.map(|p| json!({ "per_entity": { "vs_baseline": p } }));
    v
}

/// The gap is the reference's mean difference against live minus the side's, per
/// metric; the per-entity suggestion's comparison wins over the top candidate's.
#[test]
fn decision_comparison_gaps_subtract_mean_differences() {
    let joint = view_with(
        Some(json!([{ "metric": "profit", "mean_diff": 1.0 }])),
        Some(
            json!([{ "metric": "profit", "mean_diff": 420.0 }, { "metric": "lost", "mean_diff": -3.0 }]),
        ),
    );
    let ads = view_with(
        Some(json!([{ "metric": "profit", "mean_diff": 180.0 }])),
        None,
    );
    let running = view_with(None, None);
    let got = gaps(&[
        ("joint".into(), &joint),
        ("ads".into(), &ads),
        ("reorder".into(), &running),
    ]);
    assert_eq!(
        got,
        vec![json!({ "side": "ads", "against": "joint", "metric": "profit", "gap": 240.0 })]
    );
    // A reference with nothing to compare gives nothing.
    assert!(gaps(&[("joint".into(), &running), ("ads".into(), &ads)]).is_empty());
}
