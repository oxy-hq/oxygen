use agentic_airway::pages::run::{PageEnd, PageFailure};
use agentic_core::delegation::{TaskOutcome, TaskSpec};
use agentic_core::pipeline_task::{PIPELINE_PAGE_KIND, PIPELINE_RETRY_MARKER};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use serde_json::json;

use super::*;

fn payload() -> serde_json::Value {
    json!({
        "app_id": "6f1c2b9e-1d3a-4c5e-8f00-0a1b2c3d4e5f",
        "env": "production",
        "pipeline": "github",
        "run_id": "0b5d8a51-7c2e-4f3a-9b1d-2e3f4a5b6c7d",
        "resource": "issues",
        "chunk": 0,
        "page_seq": 1,
        "epoch": 0,
    })
}

#[test]
fn a_page_payload_reads_and_anything_else_says_why() {
    let page = read_page(&TaskSpec::Custom {
        kind: PIPELINE_PAGE_KIND.into(),
        payload: payload(),
    })
    .unwrap();
    assert_eq!((page.resource.as_str(), page.page_seq), ("issues", 1));
    let mut bad = payload();
    bad.as_object_mut().unwrap().remove("epoch");
    let err = read_page(&TaskSpec::Custom {
        kind: PIPELINE_PAGE_KIND.into(),
        payload: bad,
    })
    .unwrap_err();
    assert!(err.contains("does not parse"), "{err}");
    let err = read_page(&TaskSpec::Custom {
        kind: "app_function".into(),
        payload: payload(),
    })
    .unwrap_err();
    assert!(err.contains("`app_function`"), "{err}");
}

/// Only a retryable failure carries the marker the page policy retries on,
/// and a page's outcome never carries anything but its ending code.
#[test]
fn a_failure_is_retried_only_when_marked() {
    let TaskOutcome::Failed(retried) = outcome(PageEnd::Failed(PageFailure::retry(
        "load_failed",
        "conflict",
    ))) else {
        panic!("a failure fails");
    };
    assert!(retried.starts_with(PIPELINE_RETRY_MARKER), "{retried}");
    let TaskOutcome::Failed(final_) =
        outcome(PageEnd::Failed(PageFailure::refuse("state_conflict", "x")))
    else {
        panic!("a failure fails");
    };
    assert!(!final_.contains(PIPELINE_RETRY_MARKER), "{final_}");
    assert!(final_.starts_with("state_conflict"));
    for (end, answer) in [
        (
            PageEnd::Committed {
                has_more: true,
                replayed: false,
            },
            "committed",
        ),
        (
            PageEnd::Committed {
                has_more: false,
                replayed: true,
            },
            "resource_done",
        ),
        (PageEnd::RunSucceeded { replayed: false }, "run_succeeded"),
        (PageEnd::AlreadyPassed, "already_passed"),
        (
            PageEnd::Superseded {
                code: "epoch_moved",
            },
            "superseded:epoch_moved",
        ),
    ] {
        let TaskOutcome::Done {
            answer: got,
            metadata,
        } = outcome(end)
        else {
            panic!("{answer} is done");
        };
        assert_eq!(got, answer);
        assert!(metadata.is_none());
    }
}

#[test]
fn pages_land_in_the_apps_schema_or_its_sibling() {
    assert_eq!(
        dataset_for("store-ops", &AppEnvironment::Production).unwrap(),
        "app_store_ops"
    );
    assert_eq!(
        dataset_for("store-ops", &AppEnvironment::Staging).unwrap(),
        "app_store_ops__staging"
    );
    assert_eq!(
        dataset_for("store-ops", &AppEnvironment::parse("dev-a1").unwrap()).unwrap(),
        "app_store_ops__dev_a1"
    );
}

/// A refusal before the page reaches `run_page` (no dataset, the pipeline
/// gone) ends the run with its own code; a retried one leaves it live.
#[test]
fn a_refusal_before_the_page_ends_the_run_with_its_code() {
    let end = run_end_for(&PageFailure::refuse("no_dataset", "no sibling schema"))
        .expect("a refusal ends the run");
    assert_eq!(end.status, "failed");
    assert_eq!(end.error_code.as_deref(), Some("no_dataset"));
    assert_eq!(end.error_text.as_deref(), Some("no sibling schema"));
    assert!(run_end_for(&PageFailure::retry("loader_credential", "x")).is_none());
}
