//! The isolation probe's executor, against the real local backend and against
//! doubles for the cases the local backend cannot produce.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use oxy_api_admin::isolation_probe::{ISOLATION_PROBE_KIND, IsolationProbeTask, MinLevel};
use oxy_isolation::{
    AcquireRequest, BackendInfo, Capabilities, Command, Grant, IsolatedEnv, IsolatedProcess,
    Isolation, IsolationError, Level, Network, Owner, UnconfiguredIsolation,
};
use oxy_isolation_local::{LocalConfig, LocalIsolation};
use oxy_shared::feature_flags::{FeatureFlags, FlagScope};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::isolation_probe::IsolationProbeExecutor;
use crate::isolation_reports::RecordedReports;

struct Flags(bool);

impl FeatureFlags for Flags {
    fn enabled(&self, key: &'static str, _scope: FlagScope) -> bool {
        key == "isolation_probe" && self.0
    }
    fn rollout_on(&self, _flag: &'static str) -> bool {
        false
    }
}

static ON: Flags = Flags(true);
static OFF: Flags = Flags(false);

fn task(min_level: MinLevel) -> IsolationProbeTask {
    IsolationProbeTask {
        workspace_id: Uuid::new_v4(),
        org_id: Uuid::new_v4(),
        argv: None,
        stdin_bytes: 300_000,
        execs: 3,
        timeout_secs: 60,
        min_level,
    }
}

fn assignment(task: &IsolationProbeTask) -> TaskAssignment {
    TaskAssignment {
        task_id: "run-1".into(),
        parent_task_id: None,
        run_id: "run-1".into(),
        spec: TaskSpec::Custom {
            kind: ISOLATION_PROBE_KIND.into(),
            payload: serde_json::to_value(task).unwrap(),
        },
        policy: None,
        claim_epoch: NO_CLAIM,
    }
}

/// Run the executor to its one terminal outcome, with the events it emitted.
async fn run(
    isolation: Arc<dyn Isolation>,
    flags: &'static dyn FeatureFlags,
    task: &IsolationProbeTask,
) -> (TaskOutcome, Vec<(String, Value)>) {
    run_recording(isolation, flags, task, Arc::default()).await
}

/// [`run`], keeping in `reports` what a failed probe recorded.
async fn run_recording(
    isolation: Arc<dyn Isolation>,
    flags: &'static dyn FeatureFlags,
    task: &IsolationProbeTask,
    reports: Arc<RecordedReports>,
) -> (TaskOutcome, Vec<(String, Value)>) {
    let executor = IsolationProbeExecutor {
        isolation,
        flags,
        reports,
    };
    let ExecutingTask {
        mut events,
        mut outcomes,
        ..
    } = executor.execute(assignment(task)).await.expect("accepted");
    let outcome = outcomes.recv().await.expect("one terminal outcome");
    let mut seen = Vec::new();
    while let Some(event) = events.recv().await {
        seen.push(event);
    }
    (outcome, seen)
}

fn local() -> Arc<dyn Isolation> {
    Arc::new(LocalIsolation::new(LocalConfig::with_defaults()))
}

fn failed(outcome: TaskOutcome) -> String {
    match outcome {
        TaskOutcome::Failed(why) => why,
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[tokio::test]
async fn the_built_in_probe_runs_three_commands_in_one_local_environment() {
    let t = task(MinLevel::Process);
    let (outcome, events) = run(local(), &ON, &t).await;
    let TaskOutcome::Done { answer, metadata } = outcome else {
        panic!("expected Done, got {outcome:?}");
    };
    assert!(
        answer.contains("isolation probe on local (process)"),
        "{answer}"
    );
    let report = metadata.expect("a report");
    assert_eq!(report["backend"], json!("local"));
    assert_eq!(report["level"], json!("process"));
    assert_eq!(report["grant"]["network_enforced"], json!(false));
    assert!(report["acquire_ms"].is_number() && report["release_ms"].is_number());
    assert_eq!(report["release_error"], Value::Null);

    let execs = report["execs"].as_array().unwrap();
    assert_eq!(execs.len(), 3);
    let names: Vec<_> = execs.iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["stdin_throughput", "stdout_throughput", "scratch_write"]
    );
    // The scratch write needs GNU dd's `conv=fsync`; the contract holds on Linux.
    let checked = if cfg!(target_os = "linux") { 3 } else { 2 };
    for e in &execs[..checked] {
        assert_eq!(e["exit"], json!({"kind": "exited", "code": 0}), "{e}");
    }
    assert_eq!(execs[0]["stdin_bytes"], json!(t.stdin_bytes));
    assert_eq!(execs[1]["stdout_bytes"], json!(t.stdin_bytes));
    for e in execs {
        assert!(
            e["start_ms"].is_number() && e["total_ms"].is_number(),
            "{e}"
        );
    }

    let kinds: Vec<_> = events.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "isolation_probe_started",
            "isolation_probe_exec",
            "isolation_probe_exec",
            "isolation_probe_exec"
        ]
    );
}

#[tokio::test]
async fn a_supplied_command_gets_the_stdin_and_its_stderr_tail_is_kept() {
    let mut t = task(MinLevel::Process);
    t.argv = Some(vec!["sh".into(), "-c".into(), "cat; echo oops >&2".into()]);
    t.execs = 2;
    let (outcome, _) = run(local(), &ON, &t).await;
    let TaskOutcome::Done { metadata, .. } = outcome else {
        panic!("expected Done, got {outcome:?}");
    };
    let report = metadata.unwrap();
    for e in report["execs"].as_array().unwrap() {
        assert_eq!(e["stdin_bytes"], json!(t.stdin_bytes));
        assert_eq!(e["stdout_bytes"], json!(t.stdin_bytes));
        assert_eq!(e["stderr_bytes"], json!(5));
    }
    assert_eq!(report["stderr_tail"], json!("oops\n"));
}

#[tokio::test]
async fn a_process_with_no_backend_fails_the_run_naming_it() {
    let (outcome, events) = run(
        Arc::new(UnconfiguredIsolation),
        &ON,
        &task(MinLevel::Process),
    )
    .await;
    let why = failed(outcome);
    assert!(why.contains("no isolation backend is configured"), "{why}");
    assert!(why.contains("not retryable"), "{why}");
    assert_eq!(events.len(), 1, "only the start was announced: {events:?}");
}

#[tokio::test]
async fn a_flag_that_went_off_fails_the_run_before_anything_is_acquired() {
    let (outcome, events) = run(local(), &OFF, &task(MinLevel::Process)).await;
    assert_eq!(failed(outcome), "isolation_probe is off for this org");
    assert!(events.is_empty(), "{events:?}");
}

#[tokio::test]
async fn a_microvm_floor_is_refused_by_a_backend_that_gives_a_process() {
    let (outcome, _) = run(local(), &ON, &task(MinLevel::Microvm)).await;
    let why = failed(outcome);
    assert!(why.contains("isolation request refused"), "{why}");
    assert!(why.contains("not retryable"), "{why}");
}

#[tokio::test]
async fn a_payload_outside_its_bounds_is_refused_before_it_runs() {
    let mut t = task(MinLevel::Process);
    t.execs = 0;
    let executor = IsolationProbeExecutor {
        isolation: local(),
        flags: &ON,
        reports: Arc::new(RecordedReports::default()),
    };
    let err = executor
        .execute(assignment(&t))
        .await
        .err()
        .expect("refused");
    assert!(err.contains("execs"), "{err}");
}

/// A backend whose environments fail on exec, recording what it was asked and
/// whether the environment was released.
struct Breaking {
    asked: Mutex<Option<AcquireRequest>>,
    released: Arc<AtomicBool>,
}

struct BrokenEnv {
    grant: Grant,
    released: Arc<AtomicBool>,
}

#[async_trait]
impl Isolation for Breaking {
    fn backend(&self) -> BackendInfo {
        BackendInfo {
            name: "breaking",
            level: Level::MicroVm,
            capabilities: Capabilities::NONE,
        }
    }
    async fn acquire(
        &self,
        request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let microvm = request.min_level == Level::MicroVm;
        let grant = Grant {
            level: request.min_level,
            network: request.network.clone(),
            network_enforced: microvm,
            resources: request.resources,
            resources_enforced: microvm,
            ttl: request.ttl,
            idle_timeout: request.idle_timeout,
            capabilities: request.needs,
            scratch_dir: Some("/scratch".into()),
        };
        *self.asked.lock().unwrap() = Some(request);
        Ok(Box::new(BrokenEnv {
            grant,
            released: self.released.clone(),
        }))
    }
}

#[async_trait]
impl IsolatedEnv for BrokenEnv {
    fn id(&self) -> &str {
        "broken-1"
    }
    fn grant(&self) -> &Grant {
        &self.grant
    }
    async fn exec(&self, _command: Command) -> Result<IsolatedProcess, IsolationError> {
        Err(IsolationError::Gone("the node was lost".into()))
    }
    async fn release(self: Box<Self>) -> Result<(), IsolationError> {
        self.released.store(true, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn an_environment_that_breaks_is_still_released_and_the_run_says_so() {
    let released = Arc::new(AtomicBool::new(false));
    let backend = Arc::new(Breaking {
        asked: Mutex::new(None),
        released: released.clone(),
    });
    let t = task(MinLevel::Microvm);
    let reports = Arc::new(RecordedReports::default());
    let (outcome, _) = run_recording(backend.clone(), &ON, &t, reports.clone()).await;
    let why = failed(outcome);
    assert!(why.contains("after 0 of 3 commands"), "{why}");
    assert!(why.contains("the node was lost"), "{why}");

    // The failed run keeps its report: the sandbox, its timings and the error.
    let kept = reports.taken();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let (run_id, report) = &kept[0];
    assert_eq!(run_id, "run-1");
    assert_eq!(report["env_id"], "broken-1");
    assert!(report["acquire_ms"].is_number(), "{report}");
    assert!(report["release_ms"].is_number(), "{report}");
    assert!(
        report["error"]
            .as_str()
            .unwrap()
            .contains("the node was lost"),
        "{report}"
    );
    assert!(
        released.load(Ordering::SeqCst),
        "the environment was not released"
    );

    // What the probe asks the port for.
    let asked = backend.asked.lock().unwrap().clone().expect("acquired");
    assert_eq!(asked.profile.as_str(), "probe");
    assert_eq!(
        (
            asked.resources.cpu_millis,
            asked.resources.memory_mib,
            asked.resources.scratch_mib
        ),
        (500, 512, 64)
    );
    assert_eq!(asked.network, Network::None);
    assert_eq!(asked.ttl.as_secs(), 15 * 60);
    assert_eq!(
        asked.owner,
        Owner::Workspace {
            org: t.org_id,
            workspace: t.workspace_id
        }
    );
    assert_eq!(asked.min_level, Level::MicroVm);
    assert_eq!(asked.purpose, "isolation_probe:run-1");
}

/// A backend whose one command runs until it is killed, recording the kill and
/// the release.
struct Hanging {
    started: Arc<tokio::sync::Notify>,
    killed: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
}

struct HangingEnv {
    grant: Grant,
    started: Arc<tokio::sync::Notify>,
    killed: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
}

#[async_trait]
impl Isolation for Hanging {
    fn backend(&self) -> BackendInfo {
        BackendInfo {
            name: "hanging",
            level: Level::Process,
            capabilities: Capabilities::NONE,
        }
    }
    async fn acquire(
        &self,
        request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let grant = Grant {
            level: Level::Process,
            network: request.network.clone(),
            network_enforced: false,
            resources: request.resources,
            resources_enforced: false,
            ttl: request.ttl,
            idle_timeout: request.idle_timeout,
            capabilities: request.needs,
            scratch_dir: Some("/scratch".into()),
        };
        Ok(Box::new(HangingEnv {
            grant,
            started: self.started.clone(),
            killed: self.killed.clone(),
            released: self.released.clone(),
        }))
    }
}

#[async_trait]
impl IsolatedEnv for HangingEnv {
    fn id(&self) -> &str {
        "hanging-1"
    }
    fn grant(&self) -> &Grant {
        &self.grant
    }
    async fn exec(&self, _command: Command) -> Result<IsolatedProcess, IsolationError> {
        let killed = self.killed.clone();
        self.started.notify_one();
        Ok(IsolatedProcess {
            stdin: Box::pin(tokio::io::sink()),
            stdout: Box::pin(tokio::io::empty()),
            stderr: Box::pin(tokio::io::empty()),
            exit: Box::pin(std::future::pending()),
            kill: oxy_isolation::Kill::new(move || killed.store(true, Ordering::SeqCst)),
        })
    }
    async fn release(self: Box<Self>) -> Result<(), IsolationError> {
        self.released.store(true, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn a_run_cancelled_mid_command_kills_the_command_and_releases() {
    let backend = Hanging {
        started: Arc::new(tokio::sync::Notify::new()),
        killed: Arc::new(AtomicBool::new(false)),
        released: Arc::new(AtomicBool::new(false)),
    };
    let (started, killed, released) = (
        backend.started.clone(),
        backend.killed.clone(),
        backend.released.clone(),
    );
    let executor = IsolationProbeExecutor {
        isolation: Arc::new(backend),
        flags: &ON,
        reports: Arc::new(RecordedReports::default()),
    };
    let ExecutingTask {
        mut outcomes,
        cancel,
        ..
    } = executor
        .execute(assignment(&task(MinLevel::Process)))
        .await
        .expect("accepted");
    started.notified().await;
    cancel.cancel();
    let outcome = outcomes.recv().await.expect("one terminal outcome");
    assert!(matches!(outcome, TaskOutcome::Cancelled), "{outcome:?}");
    assert!(
        killed.load(Ordering::SeqCst),
        "the running command was not killed"
    );
    assert!(
        released.load(Ordering::SeqCst),
        "the environment was not released"
    );
}
