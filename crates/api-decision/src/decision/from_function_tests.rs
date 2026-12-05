use oxy_surface_core::function_seam::{
    DecisionRunBudgets, DecisionRunEnvironment, DecisionRunError, DecisionRunMode, DecisionRunStart,
};
use serde_json::{Map, json};
use uuid::Uuid;

use super::*;
use crate::decision::start::{StartError, Starter};
use crate::decision::{Mode, RequestBudgets, RunEnvironment};

fn start(environment: DecisionRunEnvironment) -> DecisionRunStart {
    let mut candidate = Map::new();
    candidate.insert("cover".into(), json!(7));
    DecisionRunStart {
        workspace_id: Uuid::from_u128(1),
        org_id: Uuid::from_u128(2),
        app_slug: "restock".into(),
        decision_name: "fbm".into(),
        mode: DecisionRunMode::Evaluate,
        candidates: vec![candidate],
        budgets: DecisionRunBudgets {
            max_cells: Some(10),
            wall_seconds: Some(60),
        },
        environment,
        keep_detail: true,
        window: None,
        parameters: None,
        hold: Vec::new(),
    }
}

/// A function's start is the public route's start with the app as the starter, so
/// `start_run` refuses a decision of another app as not found (ruling R4).
#[test]
fn decision_function_start_runs_as_its_app() {
    let req = request(start(DecisionRunEnvironment::Staging));
    assert!(matches!(&req.starter, Starter::App(slug) if slug == "restock"));
    assert_eq!(req.workspace_id, Uuid::from_u128(1));
    assert_eq!(req.org_id, Uuid::from_u128(2));
    assert_eq!(req.decision_name, "fbm");
    assert_eq!(req.mode, Mode::Evaluate);
    assert_eq!(req.candidates.len(), 1);
    assert_eq!(
        req.budgets,
        RequestBudgets {
            max_cells: Some(10),
            wall_seconds: Some(60),
        }
    );
    assert_eq!(req.environment, RunEnvironment::Staging);
    assert!(req.keep_detail);
    let prod = request(start(DecisionRunEnvironment::Production));
    assert_eq!(prod.environment, RunEnvironment::Production);
}

#[test]
fn decision_function_start_errors_keep_their_class() {
    let cases = [
        (
            StartError::BadRequest("b".into()),
            DecisionRunError::BadRequest("b".into()),
        ),
        (
            StartError::NotFound("n".into()),
            DecisionRunError::NotFound("n".into()),
        ),
        (
            StartError::TooMany("t".into()),
            DecisionRunError::TooMany("t".into()),
        ),
        (
            StartError::NotCompiled("c".into()),
            DecisionRunError::Retryable("c".into()),
        ),
        (
            StartError::Internal("i".into()),
            DecisionRunError::Internal("i".into()),
        ),
    ];
    for (from, to) in cases {
        assert_eq!(seam_error(from), to);
    }
}

/// A run of another app, or one with no app, is not this app's to read; one shared with it
/// is.
#[test]
fn decision_function_reads_only_its_apps_runs() {
    let apps = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(owns(&apps(&["restock"]), "restock"));
    assert!(owns(&apps(&["other", "restock"]), "restock"));
    assert!(!owns(&apps(&["other"]), "restock"));
    assert!(!owns(&[], "restock"));
}
