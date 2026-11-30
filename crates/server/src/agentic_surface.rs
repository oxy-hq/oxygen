//! The agentic driver ports as `oxy-server` hands them out (depth agentic-4, B1).
//!
//! `agentic_ports::drivers::AgenticDrivers` is how a surface starts and reads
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
//!   no route tree can be built without the drivers. `agentic-http` and the
//!   `oxy-api-*` surfaces take them as router arguments from B2–B5.
//! - [`CustomTasks`] goes to the executor registration
//!   (`drivers::recovery::build_custom_task_registry`) with the surfaces' task
//!   seams, so no worker's registry can be built without them. The executors
//!   this root registers itself (the chat run, the memory merge) can take them
//!   as constructor arguments. A seam-built executor (the custom-app ask, the
//!   preview sample) cannot yet: a seam builds from `oxy_app_core::seams::TaskDeps`,
//!   which must not name `agentic-ports`. How those reach the drivers is open
//!   for B3–B4.

use std::sync::Arc;

use agentic_http::AgenticState;
use agentic_pipeline::drivers::{PipelineDeps, PipelineDrivers};
use agentic_ports::drivers::AgenticDrivers;
use oxy_app_core::seams::TaskSeam;

/// The driver ports over `agentic-pipeline`, on `state`'s database, runtime
/// state and task router. Synchronous and infallible: no I/O, no spawn.
pub fn drivers_for(state: &AgenticState) -> AgenticDrivers {
    PipelineDrivers::agentic_drivers(PipelineDeps {
        db: state.db.clone(),
        runtime: state.runtime.clone(),
        router: state.router.clone(),
    })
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
/// seams and the driver ports.
#[derive(Clone)]
pub struct CustomTasks {
    pub seams: Arc<[TaskSeam]>,
    pub drivers: AgenticDrivers,
}

impl CustomTasks {
    /// `seams`, with the drivers over `state`: the process's own.
    pub fn new(seams: Arc<[TaskSeam]>, state: &AgenticState) -> Self {
        Self {
            seams,
            drivers: drivers_for(state),
        }
    }
}
