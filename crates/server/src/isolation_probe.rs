//! `IsolationProbeExecutor`: runs one `isolation_probe` `TaskSpec::Custom` on
//! the global-run fleet, the first consumer of the isolation port
//! (`oxy_isolation::Isolation`, handed out by [`crate::isolation_port`]).
//!
//! Staff queue it through `POST /api/admin/isolation-probe` (`oxy-api-admin`,
//! which owns the payload and the kind). It acquires an isolated environment
//! for the workspace, runs a few commands in the one environment, times every
//! step, always releases, and answers with a report as the run's metadata. It
//! measures what an Airway or decision run would pay to run isolated: acquire
//! and release, the time to start a command, stdin and stdout throughput, and
//! writes to scratch. The mechanism is `internal-docs/agentic-runtime-integration.md`
//! ("One-shot queue work"); the design is `internal-docs/isolation-port.md`.
//!
//! **What it stores:** timings, byte counts, exit statuses and at most a 2 KiB
//! stderr tail of the staff-supplied command: platform diagnostics, not org
//! data. A process with no backend refuses at acquire, and the run fails
//! naming that; nothing falls back to running in this process.

mod exec;

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use futures::future::FutureExt;
pub(crate) use oxy_api_admin::isolation_probe::ISOLATION_PROBE_KIND;
use oxy_api_admin::isolation_probe::{IsolationProbeTask, MinLevel};
use oxy_isolation::{
    AcquireRequest, Capabilities, Grant, IsolatedEnv, Isolation, IsolationError, Level, Network,
    Owner, Profile, Resources,
};
use oxy_shared::feature_flags::{FeatureFlags, FlagScope, ISOLATION_PROBE};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use self::exec::{ExecReport, ExecSpec, TAIL_BYTES, ms, plan, run_one};
use crate::isolation_reports::RunReports;

/// How long the probe's environment may live: the backend ends it after this
/// even if the worker dies mid-run.
const PROBE_TTL: Duration = Duration::from_secs(15 * 60);

pub struct IsolationProbeExecutor {
    /// The port this process hands isolated work (`isolation_port::port()`).
    pub isolation: Arc<dyn Isolation>,
    pub flags: &'static dyn FeatureFlags,
    /// Where a probe that broke in its sandbox keeps its report.
    pub reports: Arc<dyn RunReports>,
}

#[async_trait]
impl TaskExecutor for IsolationProbeExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let TaskSpec::Custom { kind, payload } = &assignment.spec else {
            return Err(format!(
                "unexpected spec for IsolationProbeExecutor: {:?}",
                assignment.spec
            ));
        };
        if kind != ISOLATION_PROBE_KIND {
            return Err(format!("unknown isolation probe kind: {kind}"));
        }
        let task: IsolationProbeTask = serde_json::from_value(payload.clone())
            .map_err(|e| format!("bad isolation probe payload: {e}"))?;
        task.validate()
            .map_err(|e| format!("bad isolation probe payload: {e}"))?;

        let (events, event_rx) = mpsc::channel(32);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let cancel = CancellationToken::new();
        let probe = Probe {
            isolation: self.isolation.clone(),
            flags: self.flags,
            reports: self.reports.clone(),
            task,
            run_id: assignment.run_id,
            events,
            cancel: cancel.clone(),
        };
        agentic_core::hub_task::spawn_with_hub(async move {
            let _ = outcome_tx.send(probe.outcome().await).await;
        });
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

struct Probe {
    isolation: Arc<dyn Isolation>,
    flags: &'static dyn FeatureFlags,
    reports: Arc<dyn RunReports>,
    task: IsolationProbeTask,
    run_id: String,
    events: mpsc::Sender<(String, Value)>,
    cancel: CancellationToken,
}

/// The report stored as the run's metadata.
#[derive(Debug, Serialize)]
struct Report {
    backend: &'static str,
    level: &'static str,
    env_id: String,
    grant: GrantReport,
    acquire_ms: f64,
    release_ms: f64,
    release_error: Option<String>,
    execs: Vec<ExecReport>,
    stderr_tail: Option<String>,
    dd_summary: Option<String>,
    /// Why a probe that broke in its sandbox stopped; absent on a finished one.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct GrantReport {
    network_enforced: bool,
    resources_enforced: bool,
}

/// How the commands ended: all of them ran, one hit an environment error
/// (with the reports before it), or the task was cancelled.
enum Ran {
    Finished(Vec<ExecReport>),
    Broke(Vec<ExecReport>, IsolationError),
    Cancelled,
}

impl Probe {
    /// Whatever happened, as a terminal outcome: a panic included, or the run
    /// would sit `running` with nothing left to end it. (An environment a panic
    /// leaves is released by its drop, and the TTL is the backstop.)
    async fn outcome(self) -> TaskOutcome {
        let run_id = self.run_id.clone();
        match AssertUnwindSafe(self.run()).catch_unwind().await {
            Ok(outcome) => outcome,
            Err(_) => {
                tracing::error!(%run_id, "isolation probe panicked");
                TaskOutcome::Failed("isolation probe panicked".to_string())
            }
        }
    }

    async fn run(&self) -> TaskOutcome {
        let org = self.task.org_id;
        if !self.flags.enabled(ISOLATION_PROBE, FlagScope::Org(org)) {
            return TaskOutcome::Failed("isolation_probe is off for this org".to_string());
        }
        self.emit(
            "isolation_probe_started",
            json!({
                "workspace_id": self.task.workspace_id,
                "min_level": self.task.min_level.as_str(),
                "execs": self.task.execs,
            }),
        )
        .await;
        let request = acquire_request(&self.task, &self.run_id);
        let started = Instant::now();
        let env = match self.isolation.acquire(request.clone()).await {
            Ok(env) => env,
            Err(e) => return TaskOutcome::Failed(acquire_failure(&e)),
        };
        let acquire_ms = ms(started.elapsed());
        let (env_id, grant) = (env.id().to_string(), env.grant().clone());

        let ran = match grant.satisfies(&request) {
            Ok(()) => self.execs(&*env, &grant).await,
            Err(why) => Ran::Broke(
                Vec::new(),
                IsolationError::Backend(format!("the grant does not honour the request: {why}")),
            ),
        };

        let released = Instant::now();
        let release = env.release().await;
        let release_ms = ms(released.elapsed());
        if let Err(e) = &release {
            tracing::warn!(run_id = %self.run_id, %env_id, error = %e, "isolation probe: release failed");
        }
        let release_error = release.err().map(|e| e.to_string());

        let timings = (acquire_ms, release_ms, release_error);
        self.ended(ran, (env_id, &grant), timings).await
    }

    /// The outcome of how the commands ended, with its report.
    async fn ended(
        &self,
        ran: Ran,
        (env_id, grant): (String, &Grant),
        timings: (f64, f64, Option<String>),
    ) -> TaskOutcome {
        let backend = self.isolation.backend().name;
        match ran {
            Ran::Cancelled => TaskOutcome::Cancelled,
            Ran::Broke(execs, e) => {
                let done = execs.len();
                let report = build_report(backend, env_id, grant, timings, execs);
                self.broke(report, done, e).await
            }
            Ran::Finished(execs) => {
                let report = build_report(backend, env_id, grant, timings, execs);
                TaskOutcome::Done {
                    answer: summary(&report),
                    metadata: serde_json::to_value(&report).ok(),
                }
            }
        }
    }

    /// A probe that broke in its sandbox fails, and keeps the report of the
    /// commands before the break, with the error ([`RunReports`]).
    async fn broke(&self, mut report: Report, done: usize, e: IsolationError) -> TaskOutcome {
        let message = format!(
            "after {done} of {} commands: {e} (retryable: {})",
            self.task.execs,
            e.retryable()
        );
        report.error = Some(e.to_string());
        if let Ok(report) = serde_json::to_value(&report) {
            self.reports.record_failed(&self.run_id, report).await;
        }
        TaskOutcome::Failed(message)
    }

    /// Run the planned commands in order, in the one environment, until
    /// cancelled, an environment error, or the last.
    async fn execs(&self, env: &dyn IsolatedEnv, grant: &Grant) -> Ran {
        let scratch = grant.scratch_dir.clone().unwrap_or_default();
        let timeout = Duration::from_secs(self.task.timeout_secs as u64);
        let mut reports = Vec::new();
        for spec in plan(&self.task, &scratch) {
            let step = self.exec_one(env, &spec, timeout);
            let result = tokio::select! {
                result = step => result,
                _ = self.cancel.cancelled() => return Ran::Cancelled,
            };
            match result {
                Ok(report) => reports.push(report),
                Err(e) => return Ran::Broke(reports, e),
            }
        }
        Ran::Finished(reports)
    }

    async fn exec_one(
        &self,
        env: &dyn IsolatedEnv,
        spec: &ExecSpec,
        timeout: Duration,
    ) -> Result<ExecReport, IsolationError> {
        let report = run_one(env, spec, timeout).await?;
        self.emit("isolation_probe_exec", json!(&report)).await;
        Ok(report)
    }

    async fn emit(&self, kind: &str, payload: Value) {
        let _ = self.events.send((kind.to_string(), payload)).await;
    }
}

/// What the probe asks the port for: a small environment, no network.
fn acquire_request(task: &IsolationProbeTask, run_id: &str) -> AcquireRequest {
    AcquireRequest {
        profile: Profile::new(Profile::PROBE),
        resources: Resources {
            cpu_millis: 500,
            memory_mib: 512,
            scratch_mib: 64,
        },
        network: Network::None,
        ttl: PROBE_TTL,
        owner: Owner::Workspace {
            org: task.org_id,
            workspace: task.workspace_id,
        },
        min_level: match task.min_level {
            MinLevel::Microvm => Level::MicroVm,
            MinLevel::Process => Level::Process,
        },
        purpose: format!("{ISOLATION_PROBE_KIND}:{run_id}"),
        idle_timeout: None,
        needs: Capabilities::NONE,
    }
}

/// The failed run's error text: what was refused and whether to try again.
fn acquire_failure(error: &IsolationError) -> String {
    let advice = if error.retryable() {
        "retryable: try again later"
    } else {
        "not retryable: the same request fails the same way"
    };
    format!("could not acquire an isolated environment: {error} ({advice})")
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Process => "process",
        Level::MicroVm => "microvm",
    }
}

/// The report of a finished run. The level is the grant's: what this
/// environment actually was, not the most the backend offers.
fn build_report(
    backend: &'static str,
    env_id: String,
    grant: &Grant,
    (acquire_ms, release_ms, release_error): (f64, f64, Option<String>),
    execs: Vec<ExecReport>,
) -> Report {
    let stderr_tail = execs
        .iter()
        .rev()
        .find(|e| !e.stderr_tail.is_empty())
        .map(|e| tail_text(&e.stderr_tail));
    let dd_summary = execs
        .iter()
        .rev()
        .find(|e| e.name.starts_with("scratch_write"))
        .and_then(|e| last_line(&e.stdout_tail));
    Report {
        backend,
        level: level_name(grant.level),
        env_id,
        grant: GrantReport {
            network_enforced: grant.network_enforced,
            resources_enforced: grant.resources_enforced,
        },
        acquire_ms,
        release_ms,
        release_error,
        execs,
        stderr_tail,
        dd_summary,
        error: None,
    }
}

/// The text of a kept tail, never over [`TAIL_BYTES`] once decoded.
fn tail_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes).into_owned();
    if text.len() <= TAIL_BYTES {
        return text;
    }
    let mut start = text.len() - TAIL_BYTES;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_string()
}

fn last_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
}

/// The run's one-line answer.
fn summary(report: &Report) -> String {
    let failed = report.execs.iter().filter(|e| !e.succeeded()).count();
    let outcome = match failed {
        0 => format!("{} commands ok", report.execs.len()),
        n => format!("{n} of {} commands did not exit 0", report.execs.len()),
    };
    format!(
        "isolation probe on {} ({}): acquire {} ms, {outcome}, release {} ms",
        report.backend, report.level, report.acquire_ms, report.release_ms
    )
}
