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
        task_run: false,
    }
}

/// A run that a task started.
fn task_run() -> TaskCaller {
    TaskCaller {
        task_run: true,
        ..caller(AppEnvironment::Production)
    }
}

fn asking(function: &str, delay_secs: u64) -> TaskRequest {
    TaskRequest {
        function: function.into(),
        ..request("k", delay_secs)
    }
}

/// Any task a task's run queues, its own function or another (A queues B, B
/// queues A), waits at least the floor: no delay, or a shorter one, is raised
/// to it, not refused. A longer delay stands.
#[test]
fn a_task_run_enqueue_waits_the_floor_whatever_it_targets() {
    assert_eq!(MIN_TASK_RUN_ENQUEUE_DELAY_SECS, 5);
    let run = task_run();
    for target in ["seal", "run-pipeline"] {
        for asked in [0, 1, MIN_TASK_RUN_ENQUEUE_DELAY_SECS - 1] {
            assert_eq!(
                delay_for(&run, &asking(target, asked)),
                MIN_TASK_RUN_ENQUEUE_DELAY_SECS,
                "{target} {asked}"
            );
        }
        for asked in [MIN_TASK_RUN_ENQUEUE_DELAY_SECS, 60, MAX_TASK_DELAY_SECS] {
            assert_eq!(
                delay_for(&run, &asking(target, asked)),
                asked,
                "a longer delay stands"
            );
        }
    }
}

/// A run no task started (a route, a schedule, an event) keeps its delay.
#[test]
fn a_run_no_task_started_keeps_the_delay_asked() {
    let route = caller(AppEnvironment::Production);
    for target in ["seal", "run-pipeline"] {
        assert_eq!(delay_for(&route, &asking(target, 0)), 0);
        assert_eq!(delay_for(&route, &asking(target, 2)), 2);
    }
}

/// One invocation cannot fill the app's live cap alone.
#[test]
fn an_invocation_queues_fewer_than_the_live_cap() {
    assert_eq!(MAX_TASK_ENQUEUES_PER_INVOCATION, 8);
    assert!((MAX_TASK_ENQUEUES_PER_INVOCATION as u64) < MAX_LIVE_TASKS);
}

/// One app's live tasks stay well under the org's isolate cap.
#[test]
fn the_live_cap_is_a_third_of_the_org_isolates() {
    assert_eq!(MAX_LIVE_TASKS, 16);
    let org = oxy_custom_apps_runtime::function_limits::DEFAULT_MAX_ORG_CONCURRENCY as u64;
    assert!(
        MAX_LIVE_TASKS * 3 <= org,
        "{MAX_LIVE_TASKS} live tasks of {org} isolates"
    );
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
