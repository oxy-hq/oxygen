//! The surface's router state (domain S1): exactly the pieces of router state
//! its handlers and extractors take, built by `oxy-server` from `AppState` at
//! the mount (`crates/server/src/state_seams.rs`) and applied inside this
//! crate, so no router here names `AppState`.

use std::sync::Arc;

use axum::extract::FromRef;
use oxy_shared::domain::tenancy::TenancyMembership;
use oxy_surface_core::sub_states::{SemanticCaches, ServeProfile};

use crate::ports::CustomAppBoundaries;
use crate::runtime_pool::{Executors, Sql};

/// What the world-model routes take from router state.
#[derive(Clone)]
pub struct WorldModelState {
    /// The workspace SQL port the graph's warehouse queries and connects go
    /// through (domain S3-3).
    pub sql: Sql,
    /// The metric-executor port `ScanInputs` resolves the IDE scan through
    /// and the cohorts build their executors with (domain S3-3).
    pub executors: Executors,
    /// What the customer-app twins open their semantic boundary through
    /// (domain S3-3; `oxy-server`'s adapter over the workspace runtime).
    pub boundaries: Arc<dyn CustomAppBoundaries>,
    /// The Layer-1 pre-aggregation cache and its renewal threshold, which the
    /// customer-app cohort hands its executor.
    pub caches: SemanticCaches,
    /// The kernel's org-membership port the viewer's reach is asked through
    /// (`AppState::tenancy`).
    pub tenancy: Arc<dyn TenancyMembership>,
    /// How this process was started: the Toast webhook accepts an unsigned
    /// delivery in local mode only.
    pub profile: ServeProfile,
    /// The compiled-revision resolver the Toast webhook pins its workspace
    /// read through (`AppState::compiled_revisions`, domain S2-f).
    pub revisions: Arc<dyn oxy_compile::CompiledRevisions>,
    /// What the Toast webhook opens its workspace through (domain S7-3a-2):
    /// the read-only opener alone, because these routes serve on fleet
    /// replicas, so nothing here can open a working copy. Required, never an
    /// `Option`.
    pub opener: Arc<dyn oxy_config::workspace_source::ReadOnlyWorkspaceOpener>,
}

/// What the Toast webhook opens its workspace with: the revision it pins and
/// the read-only opener (domain S7-3a-2), one extractor for both.
#[derive(Clone)]
pub struct ToastPorts {
    pub revisions: Arc<dyn oxy_compile::CompiledRevisions>,
    pub opener: Arc<dyn oxy_config::workspace_source::ReadOnlyWorkspaceOpener>,
}

impl FromRef<WorldModelState> for ToastPorts {
    fn from_ref(state: &WorldModelState) -> Self {
        ToastPorts {
            revisions: state.revisions.clone(),
            opener: state.opener.clone(),
        }
    }
}

impl FromRef<WorldModelState> for Executors {
    fn from_ref(state: &WorldModelState) -> Self {
        state.executors.clone()
    }
}

impl FromRef<WorldModelState> for Sql {
    fn from_ref(state: &WorldModelState) -> Self {
        state.sql.clone()
    }
}

impl FromRef<WorldModelState> for ServeProfile {
    fn from_ref(state: &WorldModelState) -> Self {
        state.profile.clone()
    }
}

impl FromRef<WorldModelState> for Arc<dyn oxy_compile::CompiledRevisions> {
    fn from_ref(state: &WorldModelState) -> Self {
        state.revisions.clone()
    }
}
