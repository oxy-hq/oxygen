use std::sync::Arc;

use minijinja::Value;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use tokio::sync::mpsc::Sender;
use tracing::Instrument;

use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::WorkingCopy;
use oxy_config::constants::EVAL_SOURCE_ROOT;
use oxy_config::workspace_source::{WorkingCopySource, WorkspaceSecretWrites};
use oxy_exec_types::{
    exec_runtime::{
        renderer::Renderer,
        writer::{BufWriter, EventHandler},
    },
    exec_types::{Event, EventKind, ProgressType, Source},
};
use oxy_shared::errors::OxyError;
use types::{EvalInput, EvalResult};

mod answer_judge;
mod correctness_solver;
mod eval;
mod execution_grade;
mod execution_metric;
mod execution_solver;
mod expectations;
mod generator;
mod memory_merge;
mod observed;
mod reflect_phase;
mod regrade;
mod run_timing;
mod solver;
mod target_agentic;
pub mod types;

/// The slice of execution state the eval harness actually needs: the workspace
/// (to resolve files and build the agentic judge context), a minijinja renderer
/// (the correctness-prompt template), an event writer (progress /
/// Test-Dashboard SSE / per-run token usage), and a source for event nesting.
///
/// This took the eval harness off the pre-agentic tool-execution hub (since
/// retired). Eval runs both the target agent and the judge on the agentic
/// pipeline (`run_agentic_streaming` / `prepare_one_shot`), so it never needed
/// the old hub's filters / connections / identity / sandbox fields — just the
/// four fields above.
#[derive(Clone)]
pub(super) struct EvalRun {
    /// The workspace, through the working-copy port (depth G5b): the shared
    /// context's when the caller built one, else the `oxy test` working copy.
    pub workspace: Arc<dyn WorkingCopySource>,
    /// Its secret write port, so a context built per use from `workspace`
    /// writes where the shared one would.
    secret_writes: Arc<dyn WorkspaceSecretWrites>,
    /// The project context every agent run and judge in this eval shares,
    /// when the caller built one: the server's, from
    /// `workspace_runtime::build_eval_workspace_ctx` (compiled revision, the
    /// caller's identity). `None` builds one per use from `workspace`, as
    /// `oxy test` always has.
    project: Option<Arc<OxyProjectContext>>,
    /// The host ports a context built from `workspace` carries.
    host: oxy_workspace_runtime::runtime_host::RuntimeHost,
    /// What runs the eval's agents and merges its notes: the analytics driver
    /// port (depth agentic-4, B2), handed to [`EvalLauncher::new`].
    analytics: Analytics,
    pub source: Source,
    pub renderer: Renderer,
    writer: Sender<Event>,
}

impl EvalRun {
    pub fn with_child_source(&self, source_id: String, kind: String) -> Self {
        Self {
            workspace: self.workspace.clone(),
            secret_writes: self.secret_writes.clone(),
            project: self.project.clone(),
            host: self.host.clone(),
            analytics: self.analytics.clone(),
            source: Source {
                parent_id: Some(self.source.id.clone()),
                id: source_id,
                kind,
            },
            renderer: self.renderer.clone(),
            writer: self.writer.clone(),
        }
    }

    /// The context a run or judge uses: the shared one, or a fresh one over
    /// the workspace.
    pub fn project_ctx(&self) -> Arc<OxyProjectContext> {
        match &self.project {
            Some(ctx) => ctx.clone(),
            None => Arc::new(OxyProjectContext::from_parts(
                self.workspace.clone(),
                self.secret_writes.clone(),
                &self.host,
            )),
        }
    }

    /// The analytics driver port the eval's agents run on.
    pub fn analytics(&self) -> &Analytics {
        &self.analytics
    }

    /// Whether a target ref may be checked against a working copy on this
    /// node: only when the eval reads one (`oxy test`). A shared context reads
    /// the compiled revision, and a fleet node holds no files.
    pub fn reads_working_copy(&self) -> bool {
        self.project.is_none()
    }

    pub async fn write_kind(&self, event: EventKind) -> Result<(), OxyError> {
        self.writer
            .send(Event {
                source: self.source.clone(),
                kind: event,
            })
            .await
            .map_err(|err| OxyError::RuntimeError(format!("Failed to send event:\n{err}")))
    }

    pub async fn write_progress(&self, progress: ProgressType) -> Result<(), OxyError> {
        self.write_kind(EventKind::Progress { progress }).await
    }
}

/// The analytics driver port an eval runs its agents on.
pub type Analytics = std::sync::Arc<dyn agentic_runtime::drivers::AnalyticsRuns>;

pub struct EvalLauncher {
    eval_run: Option<EvalRun>,
    analytics: Analytics,
    buf_writer: BufWriter,
}

impl EvalLauncher {
    /// A launcher whose eval runs its agents on `analytics`.
    pub fn new(analytics: Analytics) -> Self {
        Self {
            eval_run: None,
            analytics,
            buf_writer: BufWriter::new(),
        }
    }

    pub async fn with_workspace(
        mut self,
        workspace: WorkspaceManager<WorkingCopy>,
        host: oxy_workspace_runtime::runtime_host::RuntimeHost,
    ) -> Result<Self, OxyError> {
        // `oxy test` on a working copy: the host is `oxy-server`'s, handed
        // down through `oxy_api_eval::run` (depth E3).
        self.eval_run = Some(EvalRun {
            workspace: Arc::new(workspace.clone()),
            secret_writes: Arc::new(workspace),
            project: None,
            host,
            analytics: self.analytics.clone(),
            source: Source {
                parent_id: None,
                id: "eval".to_string(),
                kind: EVAL_SOURCE_ROOT.to_string(),
            },
            renderer: Renderer::new(Value::UNDEFINED),
            writer: self.buf_writer.create_writer(None)?,
        });
        Ok(self)
    }

    /// Run against a project context the caller built — the server's, over the
    /// compiled revision. Every agent run and judge shares it.
    pub fn with_project(mut self, project: Arc<OxyProjectContext>) -> Result<Self, OxyError> {
        self.eval_run = Some(EvalRun {
            workspace: project.workspace_source(),
            secret_writes: project.secret_writes(),
            host: project.runtime_host().clone(),
            analytics: self.analytics.clone(),
            project: Some(project),
            source: Source {
                parent_id: None,
                id: "eval".to_string(),
                kind: EVAL_SOURCE_ROOT.to_string(),
            },
            renderer: Renderer::new(Value::UNDEFINED),
            writer: self.buf_writer.create_writer(None)?,
        });
        Ok(self)
    }

    pub async fn launch<H: EventHandler + Send + 'static>(
        self,
        eval_input: EvalInput,
        event_handler: H,
    ) -> Result<Vec<Result<EvalResult, OxyError>>, OxyError> {
        let eval_run = self
            .eval_run
            .ok_or(OxyError::RuntimeError("EvalRun is required".to_string()))?;

        // Capture the current span to propagate trace context to the spawned task
        let current_span = tracing::Span::current();

        let handle = tokio::spawn(
            async move { eval::run_eval(&eval_run, eval_input).await }.instrument(current_span),
        );
        let buf_writer = self.buf_writer;
        let event_handle =
            tokio::spawn(async move { buf_writer.write_to_handler(event_handler).await });
        let response = handle.await?;
        event_handle.await??;
        response
    }
}

#[cfg(test)]
#[path = "results_pin_tests.rs"]
mod results_pin_tests;
