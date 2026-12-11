//! The router state the preview handler fixtures mount with: one field per
//! piece of `AppState` those handlers take, each handed out through its own
//! `FromRef`, built from the same ports `oxy-server` wires.

/// The compile host the staging compile and the previews ask through, and the
/// platform database port the role guards read the caller's facts through.
#[derive(Clone)]
pub(crate) struct ApiState {
    compile_host: oxy_compile::CompileHost,
    platform: oxy_access::PlatformDatabase,
    /// The runtime's `RunQueue` adapter the preview-run writes go through, as
    /// `oxy-server` hands it to `PreviewsState` (domain R7).
    run_queue: std::sync::Arc<dyn agentic_core::run_queue::RunQueue<sea_orm::DatabaseTransaction>>,
}

impl ApiState {
    /// The real ports, as `AppState` carries them.
    pub(crate) fn real() -> Self {
        Self {
            compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(
                std::sync::Arc::new(agentic_runtime::orchestrator::task_queue::DurableTaskQueue),
            ),
            platform: crate::workspace_ports::platform_db(),
            run_queue: std::sync::Arc::new(agentic_runtime::run_queue::DurableRunQueue),
        }
    }
}

impl axum::extract::FromRef<ApiState> for oxy_compile::CompileHost {
    fn from_ref(state: &ApiState) -> Self {
        state.compile_host.clone()
    }
}

impl axum::extract::FromRef<ApiState> for oxy_access::PlatformDatabase {
    fn from_ref(state: &ApiState) -> Self {
        state.platform.clone()
    }
}

impl axum::extract::FromRef<ApiState> for oxy_api_previews::PreviewPorts {
    fn from_ref(state: &ApiState) -> Self {
        Self {
            compile_host: state.compile_host.clone(),
            run_queue: std::sync::Arc::clone(&state.run_queue),
        }
    }
}
