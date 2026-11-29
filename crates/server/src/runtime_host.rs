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

/// The workspace runtime's host ports, over [`compile_host`].
pub fn runtime_host() -> RuntimeHost {
    RuntimeHost::new(compile_host())
}

/// The Slack integration's background work (`oxy_api_slack::boot`), with the
/// host ports its Socket Mode runs build their context with.
pub fn start_slack_background() {
    oxy_api_slack::boot::start_background(runtime_host());
}
