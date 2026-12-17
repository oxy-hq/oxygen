//! `runner::isolated` through `AirwayWorker`, and the run's secrets: the
//! fakes are `isolated_tests`'.

use super::*;

/// The worker with `runs` installed, driving a spec of `kind`.
async fn worker_outcome(runs: IsolatedRuns, kind: &str) -> agentic_core::delegation::TaskOutcome {
    let worker = crate::AirwayWorker::new(
        Arc::new(DatabaseConnection::default()),
        crate::AirwayAdmission::default(),
        agentic_core::run_observers::RunObservers::none().lake_writes(),
    )
    .with_isolated_runs(Some(runs));
    let spec = crate::AirwayPipelineSpec::from_yaml_str(&format!(
        "name: orders_sync\nsource:\n  kind: {kind}\n  config: {{}}\ndestination:\n  kind: memory\n"
    ))
    .expect("spec");
    let mut task = worker.execute(spec, None, "run-1".into(), WORKSPACE);
    task.outcomes.recv().await.expect("an outcome")
}

/// Flag off: the run is the in-process one (here it fails on the unknown
/// kind, in process) and nothing is acquired.
#[tokio::test]
async fn flag_off_runs_in_process_and_acquires_nothing() {
    let port = FakeIsolation::new(Acquire::Grants, loads());
    let runs = IsolatedRuns {
        isolation: port.clone(),
        gate: Arc::new(Gate(Ok(None))),
    };

    let outcome = worker_outcome(runs, "no_such_kind").await;

    let agentic_core::delegation::TaskOutcome::Failed(error) = outcome else {
        panic!("expected the in-process run to fail: {outcome:?}");
    };
    assert!(!error.contains("isolated"), "{error}");
    port.seen(|seen| assert!(seen.asked.is_empty(), "nothing acquired"));
}

/// Flag on and no claim: the worker fails the run with the claim's error,
/// retryable, and never reaches the in-process path.
#[tokio::test]
async fn flag_on_with_no_claim_fails_without_running_in_process() {
    let port = FakeIsolation::new(
        Acquire::Fails(IsolationError::Capacity("the pool is empty".into())),
        loads(),
    );
    let runs = IsolatedRuns {
        isolation: port.clone(),
        gate: Arc::new(Gate(Ok(Some(ORG)))),
    };

    let outcome = worker_outcome(runs, "no_such_kind").await;

    let agentic_core::delegation::TaskOutcome::Failed(error) = outcome else {
        panic!("expected a failed run: {outcome:?}");
    };
    assert!(
        error.starts_with("airway: no isolated environment"),
        "{error}"
    );
    assert!(error.contains("can be retried"), "{error}");
    port.seen(|seen| assert_eq!(seen.asked.len(), 1));
}

// ── The run's secrets ───────────────────────────────────────────────────────

/// What resolution added is a secret (and a DSN's password on its own);
/// what the YAML already said is not.
#[test]
fn resolved_secrets_are_what_resolution_added() {
    let before = json!({
        "source": {"kind": "toast", "config": {"client_secret_var": "TOAST", "restaurant": "r-1"}},
        "destination": {"database": "lake", "dataset_name": "raw"},
    });
    let after = json!({
        "source": {"kind": "toast", "config": {"client_secret": "s3cr3t-value", "restaurant": "r-1"}},
        "destination": {"kind": "postgres", "config": {
            "connection_string": "postgres://role:pw-98765@db.example.com/ws",
            "dataset_name": "raw",
        }},
    });

    let secrets = resolved_secrets(&before, &after).0;

    assert_eq!(secrets["source.config.client_secret"], "s3cr3t-value");
    assert_eq!(
        secrets["destination.config.connection_string.password"],
        "pw-98765"
    );
    assert!(secrets.contains_key("destination.config.connection_string"));
    assert!(
        !secrets.contains_key("source.config.restaurant"),
        "{secrets:?}"
    );
    assert!(!secrets.contains_key("source.kind"), "{secrets:?}");
    assert!(
        !secrets.contains_key("destination.kind")
            && !secrets.contains_key("destination.config.dataset_name"),
        "only the DSN of the destination: {secrets:?}"
    );
    assert_eq!(secrets.len(), 3, "{secrets:?}");
}

/// Resolution fills identifiers too (a filesystem `base_path_var`, its
/// `username_var`, a `client_id_var`). They are not secrets: scrubbing them
/// would rewrite every path and table name in what the run reports. A
/// password inside a resolved `base_path` URL still is one.
#[test]
fn resolved_identifiers_are_not_secrets() {
    let before = json!({
        "source": {"kind": "filesystem", "config": {
            "base_path_var": "DROP", "username_var": "USER", "password_var": "PASS",
            "client_id_var": "CLIENT",
        }},
    });
    let after = json!({
        "source": {"kind": "filesystem", "config": {
            "base_path": "sftp://orders:pw-55555@vendor.example.com/drop",
            "username": "orders",
            "password": "hunter-22",
            "client_id": "client-123",
        }},
    });

    let secrets = resolved_secrets(&before, &after).0;

    assert_eq!(secrets["source.config.password"], "hunter-22");
    assert_eq!(secrets["source.config.base_path.password"], "pw-55555");
    for field in ["base_path", "username", "client_id"] {
        assert!(
            !secrets.contains_key(&format!("source.config.{field}")),
            "{field} is an identifier: {secrets:?}"
        );
    }
    assert_eq!(secrets.len(), 2, "{secrets:?}");
}

fn redactor() -> crate::runner::redact::Redactor {
    let secret = "k".repeat(100);
    crate::runner::redact::Redactor::new(&Secrets(
        [("api_key".to_string(), secret)].into_iter().collect(),
    ))
}

/// A secret that straddles where the tail starts is scrubbed whole before
/// the tail is cut, so none of it is left.
#[test]
fn a_secret_across_the_tail_boundary_is_scrubbed_whole() {
    let secret = "k".repeat(100);
    let stderr = format!("{secret}{}", "x".repeat(STDERR_TAIL - 50));

    let tail = stderr_tail(stderr.as_bytes(), false, &redactor());

    assert!(!tail.contains("kkkk"), "{tail}");
    assert!(tail.ends_with('x'), "{tail}");
}

/// Where the capture hit its cap, the line cut there is dropped: a secret
/// cut by the cap would no longer match.
#[test]
fn a_line_cut_by_the_cap_is_dropped() {
    let stderr = format!("panicked at main\n{}", "k".repeat(60));

    let tail = stderr_tail(stderr.as_bytes(), true, &redactor());

    assert_eq!(tail, "panicked at main");
}
