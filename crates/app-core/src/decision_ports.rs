//! The decision surface's driver ports into three other domains, so `oxy-api-decision`
//! depends on none of their cores (review F14, `internal-docs/crate-tiers.md`):
//!
//! - [`WorkspaceSemantics`]: a workspace's semantic model, read through the workspace
//!   runtime (`oxy-workspace-runtime`'s context).
//! - [`DecisionApps`]: the custom-app domain's answers a decision needs: the gate a
//!   bundle's request passes, who may open or publish an app, which builds list a
//!   decision, the build store.
//! - [`DecisionExperiments`]: the experiments domain's answer decision retention needs:
//!   which runs an experiment froze a suggestion from (DE-12).
//!
//! They live here rather than in a `contracts-*` crate because their signatures name T1
//! types (`oxy_authz::Caller`, the request's `HeaderMap`) a kernel-typed contracts
//! crate cannot. `oxy-server` implements each and hands them to the decision routes, the
//! decision executor, `ctx.math` and the isolated child as required values.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::Response;
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_authz::Caller;
use oxy_decision_wire::listing::Listing;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

/// A workspace's semantic model, as a decision run and its readers query it.
#[async_trait]
pub trait WorkspaceSemantics: Send + Sync {
    /// The workspace's system-mode metric-tree runner over its promoted revision (a run
    /// reads as the app, whoever started it). `Err` says why there is none.
    async fn system_runner(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, String>;
}

/// Who a custom-app request is, once the gate admitted it.
#[derive(Clone)]
pub struct AppCaller {
    /// The signed-in user and the credential they presented, as authorization
    /// reads them (the gate's `GateUser::principal`, domain CA5).
    pub user: oxy_authz::RequestPrincipal,
    pub org_id: Uuid,
    pub db: DatabaseConnection,
}

/// A viewer's standing in an org, as reach reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ViewerStanding {
    pub app_admin: bool,
    pub member: bool,
}

/// What the custom-app domain answers for a decision.
#[async_trait]
pub trait DecisionApps: Send + Sync {
    /// The custom-app gate chain for a request on `project_id`: the caller, or the
    /// response refusing them.
    async fn gate(&self, headers: &HeaderMap, project_id: Uuid) -> Result<AppCaller, Response>;

    /// May `caller` publish apps (and so decision builds) in `org_id`.
    async fn may_publish(&self, db: &DatabaseConnection, caller: &Caller, org_id: Uuid) -> bool;

    /// May `caller` open `app`.
    async fn may_open(
        &self,
        db: &DatabaseConnection,
        caller: &Caller,
        app: &entity::apps::Model,
    ) -> Result<bool, DbErr>;

    /// May `caller` open `app`'s non-production environments.
    async fn may_open_non_production(&self, caller: &Caller, app: &entity::apps::Model) -> bool;

    /// Is `id` a build id the build store accepts.
    fn is_valid_build_id(&self, id: &str) -> bool;

    /// Store `files` as `app_id`'s build `build_id`; its storage key.
    async fn put_build(
        &self,
        app_id: Uuid,
        build_id: &str,
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<String, String>;

    /// Delete `app_id`'s build `build_id` from the build store (a decision build past
    /// retention). Deleting one that is not there is not an error.
    async fn delete_build(&self, app_id: Uuid, build_id: &str) -> Result<(), String>;

    /// Per decision, the apps whose build in `environment` lists it.
    async fn listings(
        &self,
        db: &DatabaseConnection,
        project_id: Uuid,
        environment: &str,
    ) -> Result<BTreeMap<String, Vec<Listing>>, DbErr>;

    /// `viewer`'s standing in `org_id` (and on `app_id`, when given).
    async fn viewer_standing(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        viewer: &Caller,
        project_id: Uuid,
        app_id: Option<Uuid>,
    ) -> ViewerStanding;
}

/// What the experiments domain answers for a decision.
#[async_trait]
pub trait DecisionExperiments: Send + Sync {
    /// The ids of `workspace_id`'s decision runs that an experiment's design names as the
    /// run its suggestion came from (`outcome.decision.run_id`, frozen by *Test it live*).
    /// Retention keeps their detail: the experiment's report links back to the run.
    async fn frozen_runs(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<HashSet<Uuid>, String>;
}

/// The ports, as the decision surface carries them.
#[derive(Clone)]
pub struct DecisionPorts {
    pub semantics: Arc<dyn WorkspaceSemantics>,
    pub apps: Arc<dyn DecisionApps>,
    pub experiments: Arc<dyn DecisionExperiments>,
    /// The queue a run's task goes on, on the start's transaction: the kernel
    /// `TaskQueue` port, whose adapter `oxy-server` wires (ac1f-5).
    pub queue: Arc<dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseTransaction>>,
}
