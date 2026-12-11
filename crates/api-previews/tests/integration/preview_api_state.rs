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
    /// The airway driver port a sample is planned through at submit.
    airway: std::sync::Arc<dyn agentic_runtime::drivers::AirwayRuns>,
}

/// This test's own database (nextest runs each test in its own process), for
/// the airway port a sample is planned through at submit.
static FIXTURE_DB: std::sync::OnceLock<sea_orm::DatabaseConnection> = std::sync::OnceLock::new();

/// Plan this test's samples over `db`: set once, by the fixture's database
/// setup (`preview_routes::fixture::common_db`).
pub(crate) fn use_database(db: &sea_orm::DatabaseConnection) {
    let _ = FIXTURE_DB.set(db.clone());
}

impl ApiState {
    /// The real ports, as `AppState` carries them. The airway port is over
    /// this test's database ([`use_database`]); a router whose test set none
    /// plans no sample, and gets the detached port.
    pub(crate) fn real() -> Self {
        Self {
            compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(
                std::sync::Arc::new(agentic_runtime::orchestrator::task_queue::DurableTaskQueue),
            ),
            platform: crate::workspace_ports::platform_db(),
            run_queue: std::sync::Arc::new(agentic_runtime::run_queue::DurableRunQueue),
            airway: FIXTURE_DB.get().map_or_else(
                || agentic_pipeline::drivers::PipelineDrivers::detached().airway,
                crate::airway_port,
            ),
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
            airway: std::sync::Arc::clone(&state.airway),
        }
    }
}
