use std::time::Duration;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::{StatusCause, StatusDetails};

use oxy_isolation::Refused;

use super::*;

fn status(json: serde_json::Value) -> Status {
    serde_json::from_value(json).unwrap()
}

#[test]
fn success_is_exit_zero() {
    assert_eq!(
        map_status(&status(serde_json::json!({"status": "Success"}))),
        Ok(ExitStatus::Exited(0))
    );
}

#[test]
fn a_non_zero_exit_carries_its_code() {
    let s = status(serde_json::json!({
        "status": "Failure", "reason": "NonZeroExitCode", "message": "command terminated with non-zero exit code",
        "details": {"causes": [{"reason": "ExitCode", "message": "42"}]}
    }));
    assert_eq!(map_status(&s), Ok(ExitStatus::Exited(42)));
}

#[test]
fn other_failures_are_backend_errors() {
    let s = status(serde_json::json!({"status": "Failure", "message": "container not found"}));
    assert!(
        matches!(map_status(&s), Err(IsolationError::Backend(m)) if m.contains("container not found"))
    );
    let no_code = Status {
        status: Some("Failure".into()),
        reason: Some("NonZeroExitCode".into()),
        details: Some(StatusDetails {
            causes: Some(vec![StatusCause {
                reason: Some("ExitCode".into()),
                message: Some("x".into()),
                field: None,
            }]),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        map_status(&no_code),
        Err(IsolationError::Backend(_))
    ));
}

const ID: &str = "11111111-2222-3333-4444-555555555555";

#[test]
fn argv_is_wrapped_in_a_kill_timeout_and_marked() {
    let c = Command::new(["cat"], Duration::from_secs(120));
    assert_eq!(
        wrap_argv(&c, ID).unwrap(),
        [
            "timeout",
            "-s",
            "KILL",
            "125",
            "env",
            "ISOLATION_EXEC_ID=11111111-2222-3333-4444-555555555555",
            "cat"
        ]
    );
    let c = Command::new(["sleep", "600"], Duration::from_millis(1500));
    let argv = wrap_argv(&c, ID).unwrap();
    assert_eq!(argv[3], "7");
    assert_eq!(&argv[argv.len() - 2..], ["sleep", "600"]);
}

#[test]
fn env_goes_through_env_verbatim_after_the_marker() {
    let c = Command::new(["sh", "-c", "echo"], Duration::from_secs(10))
        .env("A", "one two")
        .env("B", "x'y\"z");
    assert_eq!(
        wrap_argv(&c, ID).unwrap(),
        [
            "timeout",
            "-s",
            "KILL",
            "15",
            "env",
            "ISOLATION_EXEC_ID=11111111-2222-3333-4444-555555555555",
            "A=one two",
            "B=x'y\"z",
            "sh",
            "-c",
            "echo"
        ]
    );
}

fn refusal(c: &Command) -> Option<Refused> {
    wrap_argv(c, ID).err().and_then(|e| e.refusal())
}

#[test]
fn commands_that_would_be_misparsed_are_refused_as_requests() {
    let s = Duration::from_secs(1);
    // `env` is always the program now, so an '=' in argv[0] is always an assignment.
    assert_eq!(refusal(&Command::new(["A=b"], s)), Some(Refused::Request));
    assert_eq!(
        refusal(&Command::new(["A=b"], s).env("X", "1")),
        Some(Refused::Request)
    );
    assert_eq!(
        refusal(&Command::new(["ls"], s).env("ISOLATION_EXEC_ID", "x")),
        Some(Refused::Request)
    );
    for bad in [
        Command::new(["-x"], s),
        Command::new([""], s),
        Command::new(["ls"], Duration::ZERO),
    ] {
        assert_eq!(refusal(&bad), Some(Refused::Request));
    }
}

fn exited(code: i32) -> Status {
    status(serde_json::json!({
        "status": "Failure", "reason": "NonZeroExitCode",
        "details": {"causes": [{"reason": "ExitCode", "message": code.to_string()}]}
    }))
}

#[test]
fn a_kill_decides_how_the_command_ended() {
    let killed = Ok(ExitStatus::Killed { signal: Some(9) });
    // Killed by the marker: the in-pod timeout reports 137.
    assert_eq!(resolve_exit(Some(&exited(137)), true), killed);
    // The stream ending with no status after a kill is the kill, not a loss.
    assert_eq!(resolve_exit(None, true), killed);
    // Without a kill, nothing changes.
    assert_eq!(
        resolve_exit(Some(&exited(137)), false),
        Ok(ExitStatus::Exited(137))
    );
    assert!(matches!(
        resolve_exit(None, false),
        Err(IsolationError::Gone(_))
    ));
    // A command that had exited cleanly first stays exited.
    let ok = status(serde_json::json!({"status": "Success"}));
    assert_eq!(resolve_exit(Some(&ok), true), Ok(ExitStatus::Exited(0)));
}

fn api_error(code: u16, message: &str) -> kube::Error {
    kube::Error::Api(
        kube::core::Status::failure(message, "")
            .with_code(code)
            .boxed(),
    )
}

fn cold_node() -> kube::Error {
    api_error(
        500,
        "error dialing backend: remote error: tls: internal error",
    )
}

/// Runs [`retry_cold_node`] over `results` in order, recording each wait.
async fn retried(
    results: Vec<Result<u8, kube::Error>>,
) -> (Result<u8, kube::Error>, usize, Vec<Duration>) {
    let results = std::sync::Mutex::new(results.into_iter());
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let waits = std::sync::Mutex::new(Vec::new());
    let out = retry_cold_node(
        || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let next = results.lock().unwrap().next().expect("no attempt left");
            async move { next }
        },
        |d| {
            waits.lock().unwrap().push(d);
            async {}
        },
    )
    .await;
    let calls = calls.into_inner();
    (out, calls, waits.into_inner().unwrap())
}

#[test]
fn only_a_kubelet_dial_failure_counts_as_a_cold_node() {
    assert!(kubelet_unreachable(&cold_node()));
    assert!(!kubelet_unreachable(&api_error(500, "container not found")));
    assert!(!kubelet_unreachable(&api_error(
        403,
        "error dialing backend"
    )));
    assert!(!kubelet_unreachable(&api_error(
        404,
        "pods \"x\" not found"
    )));
}

#[tokio::test]
async fn an_exec_on_a_cold_node_is_tried_again_until_the_kubelet_answers() {
    let (out, calls, waits) = retried(vec![Err(cold_node()), Err(cold_node()), Ok(7)]).await;
    assert_eq!(out.unwrap(), 7);
    assert_eq!(calls, 3);
    assert_eq!(
        waits,
        vec![Duration::from_millis(250), Duration::from_millis(500)]
    );
}

#[tokio::test]
async fn any_other_error_is_returned_at_once() {
    let (out, calls, waits) =
        retried(vec![Err(api_error(500, "container not found")), Ok(7)]).await;
    assert!(matches!(out, Err(kube::Error::Api(s)) if s.message == "container not found"));
    assert_eq!(calls, 1);
    assert!(waits.is_empty());
}

#[tokio::test]
async fn the_retries_stop_within_the_budget() {
    let (out, calls, waits) = retried((0..50).map(|_| Err(cold_node())).collect()).await;
    assert!(out.as_ref().is_err_and(kubelet_unreachable));
    let total: Duration = waits.iter().sum();
    assert!(total <= COLD_NODE_BUDGET, "waited {total:?}");
    assert!(
        total >= COLD_NODE_BUDGET - COLD_NODE_MAX_WAIT,
        "gave up early, after {total:?}"
    );
    assert!(waits.iter().all(|w| *w <= COLD_NODE_MAX_WAIT));
    assert_eq!(calls, waits.len() + 1);
}
