//! Unit tests for the isolation probe's payload and its router, the cases that
//! need no database. The ones that do (flag off, out of scope, the happy path)
//! are in `tests/integration/admin_staff_scope/isolation_probe.rs`.

use agentic_core::run_queue::{NewRootRun, RequeuedRoot, RunQueue, RunQueueError};
use agentic_core::task_queue::{DedupeKey, Enqueued};
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use oxy_access::staff::admin_scope::AdminScope;
use sea_orm::DatabaseTransaction;
use tower::ServiceExt;
use uuid::Uuid;

use super::*;

/// A queue no test here may reach: they mount the routes and send nothing
/// that gets as far as queuing.
#[derive(Default)]
pub(crate) struct UnusedQueue;

#[async_trait::async_trait]
impl RunQueue<DatabaseTransaction> for UnusedQueue {
    async fn submit_root(
        &self,
        _: &DatabaseTransaction,
        run: NewRootRun,
    ) -> Result<(), RunQueueError> {
        panic!("unexpected submit_root({})", run.run_id)
    }
    async fn submit_root_once(
        &self,
        _: &DatabaseTransaction,
        run: NewRootRun,
        _: &DedupeKey,
    ) -> Result<Enqueued, RunQueueError> {
        panic!("unexpected submit_root_once({})", run.run_id)
    }
    async fn resubmit_root(
        &self,
        _: &DatabaseTransaction,
        root: RequeuedRoot,
    ) -> Result<(), RunQueueError> {
        panic!("unexpected resubmit_root({})", root.run_id)
    }
    async fn cancel_queued(
        &self,
        _: &DatabaseTransaction,
        run_id: &str,
    ) -> Result<u64, RunQueueError> {
        panic!("unexpected cancel_queued({run_id})")
    }
}

fn task() -> IsolationProbeTask {
    IsolationProbeTask {
        workspace_id: Uuid::nil(),
        org_id: Uuid::nil(),
        argv: None,
        stdin_bytes: default_stdin_bytes(),
        execs: default_execs(),
        timeout_secs: default_timeout_secs(),
        min_level: MinLevel::default(),
    }
}

#[test]
fn a_request_with_only_a_workspace_takes_the_documented_defaults() {
    let ws = Uuid::new_v4();
    let request: IsolationProbeRequest =
        serde_json::from_value(json!({ "workspace_id": ws })).unwrap();
    let task = request.into_task(Uuid::nil());
    assert_eq!(task.workspace_id, ws);
    assert_eq!(task.argv, None);
    assert_eq!(task.stdin_bytes, 4 * 1024 * 1024);
    assert_eq!(task.execs, 3);
    assert_eq!(task.timeout_secs, 120);
    assert_eq!(task.min_level, MinLevel::Microvm);
    assert_eq!(task.validate(), Ok(()));
}

#[test]
fn the_payload_round_trips_and_names_its_level_in_lower_case() {
    let mut t = task();
    t.min_level = MinLevel::Process;
    let value = serde_json::to_value(&t).unwrap();
    assert_eq!(value["min_level"], json!("process"));
    assert_eq!(
        serde_json::from_value::<IsolationProbeTask>(value).unwrap(),
        t
    );
}

#[test]
fn a_request_may_not_name_an_org_or_an_unknown_field() {
    for extra in [json!({ "org_id": Uuid::nil() }), json!({ "mystery": 1 })] {
        let mut body = json!({ "workspace_id": Uuid::nil() });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(serde_json::from_value::<IsolationProbeRequest>(body).is_err());
    }
}

#[test]
fn validate_holds_each_bound_at_its_edge() {
    let cases: Vec<(&str, Box<dyn Fn(&mut IsolationProbeTask)>, bool)> = vec![
        (
            "stdin at max",
            Box::new(|t| t.stdin_bytes = MAX_STDIN_BYTES),
            true,
        ),
        (
            "stdin over max",
            Box::new(|t| t.stdin_bytes = MAX_STDIN_BYTES + 1),
            false,
        ),
        ("stdin zero", Box::new(|t| t.stdin_bytes = 0), true),
        ("execs 1", Box::new(|t| t.execs = 1), true),
        ("execs 10", Box::new(|t| t.execs = 10), true),
        ("execs 0", Box::new(|t| t.execs = 0), false),
        ("execs 11", Box::new(|t| t.execs = 11), false),
        ("timeout 900", Box::new(|t| t.timeout_secs = 900), true),
        ("timeout 901", Box::new(|t| t.timeout_secs = 901), false),
        ("timeout 0", Box::new(|t| t.timeout_secs = 0), false),
        (
            "argv ok",
            Box::new(|t| t.argv = Some(vec!["true".into()])),
            true,
        ),
        ("argv empty", Box::new(|t| t.argv = Some(vec![])), false),
        (
            "argv blank program",
            Box::new(|t| t.argv = Some(vec![String::new()])),
            false,
        ),
        (
            "argv NUL",
            Box::new(|t| t.argv = Some(vec!["a\0b".into()])),
            false,
        ),
        (
            "argv too long",
            Box::new(|t| t.argv = Some(vec!["x".repeat(MAX_ARG_BYTES + 1)])),
            false,
        ),
        (
            "argv too many",
            Box::new(|t| t.argv = Some(vec!["x".into(); MAX_ARGV + 1])),
            false,
        ),
    ];
    for (name, change, ok) in cases {
        let mut t = task();
        change(&mut t);
        assert_eq!(t.validate().is_ok(), ok, "{name}: {:?}", t.validate());
    }
}

async fn post(body: &str) -> (StatusCode, Value) {
    let flags: &'static dyn FeatureFlags = oxy_feature_flags::port();
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    request.extensions_mut().insert(AdminScope::unbounded());
    let response = router()
        .with_state(ProbeState {
            queue: Arc::new(UnusedQueue),
            flags,
        })
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn a_malformed_body_is_a_400_before_anything_is_read() {
    for body in [
        "not json",
        "{}",
        r#"{"workspace_id":"nope"}"#,
        r#"{"workspace_id":"00000000-0000-0000-0000-000000000000","execs":-1}"#,
    ] {
        let (status, answer) = post(body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(answer["code"], json!("bad_request"), "{body}");
    }
}
