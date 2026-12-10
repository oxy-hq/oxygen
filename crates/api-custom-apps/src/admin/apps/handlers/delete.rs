//! `DELETE /admin/apps/{id}`: deletion, once scope is checked.

use std::sync::Arc;

use agentic_core::task_queue::TaskQueue;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use entity::prelude::Apps;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_custom_apps::custom_domains::DomainRoutes;
use oxy_platform::db::establish_connection;
use sea_orm::{DatabaseTransaction, EntityTrait};
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;

pub async fn delete_app(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    scope: AdminScope,
    actor: oxy_surface_core::audit::RequestActor,
    // One extractor, so the handler stays within five arguments.
    (State(routes), State(queue)): (
        State<Arc<dyn DomainRoutes>>,
        State<crate::task_queue::TaskQueueHandle>,
    ),
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiErr> {
    let db = establish_connection().await.map_err(internal)?;
    // Resolve the app's org BEFORE deleting it, so a bounded grant can't delete an app
    // it cannot see. `delete_one` 404s on a missing id, which is the same answer an
    // out-of-scope id gets.
    let row = Apps::find_by_id(id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))?;
    scope.require(row.org_id).map_err(|s| {
        // Status-aware so a 500 doesn't read as "App not found." The 404 IS the
        // intended scope-hiding answer for out-of-scope.
        let msg = if s == StatusCode::NOT_FOUND {
            "App not found."
        } else {
            "Could not verify access to this app."
        };
        api_err(s, msg)
    })?;
    delete_app_unscoped(id, &actor, (routes.as_ref(), queue.as_ref())).await
}

/// Deletion, once [`delete_app`] has checked scope. Private for the same reason
/// as [`create_app_unscoped`].
async fn delete_app_unscoped(
    id: Uuid,
    actor: &oxy_surface_core::audit::RequestActor,
    (routes, queue): (&dyn DomainRoutes, &dyn TaskQueue<DatabaseTransaction>),
) -> Result<StatusCode, ApiErr> {
    let db = establish_connection().await.map_err(internal)?;
    // Surface the AppOpError's message (not just its status) so the OLTP-store
    // refusal reaches the operator with its "deprovision first" instruction.
    let deleted = delete_one(&db, queue, id, routes)
        .await
        .map_err(|e| api_err(e.status, e.message))?;
    oxy_surface_core::audit::record_best_effort(&db, deleted_entry(actor, &deleted)).await;
    Ok(StatusCode::NO_CONTENT)
}

/// The row of an app's deletion: the app, its builds and its usage facts are
/// gone afterwards, so the row is what says it existed and who removed it. Its
/// slug and workspace go in the metadata because the target no longer resolves.
/// Admin's own (moved from `custom_apps_promote::audit`, custom-apps split
/// C10a): only the single and batch delete write it.
pub(super) fn deleted_entry(
    actor: &oxy_surface_core::audit::RequestActor,
    app: &entity::apps::Model,
) -> oxy_surface_core::audit::AuditEntry {
    oxy_surface_core::audit::AuditEntry::for_request(actor, "app.deleted")
        .org(app.org_id)
        .workspace(app.project_id)
        .target("app", app.id.to_string(), app.name.clone())
        .metadata(serde_json::json!({ "slug": app.slug }))
}
