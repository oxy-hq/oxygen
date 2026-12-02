//! The surface's router state (domain S1): exactly the ports its handlers and
//! extractors take, built by `oxy-server` from `AppState` at the mount and
//! applied inside this crate, so no router here names `AppState`.

use std::sync::Arc;

use agentic_core::run_queue::RunQueue;
use axum::extract::FromRef;
use oxy_compile::CompileHost;
use oxy_server_authz::PlatformDatabase;
use sea_orm::DatabaseTransaction;

/// What the previews routes and the staging compile take from router state.
#[derive(Clone)]
pub struct PreviewsState {
    /// The compile ports create, refresh and the staging compile queue through
    /// (`AppState::compile_host`).
    pub compile_host: CompileHost,
    /// The platform database port `WorkspacePreviewer` and `CompileChecker`
    /// read the caller's facts through (`AppState::platform_db`).
    pub platform: PlatformDatabase,
    /// The kernel `RunQueue` port (domain R7) every preview-run write the
    /// routes make goes through: the change check, a superseded run's
    /// cancel, a held run's start. Required; `oxy-server` passes the runtime's
    /// adapter (`runtime_host::run_queue`).
    pub run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
}

impl FromRef<PreviewsState> for CompileHost {
    fn from_ref(state: &PreviewsState) -> Self {
        state.compile_host.clone()
    }
}

/// What the preview-writing handlers (create, refresh, delete, start a run)
/// take: the compile ports and the run queue, one extractor, so any router
/// state that can hand both out (`PreviewsState` here, a test fixture's own)
/// mounts them.
#[derive(Clone)]
pub struct PreviewPorts {
    pub compile_host: CompileHost,
    pub run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
}

impl FromRef<PreviewsState> for PreviewPorts {
    fn from_ref(state: &PreviewsState) -> Self {
        Self {
            compile_host: state.compile_host.clone(),
            run_queue: Arc::clone(&state.run_queue),
        }
    }
}

impl FromRef<PreviewsState> for PlatformDatabase {
    fn from_ref(state: &PreviewsState) -> Self {
        state.platform.clone()
    }
}
