//! [`PipelineDrivers`]: the one production implementation of the driver ports
//! in `agentic_runtime::drivers` (depth agentic-4, B1).
//!
//! Every method delegates to the function a surface calls today and changes
//! nothing about it: the same arguments, the same errors (mirrored where the
//! original names a domain type), and no spawn that the function does not
//! already make. `oxy-server` builds it from the database, runtime state and
//! task router its `AgenticState` holds ([`PipelineDeps`]), so a drive through
//! the port reaches the same `RuntimeState` as the rest of the process.
//!
//! The surfaces moved onto it in B2–B5; only `oxy-server` builds it, and
//! tests that mount a surface build it with [`PipelineDrivers::over`].

mod airway;
mod airway_change;
mod airway_plan;
mod analytics;
mod automation;
mod coordinator;
pub(crate) use automation::DECISION_PORTS;
pub(crate) use coordinator::{TASK_QUEUE, has_queue_entry, queue_db_err};
pub use coordinator::{coordinator_ports, dead_letter_ports, retire_ports, retire_run, transport};
mod schedules;

use std::sync::Arc;

use agentic_core::task_router::TaskRouter;
use agentic_runtime::drivers::AgenticDrivers;
use agentic_runtime::state::RuntimeState;
use sea_orm::DatabaseConnection;

pub use airway::mirror_cursor_refusal;

/// What the drivers run on: the process's own database, runtime state and task
/// router, the ones its `AgenticState` holds.
#[derive(Clone)]
pub struct PipelineDeps {
    pub db: DatabaseConnection,
    pub runtime: Arc<RuntimeState>,
    pub router: Arc<dyn TaskRouter>,
}

/// The driver ports over `agentic-pipeline`'s functions.
#[derive(Clone)]
pub struct PipelineDrivers {
    deps: PipelineDeps,
}

impl PipelineDrivers {
    pub fn new(deps: PipelineDeps) -> Self {
        Self { deps }
    }

    /// The four ports, one implementation behind each. Synchronous and
    /// infallible: no I/O and no spawn, so a router built over a disconnected
    /// database (`oxy-server`'s route declarations) can build them too.
    pub fn agentic_drivers(deps: PipelineDeps) -> AgenticDrivers {
        let drivers = Arc::new(Self::new(deps));
        AgenticDrivers {
            analytics: drivers.clone(),
            automation: drivers.clone(),
            airway: drivers.clone(),
            schedules: drivers,
        }
    }

    /// The four ports over `state`'s own database, runtime state and task
    /// router: the drivers a process hands its agentic routes beside that
    /// same `state`, so a drive through a port reaches the `RuntimeState`
    /// its answers and cancels are registered in.
    pub fn over(state: &agentic_runtime::agentic_state::AgenticState) -> AgenticDrivers {
        Self::agentic_drivers(PipelineDeps {
            db: state.db.clone(),
            runtime: state.runtime.clone(),
            router: state.router.clone(),
        })
    }

    /// The four ports for a process or test with no `AgenticState`: a
    /// disconnected database, a runtime state of their own and no task router.
    ///
    /// For the callers that use only the headless runs and `merge_eval_notes`,
    /// which read none of the three: `oxy dev test` and tests that build a
    /// surface without running a stack. Anything that reads the database
    /// panics (sea-orm's `Disconnected` handle), so it fails loudly, never
    /// silently; a test that needs a database *error* builds a pool that cannot
    /// connect instead.
    pub fn detached() -> AgenticDrivers {
        Self::agentic_drivers(PipelineDeps {
            db: DatabaseConnection::default(),
            // `oxy dev test` and tests: processes that never installed the
            // notification observers, so nobody was told before either.
            runtime: Arc::new(RuntimeState::telling_nobody()),
            router: Arc::new(agentic_core::task_router::NoopTaskRouter),
        })
    }

    fn db(&self) -> &DatabaseConnection {
        &self.deps.db
    }
}
