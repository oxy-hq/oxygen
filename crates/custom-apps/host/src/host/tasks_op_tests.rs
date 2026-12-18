//! `ctx.tasks.enqueue`'s argument checks and the task it builds, without a
//! database. The target lookup and the queue are the integration test's
//! (`oxy-api-custom-apps-functions`, `tests/integration/app_function_tasks.rs`).

use serde_json::json;

use super::*;

fn message(e: HostError) -> String {
    e.to_string()
}

#[test]
fn a_full_request_reads_as_given() {
    let request = read_request(&json!({
        "function": "run-pipeline", "key": "wake:2026-12-18:link", "delaySeconds": 30, "ref": "2026-12-18",
    }))
    .unwrap();
    assert_eq!(
        request,
        TaskRequest {
            function: "run-pipeline".into(),
            key: "wake:2026-12-18:link".into(),
            reference: Some("2026-12-18".into()),
            delay_secs: 30,
        }
    );
    let bare = read_request(&json!({ "function": "f", "key": "k", "ref": null })).unwrap();
    assert_eq!((bare.reference, bare.delay_secs), (None, 0));
}

#[test]
fn each_bad_argument_is_a_bad_request_naming_it() {
    let long = "x".repeat(MAX_TASK_KEY_CHARS + 1);
    for (payload, names) in [
        (json!(null), "takes a function name"),
        (json!({ "key": "k" }), "first argument"),
        (json!({ "function": " ", "key": "k" }), "first argument"),
        (json!({ "function": "f" }), "`key` is required"),
        (json!({ "function": "f", "key": "" }), "`key` is required"),
        (
            json!({ "function": "f", "key": 7 }),
            "`key` must be a string",
        ),
        (json!({ "function": "f", "key": long }), "the limit is 200"),
        (
            json!({ "function": "f", "key": "k", "ref": "r".repeat(201) }),
            "`ref` is 201",
        ),
        (
            json!({ "function": "f", "key": "k", "delaySeconds": -1 }),
            "`delaySeconds`",
        ),
        (
            json!({ "function": "f", "key": "k", "delaySeconds": 1.5 }),
            "`delaySeconds`",
        ),
        (
            json!({ "function": "f", "key": "k", "delaySeconds": 86_401 }),
            "`delaySeconds`",
        ),
    ] {
        let got = message(read_request(&payload).unwrap_err());
        assert!(got.starts_with("TaskBadRequest: "), "{payload}: {got}");
        assert!(got.contains(names), "{payload}: {got}");
    }
    // The limits themselves pass: 200 characters, not bytes, and a whole day.
    let at_limit = "é".repeat(MAX_TASK_KEY_CHARS);
    assert!(
        read_request(&json!({ "function": "f", "key": at_limit, "delaySeconds": 86_400 })).is_ok()
    );
}

fn caller(environment: AppEnvironment) -> TaskCaller {
    TaskCaller {
        app_id: Uuid::from_u128(1),
        workspace_id: Uuid::from_u128(2),
        environment,
        function: "seal".into(),
        invocation_id: Uuid::from_u128(3),
    }
}

fn request(key: &str, delay_secs: u64) -> TaskRequest {
    TaskRequest {
        function: "run-pipeline".into(),
        key: key.into(),
        reference: Some("r".into()),
        delay_secs,
    }
}

/// The task carries trigger `task`, the caller's environment (none for
/// production), the wake and the cap; no input.
#[test]
fn the_task_is_a_wake_in_the_callers_environment() {
    let sandbox = AppEnvironment::Dev {
        handle: "a1".into(),
    };
    let start = task_start(&caller(sandbox), request("k", 0), None).unwrap();
    assert_eq!(start.task.trigger.as_deref(), Some("task"));
    assert_eq!(start.task.environment.as_deref(), Some("dev-a1"));
    assert_eq!(start.task.function_name, "run-pipeline");
    assert_eq!(start.task.input, None, "a task carries no body");
    assert_eq!(start.workspace_id, Uuid::from_u128(2));
    assert_eq!(start.available_at, None, "no delay: claimable now");
    assert_eq!(start.live_cap, MAX_LIVE_TASKS);
    let wake = start.task.wake.unwrap();
    assert_eq!(
        (wake.key.as_str(), wake.reference.as_deref()),
        ("k", Some("r"))
    );
    assert_eq!(wake.enqueued_by_function, "seal");
    assert_eq!(wake.enqueued_by_invocation, Uuid::from_u128(3).to_string());

    let production =
        task_start(&caller(AppEnvironment::Production), request("k", 60), None).unwrap();
    assert_eq!(production.task.environment, None);
    let at = production.available_at.expect("a delay sets a start");
    let ahead = at.signed_duration_since(chrono::Utc::now()).num_seconds();
    assert!((55..=60).contains(&ahead), "{ahead}");
}

/// A key within 200 characters whose stored form passes the queue's byte
/// cap is refused as the app's, before the queue sees it.
#[test]
fn a_key_too_long_once_stored_is_a_bad_request() {
    let colons = ":".repeat(MAX_TASK_KEY_CHARS);
    let got = message(
        task_start(
            &caller(AppEnvironment::Production),
            request(&colons, 0),
            None,
        )
        .unwrap_err(),
    );
    assert!(
        got.starts_with("TaskBadRequest: `key` is too long once stored"),
        "{got}"
    );
    let plain = "k".repeat(MAX_TASK_KEY_CHARS);
    assert!(
        task_start(
            &caller(AppEnvironment::Production),
            request(&plain, 0),
            None
        )
        .is_ok()
    );
}
