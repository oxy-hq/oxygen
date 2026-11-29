//! The host ports this binary hands the workspace runtime (depth E3): the
//! compile runtime's lazy compile, behind `oxy_compile::LazyCompile`. Built
//! here, the composition root, and passed to `AppState`, the workspace
//! middleware's state, the drivers and the task executors as a required value.

use oxy_compile::CompileHost;
use oxy_workspace_runtime::runtime_host::RuntimeHost;

/// The compile ports `AppState::compile_host` and `TaskDeps` carry.
pub fn compile_host() -> CompileHost {
    oxy_compile_runtime::reconcile::enqueue::compile_host()
}

/// What runs a `TaskSpec::Compile`: `AppState::compile_dispatcher` and
/// `TaskDeps` carry it, and every context's host holds it.
pub fn compile_dispatcher()
-> std::sync::Arc<dyn agentic_runtime::compile_dispatch::CompileDispatcherFactory> {
    std::sync::Arc::new(oxy_workspace_runtime::compile_dispatcher::OxyCompileDispatcherFactory)
}

/// The workspace runtime's host ports, over [`compile_host`] and
/// [`compile_dispatcher`].
pub fn runtime_host() -> RuntimeHost {
    RuntimeHost::new(compile_host(), compile_dispatcher())
}

/// The Slack integration's background work (`oxy_api_slack::boot`), with the
/// host ports its Socket Mode runs build their context with.
pub fn start_slack_background() {
    oxy_api_slack::boot::start_background(runtime_host());
}
