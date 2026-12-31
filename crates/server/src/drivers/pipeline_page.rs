//! The `pipeline_page` executor (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §5.2, phase 2c): one page of an app pipeline, its steps run by
//! `agentic_airway::pages::run` behind this root's three ports.
//!
//! | Port | Here |
//! | --- | --- |
//! | source | [`FunctionSource`]: the app's source function under the `pipeline` trigger (`oxy_api_custom_apps_functions::pipeline_source`) |
//! | loader | `agentic_airway::pages::loader::AirhouseLoader` into the app's schema, minted as the app's pipeline loader ([`LoaderDsn`]) |
//! | run record | [`RunStore`]: `agentic_runtime::pipeline_run_store` and the kernel task queue |
//!
//! **What the task reports.** A page never puts the source's output in its
//! outcome or its events: those are kept in Oxy's Postgres, and a page is org
//! data (§10). `Done` carries the page's ending code; a failure carries its
//! code and a message the run record also keeps (300 characters). A failure
//! the policy retries starts with `PIPELINE_RETRY_MARKER`.
//!
//! **A failed attempt** ([`PageRun::settle`]), from any step:
//!
//! - it is kept on the run as its latest page error (code, line, resource,
//!   attempt, when), so the status route shows why a live run is not moving;
//! - a failure that is not retried ends the run with its code;
//! - a retryable failure leaves the run live for the queue's retry (the page
//!   policy, `agentic_core::pipeline_task::page_retry_policy`, honoured because
//!   `agentic_pipeline::recovery` lists `pipeline_page`), unless it is the
//!   last attempt. The page asks its own queue row, with the queue's own rule
//!   (`RetryState::next_delay`), and on the last attempt ends the run
//!   `failed` with the page's code instead of leaving it to the stall
//!   sweeper.
//! - an attempt a Stop cut short reports `Cancelled` instead
//!   ([`AfterAttempt::Stopped`]): no page error, no run end, no retry; so
//!   does one whose claim was lost or superseded. A token fired by the
//!   execution limit leaves the row claimed under the attempt: that page
//!   settles.
//!
//! Registered by the root, because it runs the source through the same
//! function hosts as `app_function`, which a seam cannot carry.

use std::sync::Arc;

use agentic_airway::pages::loader::AirhouseLoader;
use agentic_airway::pages::run::{
    Commit, PageDeps, PageEnd, PageFailure, PageJob, PageSource, Pulled, RunEnding, RunRecord,
    RunView, run_page,
};
use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::pipeline_manifest::PageLimits;
use agentic_core::pipeline_task::{PIPELINE_PAGE_KIND, PIPELINE_RETRY_MARKER, PipelinePageTask};
use agentic_core::task_executor::TaskExecutor;
use agentic_core::task_queue::TaskQueue;
use agentic_runtime::pipeline_run_store::{self as store, PageCommit, PageError, Position, RunEnd};
use async_trait::async_trait;
use oxy_airconductor::crud::{RetryState, claimed_retry_state};
use oxy_api_custom_apps_functions::custom_apps_functions::run_hosts::Hosts;
use oxy_api_custom_apps_functions::pipeline_source::{
    ResolveError, ResolvedPipeline, SourceFunction, pull_page, resolve_pipeline,
};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// The `pipeline_page` executor.
pub(crate) struct PipelinePageExecutor {
    pub(crate) db: DatabaseConnection,
    pub(crate) hosts: Hosts,
    pub(crate) queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
}

/// The page task's payload, or why it cannot be run.
pub(crate) fn read_page(spec: &TaskSpec) -> Result<PipelinePageTask, String> {
    match spec {
        TaskSpec::Custom { kind, payload } if kind == PIPELINE_PAGE_KIND => {
            serde_json::from_value(payload.clone())
                .map_err(|e| format!("{PIPELINE_PAGE_KIND}: the payload does not parse: {e}"))
        }
        TaskSpec::Custom { kind, .. } => {
            Err(format!("{PIPELINE_PAGE_KIND}: the task is a `{kind}` task"))
        }
        _ => Err(format!(
            "{PIPELINE_PAGE_KIND}: the task is not a custom task"
        )),
    }
}

#[async_trait]
impl TaskExecutor for PipelinePageExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let task = read_page(&assignment.spec)?;
        let (event_tx, event_rx) = mpsc::channel(4);
        let (outcome_tx, outcome_rx) = mpsc::channel(2);
        let cancel = CancellationToken::new();
        let job = PageRun {
            db: self.db.clone(),
            hosts: self.hosts.clone(),
            queue: self.queue.clone(),
            task,
            task_id: assignment.task_id.parse().ok(),
            claim_epoch: (assignment.claim_epoch != NO_CLAIM).then_some(assignment.claim_epoch),
            cancel: cancel.clone(),
        };
        let span = tracing::info_span!(
            "pipeline_page",
            otel.name = "pipeline page",
            app_id = %job.task.app_id,
            pipeline = %job.task.pipeline,
            resource = %job.task.resource,
            page_seq = job.task.page_seq,
        );
        tokio::spawn(tracing::Instrument::instrument(
            async move {
                let outcome = job.run().await;
                let _ = event_tx
                    .send((
                        "pipeline_page_finished".to_string(),
                        outcome_event(&outcome),
                    ))
                    .await;
                let _ = outcome_tx.send(outcome).await;
            },
            span,
        ));
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// The event a page leaves on its run: how it ended, no data.
fn outcome_event(outcome: &TaskOutcome) -> serde_json::Value {
    match outcome {
        TaskOutcome::Done { answer, .. } => serde_json::json!({ "status": "done", "end": answer }),
        TaskOutcome::Failed(why) => serde_json::json!({ "status": "failed", "error": why }),
        _ => serde_json::json!({ "status": "other" }),
    }
}

/// One page on its spawned task.
struct PageRun {
    db: DatabaseConnection,
    hosts: Hosts,
    queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
    task: PipelinePageTask,
    task_id: Option<Uuid>,
    /// The claim this attempt runs under; `None` for an unfenced claim.
    claim_epoch: Option<i64>,
    cancel: CancellationToken,
}

impl PageRun {
    async fn run(self) -> TaskOutcome {
        let end = self.attempt().await;
        let stopped = self.cancel.is_cancelled() && self.lost_its_row().await;
        match after_attempt(&end, stopped) {
            AfterAttempt::Stopped => return TaskOutcome::Cancelled,
            AfterAttempt::Settle(failure) => self.settle(failure).await,
            AfterAttempt::Report => {}
        }
        outcome(end)
    }

    /// One attempt at the page, every failure returned as `PageEnd::Failed`.
    async fn attempt(&self) -> PageEnd {
        let t = &self.task;
        let resolved = match resolve_pipeline(&self.db, t.app_id, &t.env, &t.pipeline).await {
            Ok(r) => r,
            // The build no longer runs this pipeline: the run cannot go on.
            Err(ResolveError::Gone(why)) => {
                return PageEnd::Failed(PageFailure::refuse("pipeline_not_in_build", why));
            }
            Err(ResolveError::Transient(why)) => {
                return PageEnd::Failed(PageFailure::retry("pipeline_lookup", why));
            }
        };
        let loader = match loader_for(&resolved).await {
            Ok(l) => l,
            Err(failure) => return PageEnd::Failed(failure),
        };
        let source = FunctionSource {
            db: self.db.clone(),
            hosts: self.hosts.clone(),
            app_id: t.app_id,
            environment: resolved.environment.clone(),
            function: resolved.source_function.clone(),
            limits: resolved.spec.limits(),
            timeout: resolved.source_timeout,
            cancel: self.cancel.clone(),
        };
        let runs = RunStore {
            db: self.db.clone(),
            queue: self.queue.clone(),
            workspace_id: resolved.workspace_id,
            source_function: resolved.source_function.clone(),
            task_id: self.task_id,
        };
        let deps = PageDeps {
            db: &self.db,
            source: &source,
            loader: &loader,
            runs: &runs,
        };
        let job = PageJob {
            workspace_id: resolved.workspace_id,
            task: t,
            spec: &resolved.spec,
        };
        run_page(&deps, &job).await
    }

    /// A failed attempt's mark on its run (module docs): its latest page
    /// error, and its end when nothing will retry the page. `run_page` has
    /// already ended the run for a failure it does not retry; ending it again
    /// is a no-op, since a run ends once.
    async fn settle(&self, failure: &PageFailure) {
        let state = self.retry_state().await;
        let error = PageError {
            code: failure.code,
            text: &failure.message,
            resource: &self.task.resource,
            attempt: state.as_ref().map(RetryState::attempts),
        };
        let run_id = self.task.run_id;
        if let Err(e) = store::record_page_error(&self.db, run_id, &error).await {
            tracing::warn!(target: "pipelines", %run_id, error = %e,
                "could not keep the page's error on its run");
        }
        let last = state.as_ref().is_some_and(|s| is_last_attempt(s, failure));
        if let Some(end) = run_end_for(failure, last) {
            let _ = store::end_run(&self.db, run_id, end).await;
        }
    }

    /// Whether the fired token cut the attempt off from its row: a Stop
    /// (the row goes `cancelled`), a newer claim of the page, or a lost claim
    /// (the row is claimed under another epoch, or queued again). Only the
    /// worker's execution limit fires the token and leaves the row claimed
    /// under this attempt's own epoch: that page settles like any failure,
    /// and the worker reports it as a timeout that still carries the retry
    /// marker. A Stop marks the row just after the token, so the row is read
    /// a few times before the attempt counts as still holding it.
    async fn lost_its_row(&self) -> bool {
        let Some(task_id) = self.task_id.map(|t| t.to_string()) else {
            return false;
        };
        for _ in 0..STOP_READS {
            match claimed_retry_state(&self.db, &task_id, self.claim_epoch).await {
                Ok(Some(_)) => tokio::time::sleep(STOP_READ_EVERY).await,
                Ok(None) => return true,
                Err(e) => {
                    tracing::warn!(target: "pipelines", %task_id, error = %e,
                        "could not read whether the page still holds its row");
                    return true;
                }
            }
        }
        false
    }

    /// This attempt's queue row, as the queue reads it to decide a retry.
    /// `None` when it cannot be read: the run then stays live, and the stall
    /// sweeper ends it if no retry comes.
    async fn retry_state(&self) -> Option<RetryState> {
        let task_id = self.task_id?.to_string();
        match claimed_retry_state(&self.db, &task_id, self.claim_epoch).await {
            Ok(state) => state,
            Err(e) => {
                tracing::warn!(target: "pipelines", %task_id, error = %e,
                    "could not read the page's retry state");
                None
            }
        }
    }
}

/// How many times, and how often, a page whose token fired reads its row
/// for a Stop: up to a second, well inside the worker's 30 s stop grace.
const STOP_READS: u32 = 10;
const STOP_READ_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

/// What a page does once its attempt returned.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AfterAttempt<'a> {
    /// Report the ending as it is.
    Report,
    /// A failure: mark the run ([`PageRun::settle`]), then report it.
    Settle(&'a PageFailure),
    /// A Stop, or the loss of the claim, reached the attempt (its token fired
    /// and the row is no longer claimed under this attempt; a token fired by
    /// the execution limit leaves it claimed, and is not this): report
    /// `Cancelled`, and leave the run as a Stop always has (live, for the
    /// stall sweeper). A stale execution writes nothing on the run. A Stop cuts the source
    /// or the load short, so its failure is the Stop's, not the page's: it is
    /// not kept as the run's page error, and it never ends the run `failed`.
    /// Reported as a failure, it would carry the retry marker, and the queue
    /// could retry a page someone stopped.
    Stopped,
}

/// See [`AfterAttempt`]. A page that committed before the Stop reports its
/// commit: the work is done.
pub(crate) fn after_attempt(end: &PageEnd, stopped: bool) -> AfterAttempt<'_> {
    match end {
        PageEnd::Failed(_) if stopped => AfterAttempt::Stopped,
        PageEnd::Failed(failure) => AfterAttempt::Settle(failure),
        _ => AfterAttempt::Report,
    }
}

/// Whether the queue gives up on the page after `failure`: it asks the row's
/// policy what the queue will ask of the outcome's text.
pub(crate) fn is_last_attempt(state: &RetryState, failure: &PageFailure) -> bool {
    state.next_delay(&failure_text(failure)).is_none()
}

/// How a failed attempt ends the run: with the page's code when it is not
/// retried or was the last attempt, else `None`, so the run stays live for
/// the retry.
pub(crate) fn run_end_for(failure: &PageFailure, last_attempt: bool) -> Option<RunEnd> {
    (!failure.retryable || last_attempt).then(|| RunEnd::failed(failure.code, &failure.message))
}

/// The task's outcome for a page's ending (module docs).
pub(crate) fn outcome(end: PageEnd) -> TaskOutcome {
    let done = |code: &str| TaskOutcome::Done {
        answer: code.to_string(),
        metadata: None,
    };
    match end {
        PageEnd::Committed { has_more: true, .. } => done("committed"),
        PageEnd::Committed {
            has_more: false, ..
        } => done("resource_done"),
        PageEnd::RunSucceeded { .. } => done("run_succeeded"),
        PageEnd::AlreadyPassed => done("already_passed"),
        PageEnd::Superseded { code } => done(&format!("superseded:{code}")),
        PageEnd::Failed(failure) => failed(failure),
    }
}

fn failed(failure: PageFailure) -> TaskOutcome {
    TaskOutcome::Failed(failure_text(&failure))
}

/// A failure as the task reports it, and as the queue's retry rule reads it.
fn failure_text(failure: &PageFailure) -> String {
    let PageFailure {
        code,
        message,
        retryable,
    } = failure;
    if *retryable {
        format!("{PIPELINE_RETRY_MARKER} {code}: {message}")
    } else {
        format!("{code}: {message}")
    }
}

/// The schema an app's pipeline pages land in: the app's own
/// (`app_<writer>`) in production, its sibling (`app_<writer>__<label>`)
/// elsewhere, as `ctx.airhouse` writes there.
pub(crate) fn dataset_for(app_slug: &str, environment: &AppEnvironment) -> Result<String, String> {
    let schema = oxy_custom_apps::app_migrations::airhouse_rules::airhouse_schema_for(app_slug)
        .map_err(|e| e.to_string())?;
    match environment.schema_label() {
        None => Ok(schema),
        Some(label) => airhouse::app_schema::environment_schema(&schema, &label).ok_or_else(|| {
            format!(
                "the {} environment names no sibling of {schema}",
                environment.name()
            )
        }),
    }
}

async fn loader_for(resolved: &ResolvedPipeline) -> Result<AirhouseLoader, PageFailure> {
    use agentic_airway::CredentialProvider as _;
    let dataset = dataset_for(&resolved.app_slug, &resolved.environment)
        .map_err(|e| PageFailure::refuse("no_dataset", e))?;
    let provider = Arc::new(LoaderDsn {
        workspace_id: resolved.workspace_id,
        app_slug: resolved.app_slug.clone(),
        schema: dataset.clone(),
    });
    let dsn = provider
        .connection_string()
        .await
        .map_err(|e| PageFailure::retry("loader_credential", e))?;
    Ok(AirhouseLoader::new(&dsn, &dataset, provider))
}

/// The app's pipeline loader credential, minted on every (re)connect
/// (`AirhouseTokenBroker::mint_for_app_loader`): a Writer confined to the
/// dataset and its `_raw` sibling.
pub(crate) struct LoaderDsn {
    pub(crate) workspace_id: Uuid,
    pub(crate) app_slug: String,
    pub(crate) schema: String,
}

#[async_trait]
impl agentic_airway::CredentialProvider for LoaderDsn {
    async fn connection_string(&self) -> Result<String, String> {
        let endpoint = airhouse::wire_endpoint()
            .ok_or("pipeline loader: AIRHOUSE_WIRE_HOST is not configured")?;
        let broker = airhouse::token_broker()
            .ok_or("pipeline loader: the Airhouse token broker is not initialised")?;
        let cred = broker
            .mint_for_app_loader(
                self.workspace_id,
                &self.app_slug,
                &self.schema,
                airhouse::DEFAULT_INTERNAL_TTL,
            )
            .await
            .map_err(|e| format!("pipeline loader: mint failed: {e}"))?;
        if cred.write_schemas.is_none() {
            tracing::warn!(
                workspace_id = %self.workspace_id,
                app = %self.app_slug,
                schema = %self.schema,
                "Airhouse returned an unscoped Writer for this app's pipeline loader (it predates \
                 write_schemas)"
            );
        }
        Ok(oxy_workspace_runtime::connector::pg_wire_dsn(
            &cred.username,
            &cred.password,
            &endpoint.host,
            endpoint.port,
            &cred.tenant,
        ))
    }
}

/// The source port over the app's source function.
struct FunctionSource {
    db: DatabaseConnection,
    hosts: Hosts,
    app_id: Uuid,
    environment: AppEnvironment,
    function: String,
    /// The limits the page runs under, sent to the source (§5.1).
    limits: PageLimits,
    /// The source run's timeout, sent to the source (§5.1).
    timeout: std::time::Duration,
    cancel: CancellationToken,
}

#[async_trait]
impl PageSource for FunctionSource {
    async fn pull(
        &self,
        resource: &str,
        cursor: Option<&serde_json::Value>,
    ) -> Result<Pulled, PageFailure> {
        let source = SourceFunction {
            app_id: self.app_id,
            environment: &self.environment,
            function: &self.function,
            limits: self.limits,
            timeout: self.timeout,
        };
        let page = pull_page(
            (&self.db, self.hosts.clone()),
            source,
            (resource, cursor),
            self.cancel.clone(),
        )
        .await
        .map_err(|f| {
            if f.retryable {
                PageFailure::retry(f.code, f.message)
            } else {
                PageFailure::refuse(f.code, f.message)
            }
        })?;
        Ok(Pulled {
            records: page.records,
            cursor: page.cursor,
            has_more: page.has_more,
        })
    }
}

/// The run-record port over `agentic_runtime::pipeline_run_store`.
struct RunStore {
    db: DatabaseConnection,
    queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
    workspace_id: Uuid,
    source_function: String,
    task_id: Option<Uuid>,
}

#[async_trait]
impl RunRecord for RunStore {
    async fn read(&self, run_id: Uuid) -> Result<Option<RunView>, String> {
        let row = store::read_run(&self.db, run_id)
            .await
            .map_err(|e| e.to_string())?;
        Ok(row.map(|r| RunView {
            live: r.is_live(),
            run_seq: r.run_seq,
            epochs_at_start: r.epochs_at_start,
            current_resource: r.current_resource,
            current_page_seq: r.current_page_seq,
            pages_done: r.pages_done,
            age_secs: r.age_secs,
        }))
    }

    async fn commit_in(
        &self,
        txn: &DatabaseTransaction,
        commit: Commit<'_>,
    ) -> Result<bool, String> {
        let page = PageCommit {
            run_id: commit.run_id,
            resource: commit.resource,
            chunk: 0,
            page_seq: commit.page_seq,
            load_id: commit.load_id,
            task_id: self.task_id,
            rows: commit.rows,
            position: Position {
                resource: commit.current_resource,
                chunk: None,
                page_seq: commit.current_page_seq,
            },
            next: commit.next.as_ref(),
            workspace_id: self.workspace_id,
            source_function: &self.source_function,
        };
        store::commit_page_in(txn, self.queue.as_ref(), page)
            .await
            .map_err(|e| e.to_string())
    }

    async fn end(&self, run_id: Uuid, ending: RunEnding) -> Result<(), String> {
        let end = match &ending {
            RunEnding::Succeeded => RunEnd::succeeded(),
            RunEnding::Failed { code, text } => RunEnd::failed(code, text),
            RunEnding::Superseded { code, text } => RunEnd::superseded(code, text),
        };
        store::end_run(&self.db, run_id, end)
            .await
            .map(drop)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[path = "pipeline_page_tests.rs"]
mod tests;
