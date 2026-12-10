//! A compile dispatcher factory for tests that run no compile task (depth E3).
//!
//! Every `AppState` and `RuntimeHost` takes a dispatcher factory as a required
//! value, and the real one (`OxyCompileDispatcherFactory`) lives in
//! `oxy-server`, which a test crate below it cannot depend on. A test that
//! builds a state or a host but never drives a compile task takes this
//! one, `#[path]`-included the way `compile_from_git_support` is; a test that
//! does drive compiles includes `oxy-server`'s `compile_dispatcher.rs` instead.
//! Test-only: it is never compiled into a library.
//!
//! Resolving a dispatcher works, as it does in production, so a test that
//! checks a context resolves one (`compile_dispatcher_resolves_only_when_db_is_wired`)
//! passes. Only running a compile through it fails, and the panic names the
//! wiring that is missing.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_runtime::compile_dispatch::{
    CompileDispatcher, CompileDispatcherFactory, TaskAssignment,
};

/// Hands out a [`RefusesCompiles`] dispatcher for any database.
pub(crate) struct NoCompiles;

impl CompileDispatcherFactory for NoCompiles {
    fn for_db(&self, _db: Arc<sea_orm::DatabaseConnection>) -> Arc<dyn CompileDispatcher> {
        Arc::new(RefusesCompiles)
    }
}

/// A dispatcher whose every compile panics: reaching it means a test drove a
/// compile without wiring a real dispatcher.
pub(crate) struct RefusesCompiles;

#[async_trait::async_trait]
impl CompileDispatcher for RefusesCompiles {
    async fn dispatch(&self, assignment: &TaskAssignment) -> Result<ExecutingTask, String> {
        panic!(
            "a test dispatched compile task {} over the `no_compiles` \
             fake: it wires no compile dispatcher. A test that drives compiles must \
             `#[path]`-include oxy-server's `compile_dispatcher.rs` and use \
             `OxyCompileDispatcherFactory`",
            assignment.task_id
        )
    }
}

/// The factory a test state or host takes when it runs no compiles.
pub(crate) fn factory() -> Arc<dyn CompileDispatcherFactory> {
    Arc::new(NoCompiles)
}
