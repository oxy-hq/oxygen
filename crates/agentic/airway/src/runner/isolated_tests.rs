//! An Airway run in an isolated environment, through a fake isolation port
//! whose `exec` runs the real runner loop (`super::super::child`) on a task
//! over an in-memory pipe, as the loopback tests do. Only the environment is
//! fake: every frame crosses a byte stream, and acquire, exec, kill and
//! release are the port's own calls.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use airway::destination::LoadInfo;
use airway::state::StateStore;
use async_trait::async_trait;
use chrono::Utc;
use oxy_isolation::{
    AcquireRequest, Capabilities, Command, ExitStatus, Grant, IsolatedEnv, IsolatedProcess,
    Isolation, IsolationError, Kill, Level, Network, Owner, PlatformEndpoint, Refused,
};
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::super::child;
use super::super::engine::{RunnerEngine, RunnerRun};
use super::super::parent::{ParentPorts, RunnerOutcome};
use super::super::wire::{PROTOCOL_VERSION, RunSettings, Secrets, Start};
use super::*;
use crate::error::AirwayError;

// ── The fake port ───────────────────────────────────────────────────────────

/// What the fake's runner does once exec'd.
#[derive(Clone)]
enum Runner {
    /// The real runner loop over this engine.
    Engine(Arc<dyn RunnerEngine>),
    /// Writes `stderr` and panics before any frame, as a crashed process.
    Crash { stderr: &'static str },
}

/// How the fake answers an acquire.
#[derive(Clone)]
enum Acquire {
    Grants,
    Fails(IsolationError),
    /// Never answers.
    Hangs,
    /// Grants once the test lets it.
    GrantsWhen(Arc<tokio::sync::Notify>),
}

#[derive(Default)]
struct Seen {
    asked: Vec<AcquireRequest>,
    execs: Vec<Command>,
    released: usize,
    killed: usize,
    /// Environments dropped, released or not.
    dropped: usize,
}

struct FakeIsolation {
    acquire: Acquire,
    runner: Runner,
    seen: Arc<Mutex<Seen>>,
}

impl FakeIsolation {
    fn new(acquire: Acquire, runner: Runner) -> Arc<Self> {
        Arc::new(Self {
            acquire,
            runner,
            seen: Arc::default(),
        })
    }

    fn seen<T>(&self, f: impl FnOnce(&Seen) -> T) -> T {
        f(&self.seen.lock().unwrap())
    }
}

#[async_trait]
impl Isolation for FakeIsolation {
    fn backend(&self) -> oxy_isolation::BackendInfo {
        oxy_isolation::BackendInfo {
            name: "fake",
            level: Level::MicroVm,
            capabilities: Capabilities {
                stream_stdin: true,
                ..Capabilities::NONE
            },
        }
    }

    async fn acquire(
        &self,
        request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        self.seen.lock().unwrap().asked.push(request.clone());
        match &self.acquire {
            Acquire::Grants => Ok(Box::new(FakeEnv {
                grant: grant_for(&request),
                runner: self.runner.clone(),
                seen: self.seen.clone(),
            })),
            Acquire::Fails(e) => Err(e.clone()),
            Acquire::Hangs => std::future::pending().await,
            Acquire::GrantsWhen(go) => {
                go.notified().await;
                Ok(Box::new(FakeEnv {
                    grant: grant_for(&request),
                    runner: self.runner.clone(),
                    seen: self.seen.clone(),
                }))
            }
        }
    }
}

/// Exactly what was asked.
fn grant_for(request: &AcquireRequest) -> Grant {
    Grant {
        level: Level::MicroVm,
        network: request.network.clone(),
        network_enforced: true,
        resources: request.resources,
        resources_enforced: true,
        ttl: request.ttl,
        idle_timeout: request.idle_timeout,
        capabilities: request.needs,
        scratch_dir: Some("/scratch".to_string()),
    }
}

struct FakeEnv {
    grant: Grant,
    runner: Runner,
    seen: Arc<Mutex<Seen>>,
}

impl Drop for FakeEnv {
    fn drop(&mut self) {
        self.seen.lock().unwrap().dropped += 1;
    }
}

#[async_trait]
impl IsolatedEnv for FakeEnv {
    fn id(&self) -> &str {
        "claim-1"
    }

    fn grant(&self) -> &Grant {
        &self.grant
    }

    async fn exec(&self, command: Command) -> Result<IsolatedProcess, IsolationError> {
        self.seen.lock().unwrap().execs.push(command);
        let (parent_end, runner_end) = tokio::io::duplex(4 * 1024);
        let (runner_read, runner_write) = tokio::io::split(runner_end);
        let (stdout, stdin) = tokio::io::split(parent_end);
        let (task, stderr): (_, &'static str) = match self.runner.clone() {
            Runner::Engine(engine) => (
                agentic_core::hub_task::spawn_with_hub(async move {
                    let _ = child::serve(runner_read, runner_write, engine.as_ref()).await;
                }),
                "",
            ),
            Runner::Crash { stderr } => (
                agentic_core::hub_task::spawn_with_hub(async move {
                    let _ends = (runner_read, runner_write);
                    panic!("the runner crashed");
                }),
                stderr,
            ),
        };
        let abort = task.abort_handle();
        let seen = self.seen.clone();
        let kill = Kill::new(move || {
            seen.lock().unwrap().killed += 1;
            abort.abort();
        });
        let exit = Box::pin(async move {
            Ok(match task.await {
                Ok(()) => ExitStatus::Exited(0),
                Err(e) if e.is_cancelled() => ExitStatus::Killed { signal: Some(9) },
                Err(_) => ExitStatus::Exited(101),
            })
        });
        Ok(IsolatedProcess {
            stdin: Box::pin(stdin),
            stdout: Box::pin(stdout),
            stderr: Box::pin(std::io::Cursor::new(stderr.as_bytes())),
            exit,
            kill,
        })
    }

    async fn release(self: Box<Self>) -> Result<(), IsolationError> {
        self.seen.lock().unwrap().released += 1;
        Ok(())
    }
}

/// Says isolated, for `org`, or in process, or cannot tell.
struct Gate(Result<Option<Uuid>, String>);

#[async_trait]
impl crate::ports::IsolatedRunGate for Gate {
    async fn isolated_for(
        &self,
        _db: &DatabaseConnection,
        _workspace_id: Uuid,
    ) -> Result<Option<Uuid>, String> {
        self.0.clone()
    }
}

// ── Fixtures ────────────────────────────────────────────────────────────────

struct Script<F>(F);

fn script<F, Fut>(f: F) -> Runner
where
    F: Fn(RunnerRun) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<LoadInfo, AirwayError>> + Send + 'static,
{
    Runner::Engine(Arc::new(Script(f)))
}

#[async_trait]
impl<F, Fut> RunnerEngine for Script<F>
where
    F: Fn(RunnerRun) -> Fut + Send + Sync,
    Fut: Future<Output = Result<LoadInfo, AirwayError>> + Send,
{
    async fn run(&self, run: RunnerRun) -> Result<LoadInfo, AirwayError> {
        (self.0)(run).await
    }
}

/// Counts the loads the runner asked for over its frames.
#[derive(Default)]
struct Store(AtomicUsize);

#[async_trait]
impl StateStore for Store {
    async fn load(&self) -> Result<airway::state::StateSnapshot, airway::AirwayError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(airway::state::StateSnapshot::default())
    }

    async fn save(
        &self,
        _state: &airway::state::PipelineState,
        _schema: &airway::Schema,
        _expected_version: i64,
    ) -> Result<(), airway::AirwayError> {
        Ok(())
    }

    async fn record_load_start(
        &self,
        _load_id: &str,
        _pipeline_name: &str,
        _schema_hash: &str,
    ) -> Result<(), airway::AirwayError> {
        Ok(())
    }

    async fn record_load_complete(
        &self,
        _load_id: &str,
        _table_counts: &HashMap<String, usize>,
    ) -> Result<(), airway::AirwayError> {
        Ok(())
    }
}

fn load_info() -> LoadInfo {
    LoadInfo {
        load_id: "load-1".to_string(),
        tables_loaded: vec!["orders".into()],
        rows_loaded: HashMap::from([("orders".to_string(), 3)]),
        started_at: Utc::now(),
        finished_at: Utc::now(),
        folds: Vec::new(),
    }
}

/// Loads its state once over a frame, then succeeds.
fn loads() -> Runner {
    script(|run: RunnerRun| async move {
        run.state_store
            .load()
            .await
            .map_err(|e| AirwayError::Other(e.to_string()))?;
        Ok(load_info())
    })
}

const ORG: Uuid = Uuid::from_u128(1);
const WORKSPACE: Uuid = Uuid::from_u128(2);

fn target(kind: &str) -> IsolatedRun<'_> {
    IsolatedRun {
        run_id: "run-1",
        org: ORG,
        workspace_id: WORKSPACE,
        source_kind: kind,
    }
}

fn start() -> Start {
    Start {
        protocol: PROTOCOL_VERSION,
        spec: json!({
            "name": "orders_sync",
            "source": {"kind": "rest_api", "config": {"base_url": "https://api.example.com", "endpoints": []}},
            "destination": {"kind": "memory", "config": {}},
        }),
        secrets: Secrets([("api_key".to_string(), "k-123456".to_string())].into()),
        settings: RunSettings::default(),
    }
}

struct Parent {
    ports: ParentPorts,
    store: Arc<Store>,
    events: mpsc::Receiver<(String, Value)>,
    cancel: CancellationToken,
}

fn parent() -> Parent {
    let store = Arc::new(Store::default());
    let (tx, events) = mpsc::channel(64);
    let cancel = CancellationToken::new();
    Parent {
        ports: ParentPorts {
            state_store: store.clone(),
            credential_provider: None,
            events: tx,
            cancel: cancel.clone(),
        },
        store,
        events,
        cancel,
    }
}

fn failure(outcome: &RunnerOutcome) -> &str {
    match &outcome.result {
        Err(e) => e,
        Ok(info) => panic!("expected a failure, got load {}", info.load_id),
    }
}

// ── Flag on: through the runner ─────────────────────────────────────────────

#[tokio::test]
async fn a_run_goes_through_the_runner_in_an_environment_it_releases() {
    let port = FakeIsolation::new(Acquire::Grants, loads());
    let p = parent();

    let outcome = run(
        port.as_ref(),
        target("rest_api"),
        async { Ok(start()) },
        p.ports,
    )
    .await;

    assert_eq!(outcome.result.expect("loaded").load_id, "load-1");
    assert_eq!(
        p.store.0.load(Ordering::SeqCst),
        1,
        "the load crossed a frame"
    );
    port.seen(|seen| {
        let asked = &seen.asked[0];
        assert_eq!(asked.profile.as_str(), "airway");
        assert_eq!(asked.resources.memory_mib, 1024);
        assert_eq!(
            asked.network,
            Network::PublicAnd(vec![PlatformEndpoint::Airhouse])
        );
        assert_eq!(asked.min_level, Level::MicroVm);
        assert!(asked.needs.stream_stdin, "frames need a live stdin");
        assert_eq!(
            asked.owner,
            Owner::Workspace {
                org: ORG,
                workspace: WORKSPACE
            }
        );
        assert_eq!(asked.purpose, "airway:run-1");
        assert_eq!(seen.execs.len(), 1);
        assert_eq!(seen.execs[0].argv, ["oxy", "airway-runner"]);
        assert_eq!(
            seen.execs[0].env,
            [("TMPDIR".to_string(), "/scratch".to_string())],
            "no secret in the environment: only the scratch"
        );
        assert_eq!(seen.released, 1, "a pod is never reused");
    });
}

/// `sp_api` peaked past 1 GiB on dev: its run asks the large profile, 3 GiB.
#[test]
fn sp_api_asks_for_the_large_profile() {
    let large = acquire_request(&target("sp_api"));
    assert_eq!(large.profile.as_str(), LARGE_PROFILE);
    assert_eq!(large.resources.memory_mib, 3072);
    let small = acquire_request(&target("toast"));
    assert_eq!(small.profile.as_str(), PROFILE);
    assert_eq!(small.resources.memory_mib, 1024);
    large.validate().expect("a well-formed request");
}

#[tokio::test]
async fn the_gate_places_a_run() {
    let db = DatabaseConnection::default();
    let runs = |org| IsolatedRuns {
        isolation: FakeIsolation::new(Acquire::Grants, loads()),
        gate: Arc::new(Gate(org)),
    };
    assert!(matches!(
        placement(Some(&runs(Ok(Some(ORG)))), &db, WORKSPACE).await,
        Placement::Isolated { org, .. } if org == ORG
    ));
    assert!(matches!(
        placement(Some(&runs(Ok(None))), &db, WORKSPACE).await,
        Placement::InProcess
    ));
    assert!(
        matches!(
            placement(Some(&runs(Err("no row".into()))), &db, WORKSPACE).await,
            Placement::Unknown(why) if why.contains("can be retried")
        ),
        "a gate that cannot tell never runs in process"
    );
    assert!(
        matches!(placement(None, &db, WORKSPACE).await, Placement::InProcess),
        "nothing installed reads the flag off"
    );
}

// ── Claims that fail ────────────────────────────────────────────────────────

/// A claim that fails fails the run, says it can be retried, and runs nothing
/// anywhere: not in the environment, not in this process.
#[tokio::test]
async fn a_failed_claim_fails_the_run_retryable_and_runs_nothing() {
    let port = FakeIsolation::new(
        Acquire::Fails(IsolationError::Capacity("the pool is empty".into())),
        loads(),
    );
    let p = parent();
    let built = Arc::new(AtomicBool::new(false));
    let start_built = built.clone();
    let start = async move {
        start_built.store(true, Ordering::SeqCst);
        Ok(start())
    };

    let outcome = run(port.as_ref(), target("rest_api"), start, p.ports).await;

    let error = failure(&outcome);
    assert!(error.contains("can be retried"), "{error}");
    assert!(
        error.contains("did not run in the worker's process"),
        "{error}"
    );
    assert!(!built.load(Ordering::SeqCst), "no start was built");
    assert_eq!(p.store.0.load(Ordering::SeqCst), 0, "no engine ran");
    port.seen(|seen| assert!(seen.execs.is_empty()));
}

/// The `CLAIM_WAIT` bound holds whatever the backend does.
#[tokio::test(start_paused = true)]
async fn a_claim_that_never_answers_fails_retryable_after_the_wait() {
    let port = FakeIsolation::new(Acquire::Hangs, loads());
    let p = parent();

    let outcome = run(
        port.as_ref(),
        target("rest_api"),
        async { Ok(start()) },
        p.ports,
    )
    .await;

    let error = failure(&outcome);
    assert!(error.contains("none within 90 s"), "{error}");
    assert!(error.contains("can be retried"), "{error}");
}

#[test]
fn a_refusal_or_no_backend_is_not_called_retryable() {
    let none = claim_failure(&IsolationError::NotConfigured);
    assert!(none.contains("OXY_ISOLATION_BACKEND"), "{none}");
    let refused = claim_failure(&IsolationError::refused(Refused::Network, "no public_only"));
    assert!(!refused.contains("retried"), "{refused}");
    assert!(
        refused.contains("did not run in the worker's process"),
        "{refused}"
    );
}

/// QuickBooks fails before anything is acquired: it has no token call, and
/// with the flag on it does not stay in process.
#[tokio::test]
async fn quickbooks_fails_clearly_and_acquires_nothing() {
    let port = FakeIsolation::new(Acquire::Grants, loads());
    let p = parent();

    let outcome = run(
        port.as_ref(),
        target("quickbooks"),
        async { Ok(start()) },
        p.ports,
    )
    .await;

    assert_eq!(failure(&outcome), QUICKBOOKS_REFUSED);
    port.seen(|seen| assert!(seen.asked.is_empty()));
}

// ── Cancel and crash ────────────────────────────────────────────────────────

/// A cancel reaches the runner as a frame, its outcome comes back, and the
/// claim is released.
#[tokio::test]
async fn a_cancel_stops_the_runner_and_releases_the_claim() {
    let runner = script(|run: RunnerRun| async move {
        run.cancel.cancelled().await;
        Err(AirwayError::Other("cancelled by the parent".into()))
    });
    let port = FakeIsolation::new(Acquire::Grants, runner);
    let p = parent();
    let cancel = p.cancel.clone();
    agentic_core::hub_task::spawn_with_hub(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel.cancel();
    });

    let outcome = run(
        port.as_ref(),
        target("rest_api"),
        async { Ok(start()) },
        p.ports,
    )
    .await;

    assert!(failure(&outcome).contains("cancelled by the parent"));
    port.seen(|seen| {
        assert_eq!(seen.released, 1);
        assert_eq!(seen.killed, 0, "it stopped on its own");
    });
}

/// A runner that ignores the cancel is killed after the grace, and the claim
/// is still released.
#[tokio::test(start_paused = true)]
async fn a_runner_that_ignores_a_cancel_is_killed_and_released() {
    let runner = script(|_run: RunnerRun| std::future::pending::<Result<LoadInfo, AirwayError>>());
    let port = FakeIsolation::new(Acquire::Grants, runner);
    let p = parent();
    p.cancel.cancel();

    // Cancelled before the claim answered: nothing starts.
    let outcome = run(
        port.as_ref(),
        target("rest_api"),
        async { Ok(start()) },
        p.ports,
    )
    .await;
    assert!(failure(&outcome).contains("cancelled before it started"));
    port.seen(|seen| {
        assert!(seen.execs.is_empty());
        assert_eq!(seen.released, 1);
    });

    let runner = script(|_run: RunnerRun| std::future::pending::<Result<LoadInfo, AirwayError>>());
    let port = FakeIsolation::new(Acquire::Grants, runner);
    let p = parent();
    let cancel = p.cancel.clone();
    agentic_core::hub_task::spawn_with_hub(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        cancel.cancel();
    });
    let began = tokio::time::Instant::now();
    let outcome = run(
        port.as_ref(),
        target("rest_api"),
        async { Ok(start()) },
        p.ports,
    )
    .await;
    assert!(
        failure(&outcome).contains("was killed"),
        "{}",
        failure(&outcome)
    );
    assert!(
        began.elapsed() < Duration::from_secs(1) + CANCEL_GRACE + Duration::from_secs(5),
        "killed at the end of the grace, not later: {:?}",
        began.elapsed()
    );
    port.seen(|seen| {
        assert_eq!(seen.killed, 1);
        assert_eq!(seen.released, 1);
    });
}

/// A runner that crashes is a failed outcome naming how it exited, with its
/// stderr scrubbed of this run's secrets; and the claim is released.
#[tokio::test]
async fn a_runner_crash_is_a_failed_outcome() {
    let port = FakeIsolation::new(
        Acquire::Grants,
        Runner::Crash {
            stderr: "thread 'main' panicked: key k-123456 refused",
        },
    );
    let p = parent();

    let outcome = run(
        port.as_ref(),
        target("rest_api"),
        async { Ok(start()) },
        p.ports,
    )
    .await;

    let error = failure(&outcome);
    assert!(error.contains("ended without an outcome"), "{error}");
    assert!(error.contains("exited with 101"), "{error}");
    assert!(error.contains("[secret api_key]"), "scrubbed: {error}");
    assert!(!error.contains("k-123456"), "{error}");
    port.seen(|seen| assert_eq!(seen.released, 1));
    drop(p.events);
}

// Through the worker, and the secrets the executor hands it.
#[path = "isolated_worker_tests.rs"]
mod worker;
