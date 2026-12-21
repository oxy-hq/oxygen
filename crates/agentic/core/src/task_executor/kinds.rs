//! [`TaskRegistry`]: a task's [`TaskKind`] to the executor registered for it
//! (domain AC0a).
//!
//! The worker hands each claimed task to one [`TaskExecutor`]. In a process
//! that drains the queue that executor is a `TaskRegistry`: it reads the
//! task's kind ([`crate::delegation::TaskSpec::kind`], the stored `type`
//! tag) and runs the executor each domain registered under it, so the
//! orchestrator never matches the set of kinds itself. A kind with no
//! executor fails the task ([`unregistered_kind`]); it is never dropped and
//! never marked done.
//!
//! `custom` is one kind here, registered once; its inner kinds are the host's
//! [`super::CustomTaskRegistry`] (see `crate::task_kind` for why the two
//! namespaces stay apart).

use std::collections::HashMap;
use std::sync::Arc;

use crate::delegation::TaskAssignment;
use crate::execution_limit::ExecutionLimit;
use crate::task_kind::TaskKind;
use async_trait::async_trait;

use super::TaskExecutor;
use crate::airconductor::ExecutingTask;

/// A second registration of a kind, refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("task kind `{0}` is registered twice")]
pub struct DuplicateTaskKind(pub TaskKind);

/// The error a task whose kind has no registered executor fails with.
///
/// The worker reports it as the task's `Failed` outcome, the same path an
/// unknown `custom` kind has always taken, so the run ends visibly with this
/// text rather than waiting on a task nothing will run.
pub fn unregistered_kind(kind: &TaskKind) -> String {
    format!("no executor is registered for task kind `{kind}`")
}

/// Maps each [`TaskKind`] to the executor that runs it.
#[derive(Default, Clone)]
pub struct TaskRegistry {
    executors: HashMap<TaskKind, Arc<dyn TaskExecutor>>,
}

impl TaskRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register `exec` for `kind`, refusing a kind that already has one: two
    /// sources claiming one kind is a composition bug, and keeping either
    /// silently would run whichever registered last.
    pub fn register(
        &mut self,
        kind: TaskKind,
        exec: Arc<dyn TaskExecutor>,
    ) -> Result<(), DuplicateTaskKind> {
        if self.executors.contains_key(&kind) {
            return Err(DuplicateTaskKind(kind));
        }
        self.executors.insert(kind, exec);
        Ok(())
    }

    pub fn get(&self, kind: &TaskKind) -> Option<Arc<dyn TaskExecutor>> {
        self.executors.get(kind).cloned()
    }

    /// Every registered kind, in no order.
    pub fn kinds(&self) -> impl Iterator<Item = &TaskKind> + '_ {
        self.executors.keys()
    }
}

#[async_trait]
impl TaskExecutor for TaskRegistry {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let kind = assignment.spec.kind();
        match self.executors.get(&kind) {
            Some(exec) => exec.execute(assignment).await,
            None => Err(unregistered_kind(&kind)),
        }
    }

    /// The limit the kind's own executor states.
    fn execution_limit(&self, assignment: &TaskAssignment) -> Option<ExecutionLimit> {
        self.executors
            .get(&assignment.spec.kind())
            .and_then(|exec| exec.execution_limit(assignment))
    }
}
