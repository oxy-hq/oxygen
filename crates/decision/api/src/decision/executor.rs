//! `TaskSpec::Custom { kind: "decision_run" }`: one decision run on the durable queue,
//! resumable by batch and cancellable between steps (design §4.8).
//!
//! Flow: claim → definition (compiled rows) → entities → the app's build → open the module →
//! the loaders (pinned on first start, compared on a resume) → caps → the engine on a
//! blocking thread → candidates, sensitivity and detail → the terminal write.
//!
//! The loaders' `ctx.log` lines are kept by an invocation span: the run opens a
//! `decision_run` span around everything it does, the host opens the isolate inside it, and
//! the isolate thread carries it, so a log line lands under the run that wrote it.

use std::sync::Arc;
use std::time::Instant;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{ClaimEpoch, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::run_queue::RunQueue;
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use oxy_surface_core::decision_seam::DecisionModuleHost;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use super::airdynamic_record;
use super::detail::DetailSink;
use super::engine::{Ending, WALL_TIME_NOTHING};
use super::entities::EntityLister;
use super::hooks::Fault;
use super::inputs::{SeriesReaders, load};
use super::isolation::{ChildEnd, Isolation};
use super::payload::{DECISION_RUN_KIND, DecisionRunPayload};
use super::run::errors::internal;
use super::run::{Closing, run};
use super::store;

pub struct DecisionRunExecutor {
    pub db: DatabaseConnection,
    pub host: Arc<dyn DecisionModuleHost>,
    pub airhouse: Arc<dyn DetailSink>,
    pub entities: Arc<dyn EntityLister>,
    /// Where `projection` / `forecast` / `empirical` inputs read their series.
    pub series: SeriesReaders,
    /// The semantic-model and custom-app ports the run reads through.
    pub ports: oxy_surface_core::decision_ports::DecisionPorts,
    /// Where a run with `record_forecasts` queues its Airdynamic records (A8).
    pub run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    /// `Some`: each run in a child process of its own (`isolation`); `None`: in this one.
    isolation: Option<Isolation>,
    fault: Fault,
}

/// An executor still missing its run queue: [`NeedsRunQueue::with_run_queue`] finishes it,
/// so no executor is built without one (A8).
pub struct NeedsRunQueue {
    db: DatabaseConnection,
    host: Arc<dyn DecisionModuleHost>,
    airhouse: Arc<dyn DetailSink>,
    entities: Arc<dyn EntityLister>,
    ports: oxy_surface_core::decision_ports::DecisionPorts,
}

impl NeedsRunQueue {
    /// The queue a run with `record_forecasts` queues its Airdynamic records through.
    pub fn with_run_queue(
        self,
        run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    ) -> DecisionRunExecutor {
        let Self {
            db,
            host,
            airhouse,
            entities,
            ports,
        } = self;
        DecisionRunExecutor {
            series: load::semantic(db.clone(), ports.clone()),
            ports,
            db,
            host,
            airhouse,
            entities,
            run_queue,
            isolation: None,
            fault: Fault::default(),
        }
    }
}

impl DecisionRunExecutor {
    /// The executor's parts but its run queue, which [`NeedsRunQueue::with_run_queue`] adds.
    pub fn new(
        db: DatabaseConnection,
        host: Arc<dyn DecisionModuleHost>,
        airhouse: Arc<dyn DetailSink>,
        entities: Arc<dyn EntityLister>,
        ports: oxy_surface_core::decision_ports::DecisionPorts,
    ) -> NeedsRunQueue {
        NeedsRunQueue {
            db,
            host,
            airhouse,
            entities,
            ports,
        }
    }

    /// Run each decision run in a child process of its own, supervised as `isolation` says,
    /// so a run that outgrows its memory fails alone instead of taking this process down.
    pub fn isolated(mut self, isolation: Option<Isolation>) -> Self {
        self.isolation = isolation;
        self
    }

    /// What one run's task holds of the executor, for the attempt holding `claim`.
    pub(super) fn deps(&self, claim: ClaimEpoch) -> Deps {
        Deps {
            claim,
            db: self.db.clone(),
            host: self.host.clone(),
            sink: self.airhouse.clone(),
            entities: self.entities.clone(),
            series: self.series.clone(),
            ports: self.ports.clone(),
            run_queue: self.run_queue.clone(),
            fault: Fault {
                crashed: Default::default(),
                ..self.fault.clone()
            },
            memory_budget: None,
        }
    }

    /// Read platform inputs through `series` instead of the semantic layer (tests).
    pub fn with_series_readers(mut self, series: SeriesReaders) -> Self {
        self.series = series;
        self
    }

    /// Test-only fault hook (ruling R6): the run stops after `saves` saved batches and writes
    /// nothing, leaving its row `running`, as a worker that died there would.
    #[doc(hidden)]
    pub fn crash_after_saved_batches(mut self, saves: usize) -> Self {
        self.fault.crash_after_saves = Some(saves);
        self
    }

    /// Test-only: a run's stored per-entity levels may take `bytes`, not `MAX_LEVEL_BYTES`.
    #[doc(hidden)]
    pub fn with_max_level_bytes(mut self, bytes: usize) -> Self {
        self.fault.max_level_bytes = Some(bytes);
        self
    }
}

/// What one run's task holds of the executor.
#[derive(Clone)]
pub(super) struct Deps {
    /// This attempt's queue claim on its run (`TaskAssignment::claim_epoch`): every write it
    /// makes is fenced on it (DE-07).
    pub claim: ClaimEpoch,
    pub db: DatabaseConnection,
    pub host: Arc<dyn DecisionModuleHost>,
    pub sink: Arc<dyn DetailSink>,
    pub entities: Arc<dyn EntityLister>,
    pub series: SeriesReaders,
    pub ports: oxy_surface_core::decision_ports::DecisionPorts,
    pub run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    pub fault: Fault,
    /// The bytes this run may size its batches and DuckDB to: set in a run's own process
    /// (`isolation`), `None` in the worker's.
    pub memory_budget: Option<u64>,
}

impl Deps {
    /// This attempt at `run_id`, as the store fences its writes.
    pub fn claimant(&self, run_id: uuid::Uuid) -> store::Claimant {
        store::Claimant {
            run_id,
            claim: self.claim,
        }
    }
}

#[async_trait]
impl TaskExecutor for DecisionRunExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let TaskSpec::Custom { kind, payload } = &assignment.spec else {
            return Err(format!(
                "unexpected spec for DecisionRunExecutor: {:?}",
                assignment.spec
            ));
        };
        if kind != DECISION_RUN_KIND {
            return Err(format!("unknown decision kind: {kind}"));
        }
        let payload: DecisionRunPayload = serde_json::from_value(payload.clone())
            .map_err(|e| format!("bad decision run payload: {e}"))?;
        let (_event_tx, event_rx) = mpsc::channel(1);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let cancel = CancellationToken::new();
        let deps = self.deps(assignment.claim_epoch);
        let run_cancel = cancel.clone();
        match self.isolation.clone() {
            None => {
                tokio::spawn(async move {
                    let outcome = execute_run(deps, payload, run_cancel).await;
                    let _ = outcome_tx.send(outcome).await;
                });
            }
            Some(isolation) => {
                tokio::spawn(async move {
                    let outcome = execute_in_child(&deps, &isolation, payload, run_cancel).await;
                    let _ = outcome_tx.send(outcome).await;
                });
            }
        }
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// The run in a child process: its own outcome when it wrote one, else the supervisor
/// closes the run, saying why the child ended. The child's claim and checkpoints are its
/// own writes, so a run killed mid-way keeps its saved batches.
async fn execute_in_child(
    deps: &Deps,
    isolation: &Isolation,
    payload: DecisionRunPayload,
    cancel: CancellationToken,
) -> TaskOutcome {
    let run_id = payload.run_id;
    let who = deps.claimant(run_id);
    let input = match serde_json::to_value(&payload) {
        Ok(input) => input,
        Err(e) => {
            return close(deps, who, internal(run_id, "encoding the run", e)).await;
        }
    };
    let stop_asked = cancel.clone();
    let end = isolation.supervise((input, deps.claim), cancel).await;
    let closing = match end {
        Ok(ChildEnd::Outcome(outcome)) => return outcome,
        Ok(ChildEnd::OverMemory { limit, peak }) => {
            tracing::warn!(%run_id, limit, peak, "decision run: over its memory limit, killed");
            Closing::Failed(format!(
                "the run used more memory than one run may ({} MB; it reached {} MB) and was \
                 stopped. Narrow it: fewer entities, scenarios or steps, or fewer measures",
                limit / MB,
                peak / MB,
            ))
        }
        Ok(ChildEnd::KilledAfterCancel | ChildEnd::CancelledBeforeStart) => Closing::Cancelled,
        // Asked to stop before its run could hear it (still booting): stopped all the same.
        Ok(ChildEnd::NoOutcome { .. }) if stop_asked.is_cancelled() => Closing::Cancelled,
        Ok(ChildEnd::NoOutcome {
            signal: Some(libc::SIGKILL),
            ..
        }) => Closing::Failed(
            "the run's process was killed (SIGKILL), most likely because the machine ran out \
             of memory"
                .into(),
        ),
        Ok(ChildEnd::NoOutcome { code, signal }) => Closing::Failed(format!(
            "the run's process ended without an outcome ({})",
            match (code, signal) {
                (Some(code), _) => format!("exit code {code}"),
                (_, Some(signal)) => format!("signal {signal}"),
                _ => "no exit status".into(),
            }
        )),
        Err(e) => internal(run_id, "starting the run's process", e),
    };
    close(deps, who, closing).await
}

const MB: u64 = 1024 * 1024;

pub(super) async fn execute_run(
    deps: Deps,
    payload: DecisionRunPayload,
    cancel: CancellationToken,
) -> TaskOutcome {
    let run_id = payload.run_id;
    let who = deps.claimant(run_id);
    match store::mark_running(&deps.db, who).await {
        Ok(store::Claim::Claimed) => {}
        Ok(store::Claim::AlreadyClosed) => {
            tracing::info!(%run_id, "decision run is already closed; not re-running it");
            return TaskOutcome::Done {
                answer: "run was already closed by an earlier attempt".to_string(),
                metadata: None,
            };
        }
        Ok(store::Claim::Superseded) => return close(&deps, who, Closing::Superseded).await,
        Err(e) => {
            return close(&deps, who, internal(run_id, "claiming the run", e)).await;
        }
    }
    let span = tracing::info_span!(
        "decision_run",
        %run_id,
        workspace_id = %payload.workspace_id,
        decision = %payload.decision_name,
        mode = payload.mode.as_str(),
    );
    let closing = run(&deps, &payload, &cancel).instrument(span).await;
    close(&deps, who, closing).await
}

/// The terminal write, best-effort like simulation's, fenced on `who`'s claim (DE-07). If it
/// fails, the task ends `failed` (not retried) and the row stays `running` until a read or
/// the in-flight count finds its task ended and closes it `failed` (`reconcile`); nothing
/// re-claims it.
async fn close(deps: &Deps, who: store::Claimant, closing: Closing) -> TaskOutcome {
    let (db, run_id) = (&deps.db, who.run_id);
    if matches!(closing, Closing::Cancelled) && !stop_was_asked(db, run_id).await {
        tracing::warn!(
            %run_id,
            "decision run: its task was cancelled with no Stop asked (its queue claim was \
             lost); no terminal write, the re-claim runs it on"
        );
        return TaskOutcome::Cancelled;
    }
    let written = match closing {
        Closing::Done(outcome) => finish_done(deps, who, outcome).await,
        Closing::Partial(reason, outcome) => {
            let answer = format!("decision run ended partial: {reason}");
            store::finish_partial(db, who, reason, outcome)
                .await
                .map(|_| TaskOutcome::Done {
                    answer,
                    metadata: None,
                })
        }
        Closing::Cancelled => store::cancel_held(db, who)
            .await
            .map(|_| TaskOutcome::Cancelled),
        Closing::Failed(e) => store::fail_held(db, who, e.clone())
            .await
            .map(|_| TaskOutcome::Failed(e)),
        Closing::Crashed => {
            return TaskOutcome::Failed(
                "simulated crash: the run stopped with no terminal write".into(),
            );
        }
        Closing::Superseded => {
            tracing::warn!(
                %run_id,
                claim = who.claim,
                "decision run: a later claim holds the run; this attempt writes nothing more \
                 and the holder runs on"
            );
            return TaskOutcome::Cancelled;
        }
    };
    written.unwrap_or_else(|e| TaskOutcome::Failed(format!("closing decision run: {e}")))
}

/// The `done` write, then, once it committed, the run's Airdynamic records (A6: each in a
/// transaction of its own, never the terminal write's). The records' fate never changes the
/// run's: it is `done` either way.
async fn finish_done(
    deps: &Deps,
    who: store::Claimant,
    mut outcome: store::Outcome,
) -> Result<TaskOutcome, sea_orm::DbErr> {
    let n = outcome.candidates.len();
    let recording = outcome.recording.take();
    let written = store::finish_run(&deps.db, who, outcome).await?;
    if let (true, Some(recording)) = (written, recording) {
        let queue = deps.run_queue.as_ref();
        airdynamic_record::record(&deps.db, queue, who.run_id, recording).await;
    }
    Ok(TaskOutcome::Done {
        answer: format!("decision run finished with {n} candidates"),
        metadata: None,
    })
}

/// Whether a person asked this run to stop. The cancel route closes the row `cancelled`,
/// then raises its `agentic_runs` cancel flag ([`super::read::cancel`]). A task cancelled
/// with neither was cancelled by its heartbeat on a lost queue claim (reaped, or taken by a
/// re-claim): not a Stop, so the run gets no terminal write and is left to the re-claim, its
/// batches kept (DE-01). A read that fails counts as not asked: a wrong `cancelled` ends a
/// healthy run for good, while a missed Stop only lets the re-claim find the row closed.
async fn stop_was_asked(db: &DatabaseConnection, run_id: uuid::Uuid) -> bool {
    match store::get_run(db, run_id).await {
        Ok(Some(row)) if row.status == "cancelled" => return true,
        Ok(_) => {}
        Err(e) => tracing::warn!(%run_id, error = %e, "decision run: reading its row failed"),
    }
    let flag = agentic_runtime::crud::is_cancel_requested(db, &run_id.to_string()).await;
    flag.unwrap_or_else(|e| {
        tracing::warn!(%run_id, error = %e, "decision run: reading its cancel flag failed");
        false
    })
}

/// Map an [`Ending`] to its terminal write. `outcome` is what the engine left, when it left
/// one; R8's partial stores no candidates. `counted` is the batches the hooks saw finish.
pub(super) fn closing(ending: Ending, outcome: Option<store::Outcome>, counted: i32) -> Closing {
    let counted_only = || store::Outcome {
        batches_done: counted,
        ..Default::default()
    };
    match ending {
        Ending::Done => Closing::Done(outcome.unwrap_or_else(counted_only)),
        Ending::Partial(reason) if reason == WALL_TIME_NOTHING => {
            let batches_done = outcome.map_or(counted, |o| o.batches_done);
            Closing::Partial(
                reason,
                store::Outcome {
                    batches_done,
                    ..Default::default()
                },
            )
        }
        Ending::Partial(reason) => Closing::Partial(reason, outcome.unwrap_or_else(counted_only)),
        Ending::Cancelled => Closing::Cancelled,
        Ending::Failed(e) => Closing::Failed(e),
        Ending::Crashed => Closing::Crashed,
    }
}

/// The deadline for a run that started at `started_at` (its first claim, ruling R16).
pub(super) fn deadline(started_at: chrono::DateTime<chrono::Utc>, wall_secs: u64) -> Instant {
    let end = started_at + chrono::Duration::seconds(wall_secs.min(i64::MAX as u64) as i64);
    let left = (end - chrono::Utc::now()).to_std().unwrap_or_default();
    Instant::now() + left
}
