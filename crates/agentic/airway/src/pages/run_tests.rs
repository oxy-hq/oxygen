use serde_json::json;

use super::*;

fn run(current: Option<&str>, page_seq: i32) -> RunView {
    RunView {
        live: true,
        run_seq: 1,
        epochs_at_start: BTreeMap::new(),
        current_resource: current.map(str::to_string),
        current_page_seq: page_seq,
        pages_done: 0,
        age_secs: 0,
    }
}

const ORDER: [&str; 2] = ["comments", "issues"];

/// The run's first page is ahead; a page at or before the saved one is
/// passed; an earlier resource is passed; a NULL resource is the end step.
#[test]
fn the_sequence_guard_compares_resource_then_page() {
    assert_eq!(guard(&run(Some("comments"), 0), &ORDER, 0, 1), Guard::Ahead);
    assert_eq!(
        guard(&run(Some("comments"), 3), &ORDER, 0, 3),
        Guard::Passed
    );
    assert_eq!(
        guard(&run(Some("comments"), 3), &ORDER, 0, 2),
        Guard::Passed
    );
    assert_eq!(guard(&run(Some("comments"), 3), &ORDER, 0, 4), Guard::Ahead);
    assert_eq!(guard(&run(Some("issues"), 0), &ORDER, 0, 9), Guard::Passed);
    assert_eq!(guard(&run(Some("issues"), 0), &ORDER, 1, 1), Guard::Ahead);
    assert_eq!(guard(&run(None, 4), &ORDER, 1, 4), Guard::Finishing);
}

#[test]
fn a_record_must_be_an_object() {
    assert_eq!(objects(vec![json!({"a": 1})]).unwrap().len(), 1);
    let err = objects(vec![json!({"a": 1}), json!([1])]).unwrap_err();
    assert_eq!(err.code, "record_not_object");
    assert!(!err.retryable);
    assert!(err.message.contains("record 1"));
}

#[test]
fn a_run_past_its_limits_fails() {
    let mut r = run(Some("issues"), 0);
    assert!(check_run_limits(&r).is_ok());
    r.pages_done = i32::try_from(MAX_PAGES_PER_RUN).unwrap();
    assert_eq!(check_run_limits(&r).unwrap_err().code, "run_too_many_pages");
    r.pages_done = 0;
    r.age_secs = MAX_RUN_WALL_SECS + 1;
    assert_eq!(check_run_limits(&r).unwrap_err().code, "run_too_long");
}

/// A failure's message reaches Oxy's Postgres: it is capped, whatever the
/// destination said.
#[test]
fn a_failure_message_is_capped() {
    let long = "v".repeat(5_000);
    assert_eq!(
        PageFailure::retry("load_failed", &long)
            .message
            .chars()
            .count(),
        MAX_FAILURE_CHARS
    );
    assert_eq!(
        PageFailure::refuse("x", &long).message.chars().count(),
        MAX_FAILURE_CHARS
    );
    assert_eq!(PageFailure::refuse("x", "short").message, "short");
}

/// A destination's error can quote its connection string: the password is
/// redacted before the cap, so a cut inside the DSN cannot leave it behind.
#[test]
fn a_failure_message_never_carries_a_password() {
    let dsn = "postgresql://loader:s3cr3t-pw@airhouse.internal:5432/tenant";
    let failure = PageFailure::retry("load_failed", format!("Destination error: {dsn}"));
    assert!(
        !failure.message.contains("s3cr3t-pw"),
        "{}",
        failure.message
    );
    assert!(
        failure.message.contains("loader:***@airhouse.internal"),
        "{}",
        failure.message
    );
    let near_cap = format!("{}{dsn}", "x".repeat(MAX_FAILURE_CHARS - 30));
    let cut = PageFailure::retry("load_failed", near_cap).message;
    assert!(!cut.contains("s3cr3t"), "{cut}");
    let keyed = PageFailure::refuse(
        "load_failed",
        "connect failed: host=a password=hunter2 user=b",
    );
    assert!(!keyed.message.contains("hunter2"), "{}", keyed.message);
}
