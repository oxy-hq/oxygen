//! The engine port settles the isolate's result into the outcome every door
//! records, and does not drop it.

use oxy_custom_apps_runtime::function_ctx::{FnResponse, RuntimeError};
use oxy_custom_apps_runtime::isolate_engine::IsolateEngine;

use super::super::tests::MockHost;
use super::WarmPoolIsolateEngine;

#[test]
fn settle_keeps_what_the_function_answered() {
    let host = MockHost::default();
    let answered = FnResponse {
        status: 201,
        body: "made".into(),
        read_flags: Default::default(),
    };
    let (status, error, body, http_status, host_call, kind, _) =
        WarmPoolIsolateEngine.settle(Ok(answered), &host, uuid::Uuid::nil());
    assert_eq!(
        (status, error, body.as_str(), http_status),
        ("success", None, "made", 201)
    );
    assert!(host_call.is_none() && kind.is_none());
}

#[test]
fn settle_records_a_timeout_as_a_timeout() {
    let host = MockHost::default();
    let (status, error, ..) =
        WarmPoolIsolateEngine.settle(Err(RuntimeError::Timeout), &host, uuid::Uuid::nil());
    assert_eq!(status, "timeout");
    assert_eq!(error.as_deref(), Some("function execution timed out"));
}
