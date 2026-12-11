//! `hold:` on a run's start: parameters of the decision, each once, on `optimize` only.

use super::super::payload::{DecisionRunPayload, Mode};
use super::super::start::check_hold;
use super::spec;

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn decision_start_hold_takes_parameters_on_optimize() {
    let s = spec();
    assert_eq!(check_hold(Mode::Optimize, &[], &s), Ok(()));
    assert_eq!(check_hold(Mode::Evaluate, &[], &s), Ok(()));
    assert_eq!(
        check_hold(Mode::Optimize, &names(&["express", "mode"]), &s),
        Ok(())
    );
}

#[test]
fn decision_start_hold_refuses_what_it_cannot_mean() {
    let s = spec();
    let err = |mode, hold: &[&str]| check_hold(mode, &names(hold), &s).unwrap_err();
    assert!(err(Mode::Optimize, &["nope"]).contains("`nope` is not a parameter"));
    assert!(err(Mode::Optimize, &["express", "express"]).contains("twice"));
    for mode in [Mode::Evaluate, Mode::Backtest] {
        assert!(err(mode, &["express"]).contains("optimize"), "{mode:?}");
    }
}

/// A payload queued before `hold` existed still reads, with nothing held; an empty hold
/// is left off the wire.
#[test]
fn decision_payload_hold_defaults_empty() {
    let v = serde_json::json!({
        "run_id": uuid::Uuid::nil(), "workspace_id": uuid::Uuid::nil(),
        "org_id": uuid::Uuid::nil(), "revision_id": uuid::Uuid::nil(),
        "decision_name": "restock", "mode": "optimize",
    });
    let p: DecisionRunPayload = serde_json::from_value(v).unwrap();
    assert!(p.hold.is_empty());
    assert!(serde_json::to_value(&p).unwrap().get("hold").is_none());
}

/// A run records the apps that listed the decision when it started, so each can read it
/// back: the row's apps are its starter, then the listing apps, each once. A payload an
/// earlier build queued carries them as `shares` with `parameters`.
#[test]
fn decision_run_row_keeps_the_apps_that_listed_it() {
    let payload = |apps_key: &str, levers_key: &str| -> DecisionRunPayload {
        serde_json::from_value(serde_json::json!({
            "run_id": "6f9619ff-8b86-d011-b42d-00c04fc964ff",
            "workspace_id": "6f9619ff-8b86-d011-b42d-00c04fc96400",
            "org_id": "6f9619ff-8b86-d011-b42d-00c04fc96402",
            "revision_id": "6f9619ff-8b86-d011-b42d-00c04fc96401",
            "decision_name": "joint",
            "mode": "optimize",
            apps_key: [
                { "app": "ads", levers_key: ["spend"] },
                { "app": "restock", levers_key: ["cover"] },
            ],
        }))
        .expect("a payload")
    };
    for p in [payload("apps", "levers"), payload("shares", "parameters")] {
        assert_eq!(p.apps[0].levers, vec!["spend".to_string()]);
        let row = super::super::start::new_run(&p, Some("restock".into()));
        let mut run = super::detail_reach::run();
        run.request = row.request;
        assert_eq!(
            super::super::read::run_apps(&run),
            names(&["restock", "ads"])
        );
    }
}
