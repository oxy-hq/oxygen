//! The agentic routes' shared state. [`AgenticState`] is defined in
//! `agentic-runtime` (`agentic_runtime::agentic_state`) so the platform state
//! can hold it without depending on this transport crate or the facade; it is
//! re-exported here under its old path. Its constructor with the domains'
//! event registry is `agentic_pipeline::state::new_agentic_state`, which only
//! the composition root (`oxy-server`) and tests call.
//!
//! [`AgenticRoutes`] is what a handler that starts or reads a run through a
//! driver port takes as its axum `State`: the same `AgenticState` and the
//! drivers `oxy-server` built over it (depth agentic-4, B5).

use std::sync::Arc;

use agentic_runtime::drivers::AgenticDrivers;

pub use agentic_runtime::agentic_state::AgenticState;
pub use agentic_runtime::state::{RunError, RunStatus, RuntimeState};

/// The state of the three agentic routers: the process's [`AgenticState`]
/// and the driver ports over it.
///
/// A router is handed it by [`crate::router`], [`crate::automation_router`]
/// and [`crate::airway_router`], whose `drivers` argument is required, and a
/// handler asks for it as `State<AgenticRoutes>`. So a router built without
/// the drivers, or a handler mounted on a router that has none, does not
/// compile: there is no `Option` and no request extension to forget.
#[derive(Clone)]
pub struct AgenticRoutes {
    pub state: Arc<AgenticState>,
    pub drivers: AgenticDrivers,
}
