use serde_json::json;

use super::*;

fn minimal() -> CallRecord {
    CallRecord {
        seq: 0,
        op: "query".into(),
        family: "query".into(),
        start_ms: 3,
        duration_ms: 7,
        status: CallStatus::Ok,
        error_type: None,
        verb: None,
        target: None,
        count: None,
        rows: None,
        rows_truncated: None,
        http_status: None,
    }
}

fn full() -> CallRecord {
    CallRecord {
        seq: 1,
        op: "fetch".into(),
        family: "fetch".into(),
        start_ms: 12,
        duration_ms: 40,
        status: CallStatus::Error,
        error_type: Some("timeout".into()),
        verb: Some("POST".into()),
        target: Some("api.x.com".into()),
        count: Some(2),
        rows: Some(10),
        rows_truncated: Some(true),
        http_status: Some(504),
    }
}

/// The stored document is a persisted shape (`app_function_invocation_calls.calls`)
/// and the console's wire shape: every key, its spelling, and which are
/// omitted when absent.
#[test]
fn the_stored_document_is_pinned() {
    let snapshot = CallSnapshot {
        calls: vec![minimal(), full()],
        total_calls: 2,
        dropped: 0,
        unfinished: 0,
    };
    assert_eq!(
        snapshot.document(),
        json!({
            "v": 1,
            "calls": [
                {
                    "seq": 0, "op": "query", "family": "query",
                    "start_ms": 3, "duration_ms": 7, "status": "ok"
                },
                {
                    "seq": 1, "op": "fetch", "family": "fetch",
                    "start_ms": 12, "duration_ms": 40, "status": "error",
                    "error_type": "timeout", "verb": "POST", "target": "api.x.com",
                    "count": 2, "rows": 10, "rows_truncated": true, "http_status": 504
                }
            ]
        })
    );
    assert_eq!(calls_of(&snapshot.document()), snapshot.calls);
}

#[test]
fn every_status_has_its_lowercase_name() {
    for (status, name) in [
        (CallStatus::Ok, "ok"),
        (CallStatus::Error, "error"),
        (CallStatus::Held, "held"),
        (CallStatus::Refused, "refused"),
    ] {
        assert_eq!(serde_json::to_value(status).unwrap(), json!(name));
    }
}

#[test]
fn an_unknown_version_or_a_malformed_document_reads_as_no_calls() {
    assert!(calls_of(&json!({ "v": 2, "calls": [] })).is_empty());
    assert!(calls_of(&json!("not a document")).is_empty());
    assert!(calls_of(&json!({ "v": 1, "calls": "nope" })).is_empty());
}
