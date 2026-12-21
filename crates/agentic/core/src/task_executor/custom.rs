//! [`CustomTaskRegistry`]: `TaskSpec::Custom { kind }` to its executor.

use std::sync::Arc;

use super::TaskExecutor;

/// The failure a `Custom` task gets on a worker whose registry has no executor for its
/// kind. A host that queues a kind only some nodes run retries on exactly this text
/// (`RetryPolicy::retry_on`), so it is a contract: change it and those retries stop.
pub fn no_custom_executor(kind: &str) -> String {
    format!("PipelineTaskExecutor: no registered executor for Custom kind {kind:?}")
}

/// Maps `TaskSpec::Custom { kind }` → executor. Built by the host (which owns
/// the concrete executors, e.g. `oxy-app`'s `HealthEvalTaskExecutor`) and
/// injected into the global-run driver. The pipeline layer's
/// `PipelineTaskExecutor` consults it in its `Custom` arm, so a new Custom kind
/// gets a durable fleet execution path without the pipeline crate importing the
/// host. See `internal-docs/agentic-runtime-integration.md` ("One-shot queue
/// work: `TaskSpec::Custom` + `CustomTaskRegistry`").
#[derive(Default, Clone)]
pub struct CustomTaskRegistry {
    handlers: std::collections::HashMap<String, Arc<dyn TaskExecutor>>,
    /// Which lane each run kind is in. Carried here because the registry is
    /// what a host hands every loop that selects and leases runs, so the map
    /// reaches the lease without a second argument beside it.
    lanes: Arc<crate::lane::LaneMap>,
    /// How long one attempt of each kind may run. Carried here for the same
    /// reason as the lanes: the registry is what every executor already holds.
    execution_limits: Arc<crate::execution_limit::ExecutionLimits>,
}

impl CustomTaskRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The registry of an executor no host hands one to: a request-scoped
    /// run's, or a bare executor's (domain AC0a part 2). It has no kinds, so
    /// every `custom` task it is asked for fails as unregistered, exactly as
    /// the `None` the field used to take did. Named so a caller states that
    /// choice rather than leaving a registry out: the field is required.
    pub fn without_host_kinds() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Place the run kinds in lanes. A registry nobody gave a map has every
    /// kind in the default lane, which is what a limit on that lane then
    /// covers.
    pub fn set_lanes(&mut self, lanes: crate::lane::LaneMap) {
        self.lanes = Arc::new(lanes);
    }

    /// Which lane each run kind is in.
    pub fn lanes(&self) -> &crate::lane::LaneMap {
        &self.lanes
    }

    /// Set how long one attempt of each kind may run. A registry nobody gave
    /// a table has the built-in one
    /// ([`crate::execution_limit::ExecutionLimits::builtin`]).
    pub fn set_execution_limits(&mut self, limits: crate::execution_limit::ExecutionLimits) {
        self.execution_limits = Arc::new(limits);
    }

    /// How long one attempt of each kind may run.
    pub fn execution_limits(&self) -> &crate::execution_limit::ExecutionLimits {
        &self.execution_limits
    }

    /// Register `exec` for `kind`.
    ///
    /// # Panics
    ///
    /// When `kind` already has an executor, naming the kind, whichever
    /// registered first. A host builds its registry from several sources (its
    /// own kinds, the surfaces' seams), so two of them claiming one kind is a
    /// composition bug: silently keeping the later one would run whichever
    /// executor happened to register last. This is a backstop: a host refuses
    /// such a composition at startup, before it builds any registry
    /// (`oxy-server`'s `require_task_kinds`), so the panic never fires there.
    pub fn register(&mut self, kind: impl Into<String>, exec: Arc<dyn TaskExecutor>) {
        let kind = kind.into();
        assert!(
            !self.handlers.contains_key(&kind),
            "task kind `{kind}` is registered twice"
        );
        self.handlers.insert(kind, exec);
    }

    /// Swap the executor already registered for `kind`, returning the one it
    /// replaced; `None` (and nothing registered) when `kind` has none. The
    /// explicit door for a test that stands a stub in for one production kind,
    /// so it never has to register a kind twice.
    pub fn replace(
        &mut self,
        kind: &str,
        exec: Arc<dyn TaskExecutor>,
    ) -> Option<Arc<dyn TaskExecutor>> {
        let slot = self.handlers.get_mut(kind)?;
        Some(std::mem::replace(slot, exec))
    }

    pub fn get(&self, kind: &str) -> Option<Arc<dyn TaskExecutor>> {
        self.handlers.get(kind).cloned()
    }

    /// Every registered kind, in no order.
    pub fn kinds(&self) -> impl Iterator<Item = &str> + '_ {
        self.handlers.keys().map(String::as_str)
    }
}

#[cfg(test)]
#[path = "custom_tests.rs"]
mod tests;
