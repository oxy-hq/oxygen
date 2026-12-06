//! The [`FunctionHost`] a decision module's loaders read through. A decision belongs to no
//! app, so its loaders read as the workspace: the semantic model and the warehouse, with
//! the org owner as the actor and the system's reach (`appRole: admin`), whoever started
//! the run. Every app store (`ctx.oltp`, `ctx.airhouse`, storage, secrets) is closed, and
//! the host is `reading_only`, so even a read op cannot write.
//!
//! Every environment reads production's model: a staging run differs in the decision build
//! it opens, not in the data its loaders read.
//!
//! Built from [`OpenDecisionModule`] alone: the org, the workspace and the decision.

use std::sync::Arc;

use oxy_surface_core::decision_seam::{DecisionHostError, OpenDecisionModule};
use oxy_surface_core::operating_graph::reach::{Caller, reach_of};
use sea_orm::EntityTrait;
use uuid::Uuid;

use super::super::host::{FunctionCapabilities, ProjectFunctionHost, into_arc};
use super::super::runtime::FunctionHost;
use super::super::seam::FunctionQueryExecutor;
use super::super::{InvocationIdentity, org_owner};
use oxy_custom_apps_runtime::env_policy::EnvPolicy;

/// The `mode` a loader's reads are traced and audited under.
const MODE: &str = "decision";

fn spawn(what: &str, e: impl std::fmt::Display) -> DecisionHostError {
    DecisionHostError::Spawn(format!("{what}: {e}"))
}

/// What the loaders' reads are traced as: `decision:<name>`.
pub(super) fn label(req: &OpenDecisionModule) -> String {
    format!("decision:{}", req.decision)
}

/// The loaders' host for `req`.
pub(super) async fn loader_host(
    (executor, usage_sink, app_events, env_homes): (
        &Arc<dyn FunctionQueryExecutor>,
        &Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink>,
        &Arc<dyn oxy_custom_apps_data::ports::AppEventsHost>,
        &Arc<dyn oxy_custom_apps_runtime::env_policy::EnvBranchHomes>,
    ),
    req: &OpenDecisionModule,
) -> Result<Arc<dyn FunctionHost>, DecisionHostError> {
    let db = oxy_platform::db::establish_connection()
        .await
        .map_err(|e| spawn("no database", e))?;
    let workspace = entity::prelude::Workspaces::find_by_id(req.project_id)
        .one(&db)
        .await
        .map_err(|e| spawn("workspace lookup failed", e))?
        .ok_or_else(|| spawn("workspace lookup failed", "not found"))?;
    let owner = org_owner(&db, req.org_id)
        .await
        .map_err(|e| spawn("no actor", e))?;
    // As a schedule: the owner's id, no workspace role (the reader).
    let proj_ctx = executor
        .build_project_context(&workspace, owner, req.project_id, None)
        .await
        .map_err(|()| spawn("could not build the workspace context", "see the logs"))?;
    let reach = reach_of(
        Caller {
            system: true,
            app_admin: true,
            member: false,
        },
        &[],
    );
    let identity = InvocationIdentity {
        invocation_id: Uuid::new_v4(),
        function_name: label(req),
        mode: MODE.to_string(),
        request_id: None,
        app_slug: label(req),
        user_id: None,
        user_email: None,
        credential_token_id: None,
    };
    Ok(into_arc(
        ProjectFunctionHost::new(
            proj_ctx,
            executor.clone(),
            (
                db,
                usage_sink.clone(),
                app_events.clone(),
                env_homes.clone(),
            ),
            Vec::new(),
            req.project_id,
            // No app: the decision's own namespace stands in for the id an app's
            // audit rows carry. Every store keyed by it is closed below.
            req.store_id,
            req.org_id,
            owner,
            req.decision.clone(),
            loader_caps(),
            Default::default(),
            reach,
            identity,
            EnvPolicy::production(),
        )
        .reading_only(),
    ))
}

/// Every manifest gate closed: no app stores, no secrets, no storage, no email. Semantic
/// and warehouse reads need none.
pub(super) fn loader_caps() -> FunctionCapabilities {
    FunctionCapabilities::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_custom_apps_runtime::env_policy::Capability;

    #[test]
    fn decision_loaders_open_no_app_store() {
        let caps = loader_caps();
        for closed in [
            Capability::Oltp,
            Capability::Airhouse,
            Capability::SecretsWrite,
            Capability::EmailSend,
            Capability::StorageWrite,
            Capability::StorageRead,
            Capability::Notify,
            Capability::Decisions,
        ] {
            assert!(!caps.allows(closed), "{closed:?} stays closed");
        }
        assert!(caps.allows(Capability::None), "semantic reads need no gate");
    }
}
