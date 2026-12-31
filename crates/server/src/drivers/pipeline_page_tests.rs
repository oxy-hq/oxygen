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

/// A refusal ends the run with its own code at any attempt; a retried
/// failure leaves it live until its last attempt, which ends it with the
/// page's code instead of leaving it to the stall sweeper.
#[test]
fn a_failure_ends_the_run_when_nothing_will_retry_it() {
    let end = run_end_for(
        &PageFailure::refuse("no_dataset", "no sibling schema"),
        false,
    )
    .expect("a refusal ends the run");
    assert_eq!(end.status, "failed");
    assert_eq!(end.error_code.as_deref(), Some("no_dataset"));
    assert_eq!(end.error_text.as_deref(), Some("no sibling schema"));
    let load = PageFailure::retry("load_failed", "Destination error: x");
    assert!(run_end_for(&load, false).is_none());
    let end = run_end_for(&load, true).expect("the last attempt ends the run");
    assert_eq!(
        (
            end.status,
            end.error_code.as_deref(),
            end.error_text.as_deref()
        ),
        ("failed", Some("load_failed"), Some("Destination error: x"))
    );
}

/// The row a page is queued with carries `page_retry_policy`; read as the
/// queue reads it, a retryable failure is retried five times (6 attempts) with
/// the policy's backoff, and only the sixth attempt is the last. A refusal is
/// the last whatever the attempt.
#[test]
fn the_last_attempt_is_the_queues_own_answer() {
    use std::time::Duration;
    let state = |spent| RetryState {
        retry: Some(agentic_core::pipeline_task::page_retry_policy()),
        spent,
    };
    let load = PageFailure::retry("load_failed", "Destination error: x");
    let delays: Vec<_> = (0..5)
        .map(|spent| state(spent).next_delay(&failure_text(&load)))
        .collect();
    assert_eq!(
        delays,
        [5, 10, 20, 40, 80].map(|s| Some(Duration::from_secs(s))),
        "5 s doubling, under the 2 min cap"
    );
    for spent in 0..5 {
        assert!(
            !is_last_attempt(&state(spent), &load),
            "attempt {}",
            spent + 1
        );
    }
    assert!(
        is_last_attempt(&state(5), &load),
        "the sixth attempt is the last"
    );
    let refused = PageFailure::refuse("state_conflict", "x");
    assert!(is_last_attempt(&state(0), &refused));
    let no_policy = RetryState {
        retry: None,
        spent: 0,
    };
    assert!(is_last_attempt(&no_policy, &load));
}

/// The queue honours the page policy only for a kind it lists: unlisted, the
/// pilot's first failed load was final and the run sat `queued` until the
/// stall sweeper ended it `stalled`.
#[test]
fn the_queue_retries_a_failed_page() {
    assert!(agentic_pipeline::recovery::QUEUE_RETRIED_KINDS.contains(&PIPELINE_PAGE_KIND));
    assert!(!agentic_pipeline::recovery::AT_MOST_ONCE_KINDS.contains(&PIPELINE_PAGE_KIND));
}

/// A Stop that cut a page short (the source run or the load fails because
/// the token fired) is reported `Cancelled`: `settle` is not reached, so no
/// page error is kept and the run is not ended `failed`, and the outcome
/// carries no retry marker for the queue to retry. A page that committed
/// before the Stop still reports its commit; an unstopped failure settles.
#[test]
fn a_stopped_page_is_cancelled_not_failed() {
    let failed = PageEnd::Failed(PageFailure::retry("source_failed", "cancelled"));
    assert_eq!(after_attempt(&failed, true), AfterAttempt::Stopped);
    let refused = PageEnd::Failed(PageFailure::refuse("source_page_invalid", "x"));
    assert_eq!(after_attempt(&refused, true), AfterAttempt::Stopped);
    let PageEnd::Failed(failure) = &failed else {
        unreachable!()
    };
    // A token the execution limit fired, with no Stop on the row: settles,
    // so the page keeps its error and its retry marker.
    assert_eq!(after_attempt(&failed, false), AfterAttempt::Settle(failure));
    let done = PageEnd::AlreadyPassed;
    assert_eq!(after_attempt(&done, true), AfterAttempt::Report);
}
