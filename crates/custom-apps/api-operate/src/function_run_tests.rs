//! Unit tests for the function-run read-back (`function_run.rs`).

use super::{attempt_invocation_id, effective_run_status, run_belongs_to_app, run_environment};
use serde_json::json;
use uuid::Uuid;

/// A run names its environment only when its trigger did; everything
/// queued before the field, and every production run, is production.
#[test]
fn a_run_without_a_stamped_environment_is_production() {
    assert_eq!(run_environment(None), "production");
    assert_eq!(
        run_environment(Some(&json!({ "trigger": "manual" }))),
        "production"
    );
    assert_eq!(
        run_environment(Some(&json!({ "environment": "staging" }))),
        "staging"
    );
    assert_eq!(
        run_environment(Some(&json!({ "environment": 7 }))),
        "production"
    );
}

/// The invocation is read from the completed event — the last one, since
/// each retry writes its own row — and is absent while the run is queued.
#[test]
fn a_run_reports_the_invocation_its_last_completed_event_names() {
    let first = Uuid::new_v4();
    let last = Uuid::new_v4();
    let started = json!({ "function_name": "smoke" });
    let log = json!({ "level": "log", "message": "x", "invocation_id": Uuid::new_v4() });
    let one = json!({ "status": "error", "invocation_id": first });
    let two = json!({ "status": "success", "invocation_id": last });

    let running = [("app_function_started", &started), ("function_log", &log)];
    assert_eq!(attempt_invocation_id(running.into_iter()), None);

    let retried = [
        ("app_function_started", &started),
        ("app_function_completed", &one),
        ("function_log", &log),
        ("app_function_completed", &two),
    ];
    assert_eq!(attempt_invocation_id(retried.into_iter()), Some(last));

    // An event from before the field carries none, and is not an error.
    let legacy = json!({ "status": "success" });
    assert_eq!(
        attempt_invocation_id([("app_function_completed", &legacy)].into_iter()),
        None
    );
}

/// A dead-lettered run's attempts never complete, so the row they abandoned is
/// reachable only through the started event. Without this the run detail of the
/// failure that matters most names no invocation at all.
#[test]
fn an_abandoned_attempt_is_named_when_none_completed() {
    let first = Uuid::new_v4();
    let last = Uuid::new_v4();
    let one = json!({ "invocation_id": first });
    let two = json!({ "invocation_id": last });
    let done = json!({ "status": "success", "invocation_id": Uuid::new_v4() });

    // Three claims, three abandoned rows, nothing completed: the last one.
    let abandoned = [
        ("app_function_invocation_started", &one),
        ("app_function_invocation_started", &two),
    ];
    assert_eq!(attempt_invocation_id(abandoned.into_iter()), Some(last));

    // A completed attempt still wins, whatever order the events arrive in —
    // it is the attempt whose outcome the run actually reports.
    let mixed = [
        ("app_function_invocation_started", &one),
        ("app_function_completed", &done),
        ("app_function_invocation_started", &two),
    ];
    assert_eq!(
        attempt_invocation_id(mixed.into_iter()),
        done.get("invocation_id")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse().ok())
    );
}

#[test]
fn effective_status_reports_queued_vs_running() {
    // Freshly enqueued: run stamped "running" but the queue task is still
    // queued (no worker claimed it) → report "queued", not a false "running".
    assert_eq!(
        effective_run_status(Some("running"), Some("queued")),
        "queued"
    );
    // Claimed by a worker → genuinely running.
    assert_eq!(
        effective_run_status(Some("running"), Some("claimed")),
        "running"
    );
    // A terminal run status always wins over the queue.
    assert_eq!(
        effective_run_status(Some("done"), Some("completed")),
        "done"
    );
    assert_eq!(effective_run_status(Some("failed"), None), "failed");
    assert_eq!(effective_run_status(Some("timed_out"), None), "timed_out");
    // Dead-lettered (retries exhausted) surfaces as failed.
    assert_eq!(
        effective_run_status(Some("running"), Some("dead")),
        "failed"
    );
    // No queue row (already pruned) falls back to the run status.
    assert_eq!(effective_run_status(Some("running"), None), "running");
}

#[test]
fn ownership_guard_matches_only_this_apps_function_runs() {
    let app = Uuid::new_v4();
    let other = Uuid::new_v4();

    // A function run seeded for this app → owned.
    assert!(run_belongs_to_app(
        Some("app_function"),
        &format!("fn:{app}/refresh-token"),
        app
    ));
    // Another app's function run → rejected (the cross-app read guard).
    assert!(!run_belongs_to_app(
        Some("app_function"),
        &format!("fn:{other}/refresh-token"),
        app
    ));
    // Right question shape but wrong source_type → rejected.
    assert!(!run_belongs_to_app(
        Some("workflow"),
        &format!("fn:{app}/refresh-token"),
        app
    ));
    // Non-function run (e.g. an agent run) → rejected.
    assert!(!run_belongs_to_app(
        Some("app_function"),
        "some agent question",
        app
    ));
    assert!(!run_belongs_to_app(None, &format!("fn:{app}/x"), app));
}

/// The dead-letter story the status cannot tell. `effective_run_status` maps a
/// `dead` entry to `failed` (above), and the run row has no error because no
/// attempt ever reported one — so the projected queue entry is the only thing
/// in the response that says why. The two surviving timestamps must survive
/// the projection; the reaper nulls `worker_id` and `claimed_at`, which is why
/// neither is projected.
#[test]
fn a_dead_queue_entry_projects_the_claims_and_the_timestamps() {
    use super::FunctionRunQueueEntry;
    use chrono::{DateTime, Utc};

    let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap().fixed_offset();
    let queued = at("2026-11-23T10:00:02Z");
    let heartbeat = at("2026-11-23T10:03:11Z");
    let reaped = at("2026-11-23T10:04:30Z");

    let entry = oxy_airconductor::entity::task_queue::Model {
        task_id: "task-1".to_string(),
        run_id: "run-1".to_string(),
        parent_task_id: None,
        root_task_id: "task-1".to_string(),
        queue_status: "dead".to_string(),
        spec: json!({}),
        policy: None,
        // Cleared by the reaper's dead-letter UPDATE, hence not projected.
        worker_id: None,
        last_heartbeat: Some(heartbeat),
        claimed_at: None,
        visibility_timeout_secs: 60,
        claim_count: 3,
        claim_epoch: 3,
        max_claims: 3,
        scope_owned: false,
        available_at: queued,
        first_deferred_at: None,
        retry_attempt: 0,
        last_error: None,
        dedupe_key: None,
        created_at: queued,
        updated_at: reaped,
    };

    let projected = FunctionRunQueueEntry::of(&entry);
    assert_eq!(projected.status, "dead");
    assert_eq!(projected.claim_count, 3);
    assert_eq!(projected.max_claims, 3);
    assert_eq!(projected.queued_at, queued.with_timezone(&Utc));
    assert_eq!(
        projected.last_heartbeat,
        Some(heartbeat.with_timezone(&Utc))
    );
    assert_eq!(projected.updated_at, reaped.with_timezone(&Utc));
}
