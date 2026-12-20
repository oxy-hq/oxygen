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

// ── Placed before the run starts (`runner::placement`) ─────────────────────

use crate::runner::placement::{self, Placed, Prepared, RunToPlace};

async fn prepared(runs: &IsolatedRuns, kind: &str) -> Prepared {
    let run = RunToPlace {
        run_id: "run-1",
        workspace_id: WORKSPACE,
        source_kind: kind,
    };
    placement::prepare(Some(runs), &DatabaseConnection::default(), run).await
}

fn runs_with(port: &Arc<FakeIsolation>, org: Option<Uuid>) -> IsolatedRuns {
    IsolatedRuns {
        isolation: port.clone(),
        gate: Arc::new(Gate(Ok(org))),
    }
}

/// No environment free: the run waits, and nothing was started or held.
#[tokio::test]
async fn no_free_environment_is_a_wait_not_a_failure() {
    let port = FakeIsolation::new(
        Acquire::Fails(IsolationError::Capacity("the pool is empty".into())),
        loads(),
    );

    let outcome = prepared(&runs_with(&port, Some(ORG)), "rest_api").await;

    let Prepared::Wait(reason) = outcome else {
        panic!("expected a wait");
    };
    assert!(reason.contains("the pool is empty"), "{reason}");
    port.seen(|seen| {
        assert_eq!(seen.asked.len(), 1);
        assert_eq!(seen.released, 0, "nothing was held");
    });
}

/// A refusal is not waited on: the same request is refused the same way.
#[tokio::test]
async fn a_refused_environment_fails_the_run() {
    let refused = IsolationError::refused(Refused::Network, "no public_only");
    let port = FakeIsolation::new(Acquire::Fails(refused), loads());

    let outcome = prepared(&runs_with(&port, Some(ORG)), "rest_api").await;

    let Prepared::Ready(Placed::Refused(error)) = outcome else {
        panic!("expected a refusal");
    };
    assert!(
        error.starts_with("the isolated environment was refused"),
        "{error}"
    );
}

/// Flag off: in process, and nothing acquired.
#[tokio::test]
async fn flag_off_is_placed_in_process() {
    let port = FakeIsolation::new(Acquire::Grants, loads());

    let outcome = prepared(&runs_with(&port, None), "rest_api").await;

    assert!(matches!(outcome, Prepared::Ready(Placed::InProcess)));
    port.seen(|seen| assert!(seen.asked.is_empty()));
}

/// QuickBooks with the flag on is refused before anything is acquired.
#[tokio::test]
async fn quickbooks_is_refused_before_acquiring() {
    let port = FakeIsolation::new(Acquire::Grants, loads());

    let outcome = prepared(&runs_with(&port, Some(ORG)), "quickbooks").await;

    let Prepared::Ready(Placed::Refused(error)) = outcome else {
        panic!("expected a refusal");
    };
    assert_eq!(error, QUICKBOOKS_REFUSED);
    port.seen(|seen| assert!(seen.asked.is_empty()));
}

/// The environment the executor acquired is the one the run uses and
/// releases: nothing more is acquired.
#[tokio::test]
async fn a_placed_environment_is_the_one_the_run_uses_and_releases() {
    let port = FakeIsolation::new(Acquire::Grants, loads());
    let Prepared::Ready(Placed::Isolated { env, org }) =
        prepared(&runs_with(&port, Some(ORG)), "rest_api").await
    else {
        panic!("expected an environment");
    };
    assert_eq!(org, ORG);
    let p = parent();

    let request = acquire_request(&target("rest_api"));
    let outcome = run_held(env, &request, async { Ok(start()) }, p.ports).await;

    assert_eq!(outcome.result.expect("loaded").load_id, "load-1");
    port.seen(|seen| {
        assert_eq!(seen.asked.len(), 1, "only the executor's acquire");
        assert_eq!(seen.execs.len(), 1);
        assert_eq!(seen.released, 1, "the run released it");
    });
}

/// The worker with `placed`, the gate saying isolated, driving a spec of
/// `kind`.
async fn placed_outcome(
    port: &Arc<FakeIsolation>,
    placed: Placed,
    kind: &str,
) -> agentic_core::delegation::TaskOutcome {
    let worker = crate::AirwayWorker::new(
        Arc::new(DatabaseConnection::default()),
        crate::AirwayAdmission::default(),
        agentic_core::run_observers::RunObservers::none().lake_writes(),
    )
    .with_isolated_runs(Some(runs_with(port, Some(ORG))))
    .with_placement(placed);
    let spec = crate::AirwayPipelineSpec::from_yaml_str(&format!(
        "name: orders_sync\nsource:\n  kind: {kind}\n  config: {{}}\ndestination:\n  kind: memory\n"
    ))
    .expect("spec");
    let mut task = worker.execute(spec, None, "run-1".into(), WORKSPACE);
    task.outcomes.recv().await.expect("an outcome")
}

/// Placed in process, the worker runs in process even with the gate on now:
/// the executor's decision stands, and nothing is acquired.
#[tokio::test]
async fn the_worker_keeps_an_in_process_placement() {
    let port = FakeIsolation::new(Acquire::Grants, loads());

    let outcome = placed_outcome(&port, Placed::InProcess, "no_such_kind").await;

    let agentic_core::delegation::TaskOutcome::Failed(error) = outcome else {
        panic!("expected the in-process run to fail: {outcome:?}");
    };
    assert!(!error.contains("isolated"), "{error}");
    port.seen(|seen| assert!(seen.asked.is_empty(), "nothing acquired"));
}

/// A refused placement fails the run with its reason, and nothing is
/// acquired.
#[tokio::test]
async fn the_worker_fails_a_refused_placement_with_its_reason() {
    let port = FakeIsolation::new(Acquire::Grants, loads());
    let placed = Placed::Refused("the reason it went nowhere".into());

    let outcome = placed_outcome(&port, placed, "rest_api").await;

    let agentic_core::delegation::TaskOutcome::Failed(error) = outcome else {
        panic!("expected a failed run: {outcome:?}");
    };
    assert!(error.contains("the reason it went nowhere"), "{error}");
    port.seen(|seen| assert!(seen.asked.is_empty(), "nothing acquired"));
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

/// Until `holds` is true of what the port saw, or 5 s pass.
async fn until_seen(port: &Arc<FakeIsolation>, holds: impl Fn(&Seen) -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !port.seen(&holds) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the port never saw it");
}

/// A Stop while the executor waits for an environment drops `prepare`. The
/// acquire still finishes, and the environment it got is dropped (released),
/// not left holding a sandbox and a slot of the org's cap until its TTL.
#[tokio::test]
async fn a_dropped_placement_still_finishes_its_acquire_and_lets_the_environment_go() {
    let go = Arc::new(tokio::sync::Notify::new());
    let port = FakeIsolation::new(Acquire::GrantsWhen(go.clone()), loads());
    let runs = runs_with(&port, Some(ORG));
    let placing = tokio::spawn(async move {
        let _ = prepared(&runs, "rest_api").await;
    });
    until_seen(&port, |seen| seen.asked.len() == 1).await;

    placing.abort();
    assert!(placing.await.expect_err("aborted").is_cancelled());
    go.notify_one();

    until_seen(&port, |seen| seen.dropped == 1).await;
}
