//! The agentic driver ports as `oxy-server` hands them out (depth agentic-4, B1).
//!
//! `agentic_runtime::drivers::AgenticDrivers` is how a surface starts and reads
//! agentic runs without depending on `agentic-pipeline`. It is built **here
//! only**, from the process's `AgenticState`, so a drive through a port reaches
//! the same database, `RuntimeState` and task router as everything else in the
//! process (one `RuntimeState`: a second one would lose answers and cancels).
//!
//! It travels as a required value, never `Option`, never through `AppState` or
//! an axum `Extension`:
//!
//! - [`AgenticSurface`] goes to the router assembly
//!   (`router::{protected, workspace}`) in place of the bare `AgenticState`, so
//!   no route tree can be built without the drivers. An `oxy-api-*` surface
//!   whose handlers need them hands its router in as a builder instead of a
//!   built router (`crate::driver_seams`, B2), which the assembly calls with
//!   them; `agentic-http`'s three routers take them as a required argument
//!   (B5), so `agentic-http` does not name `agentic-pipeline`.
//! - [`CustomTasks`] goes to the executor registration
//!   (`drivers::recovery::build_custom_task_registry`) with the surfaces' task
//!   seams, so no worker's registry can be built without them. A seam builds
//!   its executor from `oxy_surface_core::seams::TaskDeps`, which must not name
//!   `agentic-runtime`, so an executor that needs the drivers is registered by
//!   this root instead (`drivers::driver_tasks`: the health eval and the eval
//!   run since B2; the chat run, the memory merge and the custom-app ask since
//!   B3; the custom-app procedure run and the preview sample since B4).

use std::sync::Arc;

use agentic_http::AgenticState;
use agentic_pipeline::drivers::PipelineDrivers;
use agentic_runtime::drivers::AgenticDrivers;
use oxy_surface_core::decision_seam::DecisionModuleHost;
use oxy_surface_core::seams::TaskSeam;

/// The driver ports over `agentic-pipeline`, on `state`'s database, runtime
/// state and task router. Synchronous and infallible: no I/O, no spawn.
pub fn drivers_for(state: &AgenticState) -> AgenticDrivers {
    PipelineDrivers::over(state)
}

/// The driver ports for a command with no `AgenticState` (`oxy dev test`):
/// headless runs and the eval's note merge only, which read no database, runtime
/// state or task router (`PipelineDrivers::detached`).
pub fn detached_drivers() -> AgenticDrivers {
    PipelineDrivers::detached()
}

/// What the router assembly mounts the agentic surfaces with: the process's
/// `AgenticState` and the driver ports built from it.
#[derive(Clone)]
pub struct AgenticSurface {
    pub state: Arc<AgenticState>,
    pub drivers: AgenticDrivers,
}

impl AgenticSurface {
    pub fn new(state: Arc<AgenticState>) -> Self {
        let drivers = drivers_for(&state);
        Self { state, drivers }
    }
}

/// What a worker's custom-task registry is built from: the surfaces' task
/// seams, the driver ports, and the decision host the decision kind needs.
#[derive(Clone)]
pub struct CustomTasks {
    pub seams: Arc<[TaskSeam]>,
    pub drivers: AgenticDrivers,
    /// `None` registers no `DECISION_RUN_TASK_KIND` executor: a queued decision run fails
    /// as an unknown kind on this node and the retry policy lands it on one that has a host.
    pub decision_host: Option<Arc<dyn DecisionModuleHost>>,
    /// Opens an Airdynamic world's module; set wherever `decision_host` is set by
    /// [`Self::with_production_decision_host`].
    pub world_host: Option<Arc<dyn oxy_surface_core::airdynamic_seam::WorldModuleHost>>,
    /// Test only: executors swapped in for production kinds once the registry
    /// is built ([`Self::replacing`]).
    #[cfg(test)]
    replacements: Vec<(
        &'static str,
        Arc<dyn agentic_core::task_executor::TaskExecutor>,
    )>,
}

impl CustomTasks {
    /// `seams`, with the drivers over `state`: the process's own. No decision host.
    pub fn new(seams: Arc<[TaskSeam]>, state: &AgenticState) -> Self {
        Self {
            seams,
            drivers: drivers_for(state),
            decision_host: None,
            world_host: None,
            #[cfg(test)]
            replacements: Vec::new(),
        }
    }

    /// Test only: once the registry is built, run `exec` for `kind` in place
    /// of the executor production registered for it
    /// (`CustomTaskRegistry::replace`). The explicit hook for a test that
    /// stands a stub in for one kind, which would otherwise have to register
    /// the kind twice (refused).
    #[cfg(test)]
    pub fn replacing(
        mut self,
        kind: &'static str,
        exec: Arc<dyn agentic_core::task_executor::TaskExecutor>,
    ) -> Self {
        self.replacements.push((kind, exec));
        self
    }

    /// Apply [`Self::replacing`]'s swaps. A swap for a kind production does
    /// not register is a test bug, so it panics naming the kind.
    #[cfg(test)]
    pub(crate) fn apply_test_replacements(
        &self,
        registry: &mut agentic_core::task_executor::CustomTaskRegistry,
    ) {
        for (kind, exec) in &self.replacements {
            assert!(
                registry.replace(kind, exec.clone()).is_some(),
                "no production executor for `{kind}` to replace"
            );
        }
    }

    /// The same, with the production decision host opened over these drivers: its
    /// loaders read through the data-plane query executor a function uses.
    pub fn with_production_decision_host(self) -> Self {
        let host = crate::custom_apps_seams::decision_host(&self.drivers);
        let mut tasks = self.with_decision_host(host);
        tasks.world_host = Some(crate::custom_apps_function_runtime::world_host());
        tasks
    }

    /// The same, with `host` as the decision host. A `CustomTasks` that never
    /// calls this has none, and registers no decision executor.
    pub fn with_decision_host(mut self, host: Arc<dyn DecisionModuleHost>) -> Self {
        self.decision_host = Some(host);
        self
    }
}
