//! The Airconductor pipeline kinds and their executors
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §3.2).
//!
//! `pipeline_page` runs (phase 2c, `super::pipeline_page`). The built-in
//! page (phase 6) and the control kind (phase 2d) still refuse every task:
//! nothing queues them yet, and each replaces its [`RefusingPipelineExecutor`]
//! here when its executor lands.
//!
//! A refused task fails. It never completes: a page that "succeeded" without
//! loading anything would let its run move on with nothing loaded, which is
//! worse than a page that failed. The executor reads the payload first, so a
//! task this release cannot even parse says so instead.
//!
//! Registered by the root on every driver (`super::driver_tasks`), because
//! the page executor of phase 2c invokes the source function through the same
//! function hosts as `app_function`, which a seam cannot carry.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskSpec};
use agentic_core::pipeline_task::{
    PIPELINE_CONTROL_KIND, PIPELINE_PAGE_BUILTIN_KIND, PIPELINE_PAGE_KIND, PipelineControlTask,
    PipelinePageTask,
};
use agentic_core::task_executor::{CustomTaskRegistry, TaskExecutor};
use async_trait::async_trait;

/// The pipeline kinds this root registers, in [`super::driver_tasks::KINDS`]
/// order.
#[cfg(test)]
pub(crate) const KINDS: [&str; 3] = [
    PIPELINE_PAGE_KIND,
    PIPELINE_PAGE_BUILTIN_KIND,
    PIPELINE_CONTROL_KIND,
];

/// Register the page executor (phase 2c) and a refusing executor for the
/// built-in page and the control kinds, whose executors are later phases.
pub(super) fn register(reg: &mut CustomTaskRegistry, page: Arc<dyn TaskExecutor>) {
    reg.register(PIPELINE_PAGE_KIND, page);
    for kind in REFUSED {
        reg.register(kind, Arc::new(RefusingPipelineExecutor { kind }));
    }
}

/// The kinds this release still refuses: a built-in source's page (phase 6)
/// and a reset or rewind (phase 2d).
pub(crate) const REFUSED: [&str; 2] = [PIPELINE_PAGE_BUILTIN_KIND, PIPELINE_CONTROL_KIND];

/// An executor for a pipeline kind whose real executor is not in this
/// release: it reads the task's payload, then fails the task.
pub(crate) struct RefusingPipelineExecutor {
    pub(crate) kind: &'static str,
}

impl RefusingPipelineExecutor {
    /// Why the task is refused: its payload does not parse, or this release
    /// runs no executor for the kind.
    fn refusal(&self, spec: &TaskSpec) -> String {
        let kind = self.kind;
        let TaskSpec::Custom {
            kind: stored,
            payload,
        } = spec
        else {
            return format!("{kind}: the task is not a custom task");
        };
        if stored != kind {
            return format!("{kind}: the task is a `{stored}` task");
        }
        let parsed = if kind == PIPELINE_CONTROL_KIND {
            serde_json::from_value::<PipelineControlTask>(payload.clone()).map(drop)
        } else {
            serde_json::from_value::<PipelinePageTask>(payload.clone()).map(drop)
        };
        match parsed {
            Err(e) => format!("{kind}: the payload does not parse: {e}"),
            Ok(()) => not_built(kind),
        }
    }
}

/// The failure of a well-formed pipeline task in this release.
pub(crate) fn not_built(kind: &str) -> String {
    format!(
        "{kind}: this release knows the kind but runs no executor for it; \
         the task is refused and nothing was loaded or saved"
    )
}

#[async_trait]
impl TaskExecutor for RefusingPipelineExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let why = self.refusal(&assignment.spec);
        tracing::warn!(
            target: "pipelines",
            kind = self.kind,
            run_id = %assignment.run_id,
            "{why}"
        );
        Err(why)
    }
}

#[cfg(test)]
#[path = "pipeline_tasks_tests.rs"]
mod tests;
