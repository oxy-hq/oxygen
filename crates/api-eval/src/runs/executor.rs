//! `EvalRunExecutor`: runs one queued `eval_run` task on the worker fleet.
//!
//! It builds the workspace's context over the promoted revision
//! (`workspace_runtime::build_eval_workspace_ctx`: the health eval's promoted
//! revision and compiled semantic scan, no working copy, plus the node's
//! pre-aggregation cache, so a query is answered from a rollup as a served chat
//! is), stamps the caller's identity on it, reads each test file from the compile boundary and runs the same engine
//! `oxy test` runs. The outcome's answer is the results document's text
//! ([`crate::reporters::results_json`]), which the coordinator stores on the
//! run row (`agentic_runs.answer`) for `GET …/evals/runs/{id}`.

use std::sync::Arc;

use crate::ports::{EvalCaller, EvalContext, EvalContexts};
use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use futures::FutureExt;
use oxy_config::artifacts::{ArtifactError, EvalTest};
use oxy_config::test_config::TestFileConfig;
use oxy_exec_types::exec_types::Event;
use oxy_shared::errors::OxyError;
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use sea_orm::DatabaseConnection;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::request::EvalRunPayload;
use crate::builders::types::{EvalInput, EvalResult, RegradeSource};
use crate::builders::{EvalLauncher, EventHandler};

/// The `kind` of the queued task. Persisted in `agentic_task_queue`: never
/// rename it.
pub const EVAL_RUN_KIND: &str = "eval_run";

/// The run row's `source_type`, which `GET …/evals/runs/{id}` filters on.
pub const EVAL_RUN_SOURCE: &str = "eval_run";

#[derive(Clone)]
pub struct EvalRunExecutor {
    pub db: DatabaseConnection,
    /// What the eval's context is built through (domain S3-3; `oxy-server`'s
    /// adapter over the workspace runtime).
    pub contexts: std::sync::Arc<dyn EvalContexts>,
    /// The draining node's Layer-1 pre-aggregation cache (`TaskDeps::preagg`).
    /// The default (no cache) compiles every query to warehouse SQL.
    pub preagg: PreaggCacheCtx,
    /// What the eval's agents run on: the analytics driver port (depth
    /// agentic-4, B2).
    pub analytics: crate::builders::Analytics,
}

#[async_trait]
impl TaskExecutor for EvalRunExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let TaskSpec::Custom { kind, payload } = &assignment.spec else {
            return Err(format!(
                "unexpected spec for EvalRunExecutor: {:?}",
                assignment.spec
            ));
        };
        if kind != EVAL_RUN_KIND {
            return Err(format!("unknown eval kind: {kind}"));
        }
        let payload: EvalRunPayload = serde_json::from_value(payload.clone())
            .map_err(|e| format!("bad eval_run payload: {e}"))?;

        let (_event_tx, event_rx) = mpsc::channel(4);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let cancel = CancellationToken::new();
        let exec = self.clone();
        let watch = cancel.clone();
        tokio::spawn(async move {
            let outcome = tokio::select! {
                outcome = guarded(exec, payload) => outcome,
                () = watch.cancelled() => TaskOutcome::Cancelled,
            };
            let _ = outcome_tx.send(outcome).await;
        });
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// A terminal outcome whatever happens: a panic inside the engine would
/// otherwise drop the sender with nothing sent and leave the run `running`.
async fn guarded(exec: EvalRunExecutor, payload: EvalRunPayload) -> TaskOutcome {
    let workspace_id = payload.workspace_id;
    match std::panic::AssertUnwindSafe(run_queued(&exec, payload))
        .catch_unwind()
        .await
    {
        Ok(Ok(answer)) => TaskOutcome::Done {
            answer,
            metadata: None,
        },
        Ok(Err(e)) => TaskOutcome::Failed(e),
        Err(panic) => {
            let msg = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            tracing::error!(target: "eval_run", %workspace_id, panic = %msg, "eval run panicked");
            TaskOutcome::Failed(format!("eval run panicked: {msg}"))
        }
    }
}

/// Run every test file of the payload, in order, and render the results
/// document `oxy test` wrote for the same files.
async fn run_queued(exec: &EvalRunExecutor, payload: EvalRunPayload) -> Result<String, String> {
    let ctx = project_for(exec, &payload).await?;
    let mut all = Vec::new();
    for file in &payload.test_files {
        all.extend(
            run_one_file(exec, &ctx, &payload, file)
                .await
                .map_err(|e| e.to_string())?,
        );
    }
    crate::reporters::results_json(&all).map_err(|e| e.to_string())
}

/// The workspace's context over the promoted revision, as the caller, with the
/// rollups a served chat would read.
async fn project_for(
    exec: &EvalRunExecutor,
    payload: &EvalRunPayload,
) -> Result<Arc<dyn EvalContext>, String> {
    // `airhouse_managed` mints the caller's role from the identity stamped here.
    exec.contexts
        .for_run(
            &exec.db,
            payload.workspace_id,
            &exec.preagg,
            EvalCaller {
                user_id: payload.user_id,
                role: payload.role.clone(),
            },
        )
        .await
}

/// What `?` did before `ArtifactError::Config` carried a `ConfigError`
/// (domain V3-d3): a config-layer fault is the `OxyError` it was, through the
/// kind-code seam, and an unavailable source is a runtime error.
fn artifact_error(e: ArtifactError) -> OxyError {
    match e {
        ArtifactError::Config(c) => OxyError::from_kind(c.kind(), c.to_string()),
        other => OxyError::RuntimeError(other.to_string()),
    }
}

async fn run_one_file(
    exec: &EvalRunExecutor,
    ctx: &Arc<dyn EvalContext>,
    payload: &EvalRunPayload,
    file: &str,
) -> Result<Vec<EvalResult>, OxyError> {
    let entry = match ctx.source().eval_test(file).await.map_err(artifact_error)? {
        EvalTest::Found(entry) => entry,
        EvalTest::Missing => {
            return Err(OxyError::ConfigurationError(format!(
                "{file} is not in the promoted revision"
            )));
        }
        EvalTest::NotCompiled => {
            return Err(OxyError::ConfigurationError(format!(
                "the promoted revision was compiled before test files were; recompile it, then run {file} again"
            )));
        }
    };
    let test = TestFileConfig::from_definition(&entry.file_path, entry.definition)
        .map_err(OxyError::ConfigurationError)?;
    let input = EvalInput {
        index: payload.case_index,
        target_ref: entry.file_path.clone(),
        tag: payload.tag.clone(),
        regrade_from: payload.regrade.clone().map(RegradeSource::Text),
        test: Some(test),
    };
    let mut results: Vec<EvalResult> = EvalLauncher::new(exec.analytics.clone())
        .with_project(ctx.clone())?
        .launch(input, Quiet)
        .await?
        .into_iter()
        .collect::<Result<_, _>>()?;
    // The file name, not the path: what `oxy test` stamped.
    let name = entry
        .file_path
        .rsplit('/')
        .next()
        .unwrap_or(&entry.file_path)
        .to_string();
    for result in &mut results {
        result.test_name = Some(name.clone());
    }
    Ok(results)
}

/// The engine's progress events have no terminal here to draw on.
struct Quiet;

#[async_trait]
impl EventHandler for Quiet {
    async fn handle_event(&mut self, event: Event) -> Result<(), OxyError> {
        tracing::trace!(target: "eval_run", ?event, "eval event");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assignment(spec: TaskSpec) -> TaskAssignment {
        TaskAssignment {
            task_id: "t".into(),
            parent_task_id: None,
            run_id: "r".into(),
            spec,
            policy: None,
            claim_epoch: agentic_core::NO_CLAIM,
        }
    }

    fn executor() -> EvalRunExecutor {
        EvalRunExecutor {
            db: DatabaseConnection::default(),
            contexts: crate::eval_contexts::EvalContextsAdapter::port(
                oxy_workspace_runtime::runtime_host::RuntimeHost::new(
                    oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                        compile: oxy_compile_runtime::reconcile::enqueue::compile_host(
                            std::sync::Arc::new(
                                agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
                            ),
                        ),
                        dispatcher: crate::no_compiles::factory(),
                        monitoring: crate::no_monitoring::adapters(),
                        revisions: oxy_compile_runtime::compiled_revisions(),
                        pool_ceiling: oxy_surface_core::config::BootConfig::current()
                            .airhouse_pool
                            .ceiling(),
                        workspace_opener: crate::workspace_ports::workspace_opener(),
                        local_duckdb: crate::workspace_ports::local_duckdb(),
                        feature_flags: crate::workspace_ports::feature_flags(),
                        metric_usage: crate::workspace_ports::metric_usage(),
                    },
                ),
            ),
            preagg: PreaggCacheCtx::default(),
            analytics: agentic_pipeline::drivers::PipelineDrivers::detached().analytics,
        }
    }

    async fn refusal(spec: TaskSpec) -> String {
        match executor().execute(assignment(spec)).await {
            Ok(_) => panic!("expected a refusal"),
            Err(e) => e,
        }
    }

    #[tokio::test]
    async fn refuses_another_kind_a_bad_payload_and_a_non_custom_spec() {
        let wrong = refusal(TaskSpec::Custom {
            kind: "health_eval_workspace".into(),
            payload: serde_json::json!({}),
        })
        .await;
        assert!(wrong.contains("health_eval_workspace"), "{wrong}");

        let bad = refusal(TaskSpec::Custom {
            kind: EVAL_RUN_KIND.into(),
            payload: serde_json::json!({ "test_files": [] }),
        })
        .await;
        assert!(bad.contains("payload"), "{bad}");

        let other = refusal(TaskSpec::Agent {
            agent_id: "a".into(),
            question: "q".into(),
            extra: None,
        })
        .await;
        assert!(other.contains("unexpected spec"), "{other}");
    }

    /// The kind string is persisted on queue rows. `oxy-server` registers the
    /// executor under it (`drivers::driver_tasks`).
    #[test]
    fn the_task_kind_is_pinned() {
        assert_eq!(EVAL_RUN_KIND, "eval_run");
    }
}
