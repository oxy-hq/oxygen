//! What the workspace middleware leaves on a request, as a handler takes it:
//! the workspace row, the caller's org membership, whether that membership is
//! the global-operator override, and whether the caller may use the Factory.
//!
//! The semantic layer and engine caches the middleware leaves are
//! [`semantic_caches`]; [`WithState`] pairs any extractor with a value from
//! router state. [`workspace_sql`] is the port a surface connects to a
//! configured database through (domain S3-1), and [`metric_executors`] the
//! one a metric-tree surface resolves its scan and builds its runner and
//! executors through (domain S3-2). [`workspace_manager`] holds the
//! workspace-manager extractors over the `oxy-config` ports (domain S7-3a).
//!
//! The one T1 home for the shared request extractors (domain S3, user decision
//! B, 2026-12-02), so a surface reads them without naming
//! `oxy-workspace-runtime`. Down from its `request::{workspace_extractor,
//! workspace_context, factory_access}`.
//!
//! The writer, `workspace_middleware`, does not name this crate. Each extractor
//! reads a kernel value: the entity rows the middleware attaches, or the fact
//! `oxy_shared::workspace_request_facts` keys privately, so the writer and the
//! readers cannot disagree on a key.

pub mod custom_app_http;
pub mod metric_executors;
pub mod refusal;
pub mod semantic_caches;
pub mod workspace_manager;
pub mod workspace_sql;

pub use metric_executors::{
    DrillExecutorFactory, EngineExecutorFactory, MetricRunnerOptions, MetricScan,
    QueryExecutorFactory, WorkspaceMetricExecutors,
};
pub use semantic_caches::{SemanticEngineCacheCtx, SemanticLayerCacheCtx};
pub use workspace_sql::{
    ResultFormat, SQLParams, SemanticQueryResponse, SqlCaller, SqlErrorResponse, SqlExecuteError,
    SqlFailure, WorkspaceSql,
};

use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;

use axum::extract::{FromRef, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use contracts_authz::AuthzEnforcer;
use entity::workspaces;
use oxy_authz::factory::may_use_factory;

/// The platform database port (`entity::platform_db::PlatformDb`) the
/// authorization decisions read through: the same type as
/// `oxy_server_authz::PlatformDatabase` and
/// `oxy_workspace_runtime::request::host_state::PlatformDatabase`.
pub type PlatformDatabase =
    Arc<dyn entity::platform_db::PlatformDb<Error = oxy_shared::errors::OxyError>>;

/// The workspace the workspace middleware resolved. `workspace_middleware`
/// (cloud) and `local_context_middleware` (local) leave the row in the
/// request's extensions; this reads it back. A handler that takes it is
/// answered 401 on a tree those middlewares do not wrap.
#[derive(Clone)]
pub struct WorkspaceExtractor(pub workspaces::Model);

impl<S> FromRequestParts<S> for WorkspaceExtractor
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = parts
            .extensions
            .get::<workspaces::Model>()
            .cloned()
            .map(WorkspaceExtractor)
            .ok_or(StatusCode::UNAUTHORIZED);

        async move { result }
    }
}

/// The caller's org membership, inserted by `workspace_middleware` when the
/// workspace belongs to an org.
#[derive(Clone)]
pub struct OrgMembershipExtractor(pub entity::org_members::Model);

impl<S> FromRequestParts<S> for OrgMembershipExtractor
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = parts
            .extensions
            .get::<entity::org_members::Model>()
            .cloned()
            .map(OrgMembershipExtractor)
            .ok_or(StatusCode::FORBIDDEN);

        async move { result }
    }
}

/// `true` when the caller's workspace role came from the **global-operator
/// override** (a Global Owner / Global Admin who is not a real member of the org
/// gets a synthesized org-Owner membership) rather than a real membership.
///
/// Guards for tenant-sovereign decisions MUST reject this — otherwise an Oxy
/// operator can act as the customer. The Oxy-access lockdown switch is exactly
/// such a decision: staff must not be able to unlock themselves.
///
/// Read from the fact the middleware records
/// (`oxy_shared::workspace_request_facts`).
#[derive(Debug, Clone, Copy)]
pub struct WorkspaceGlobalOverride(pub bool);

impl<S> FromRequestParts<S> for WorkspaceGlobalOverride
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        // Absent (e.g. local mode) => not an override.
        let v = WorkspaceGlobalOverride(
            oxy_shared::workspace_request_facts::global_override(&parts.extensions)
                .unwrap_or(false),
        );
        async move { Ok(v) }
    }
}

/// The workspace the request was authorized for, as `workspace_middleware`
/// attached it, with its org.
fn authorized_workspace(parts: &Parts) -> Option<(workspaces::Model, uuid::Uuid)> {
    let workspace = parts.extensions.get::<workspaces::Model>()?.clone();
    let org_id = workspace.org_id?;
    Some((workspace, org_id))
}

/// Whether the caller may use the Factory in the request's workspace — what the
/// workspace response tells the rail.
///
/// An unreadable standing answers `true`: the rail is not access control, the gate
/// is (`oxy_workspace_runtime::request::factory_access::gate`), and a database
/// blip must not hide the Factory from the staff who run it.
///
/// The facts are read through the host's enforcer (`AppState.authz`), so the
/// router's state must give one (`Arc<dyn AuthzEnforcer>: FromRef<S>`).
pub struct FactoryAccess(pub bool);

impl<S> FromRequestParts<S> for FactoryAccess
where
    S: Send + Sync,
    Arc<dyn AuthzEnforcer>: FromRef<S>,
    PlatformDatabase: FromRef<S>,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Infallible> {
        let Some((workspace, org_id)) = authorized_workspace(parts) else {
            return Ok(Self(true));
        };
        let authz = Arc::<dyn AuthzEnforcer>::from_ref(state);
        let platform = PlatformDatabase::from_ref(state);
        // An unreadable standing — no connection, or unknown facts — answers `true`.
        let Ok(db) = platform.connect().await else {
            return Ok(Self(true));
        };
        Ok(Self(
            match authz.request_facts(&db, &mut parts.extensions).await {
                Some(facts) => may_use_factory(&facts, workspace.id, org_id),
                None => true,
            },
        ))
    }
}

/// An extractor `E` plus a value `T` read from router state
/// (`T: FromRef<S>`). It rejects exactly as `E` does, and forwards `E`'s own
/// bounds, so a typestate gate on `E` (the working-copy extractor's
/// `IdeRouterState`) still holds through it; a router whose state carries no
/// `T` does not build rather than failing a request.
///
/// Out of `oxy_workspace_runtime::request::host_state::WithLocalDuckDb` in domain
/// S3 (decision B), made generic over `T`: the local DuckDB pool's port
/// (`agentic_connector::LocalDuckDb`) is infrastructure beside this crate, so a
/// surface names it as `WithState<E, &'static dyn LocalDuckDb>`.
pub struct WithState<E, T>(pub E, pub T);

impl<S, E, T> FromRequestParts<S> for WithState<E, T>
where
    S: Send + Sync,
    E: FromRequestParts<S>,
    T: FromRef<S>,
{
    type Rejection = E::Rejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let inner = E::from_request_parts(parts, state).await?;
        Ok(Self(inner, T::from_ref(state)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read_override(parts: &mut Parts) -> bool {
        let WorkspaceGlobalOverride(is_override) =
            WorkspaceGlobalOverride::from_request_parts(parts, &())
                .await
                .expect("infallible");
        is_override
    }

    fn parts() -> Parts {
        axum::http::Request::new(()).into_parts().0
    }

    /// The extractor reads exactly what the middleware's writer records: the
    /// key is private to `oxy_shared::workspace_request_facts`, so this is the
    /// one pair of doors, and an absent fact is "not an override".
    #[tokio::test]
    async fn the_override_reads_what_the_middleware_records() {
        for is_override in [true, false] {
            let mut parts = parts();
            oxy_shared::workspace_request_facts::insert_global_override(
                &mut parts.extensions,
                is_override,
            );
            assert_eq!(read_override(&mut parts).await, is_override);
        }
        assert!(!read_override(&mut parts()).await);
    }
}
