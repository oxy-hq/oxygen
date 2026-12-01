//! The router state the preview handler fixtures mount with: one field per
//! piece of `AppState` those handlers take, each handed out through its own
//! `FromRef`, built from the same ports `oxy-server` wires.

/// The compile host the staging compile and the previews ask through, and the
/// platform database port the role guards read the caller's facts through.
#[derive(Clone)]
pub(crate) struct ApiState {
    compile_host: oxy_compile::CompileHost,
    platform: oxy_server_authz::PlatformDatabase,
}

impl ApiState {
    /// The real ports, as `AppState` carries them.
    pub(crate) fn real() -> Self {
        Self {
            compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
            platform: crate::workspace_ports::platform_db(),
        }
    }
}

impl axum::extract::FromRef<ApiState> for oxy_compile::CompileHost {
    fn from_ref(state: &ApiState) -> Self {
        state.compile_host.clone()
    }
}

impl axum::extract::FromRef<ApiState> for oxy_server_authz::PlatformDatabase {
    fn from_ref(state: &ApiState) -> Self {
        state.platform.clone()
    }
}
