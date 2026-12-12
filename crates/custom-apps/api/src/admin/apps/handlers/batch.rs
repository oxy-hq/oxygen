//! Batch endpoints: ids travel in the request body, so each one fences them itself
//! through [`split_by_scope`]. The moves reach the publish saga through the
//! console port (`oxy_surface_core::app_lifecycle::AppLifecycle`, custom-apps
//! split C10a), each id's move writing its own audit row.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use entity::apps;
use entity::prelude::Apps;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_platform::db::establish_connection;
use oxy_surface_core::app_lifecycle::{AppLifecycle, ConsoleChecks};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;

use super::delete::deleted_entry;

/// Scope exception #2 (see `app_scope_guard`): **batch** ids travel in the request body,
/// where the path-based guard cannot see them. Without this, `batch/delete` would happily
/// delete apps in every org a bounded grant has no reach into — the single worst leak the
/// scope model could have, because it needs no discovery step: the caller just posts ids.
///
/// Splits the requested ids into the ones this grant reaches and per-item failures for
/// the rest. Out-of-scope ids report the same "not found" an out-of-scope single read
/// gets, so batching cannot be used to probe the registry.
///
/// The reach is the one the console's door recorded (`AdminScope`), read once per
/// request. It fails CLOSED on an unreadable grant before this runs: the door records
/// no scope, and the extractor answers 500 rather than reading as unbounded, so one
/// transient `DbErr` cannot turn `batch/delete` into a cross-tenant delete.
async fn split_by_scope(
    db: &sea_orm::DatabaseConnection,
    scope: &AdminScope,
    ids: Vec<Uuid>,
) -> Result<(Vec<Uuid>, Vec<BatchItemResult>), StatusCode> {
    let Some(orgs) = scope.orgs() else {
        return Ok((ids, Vec::new())); // unbounded grant — nothing to fence
    };

    // One query for the whole batch: id → org. A failure here must NOT degrade to an
    // empty map — that would read as "no id has a known org", passing every id through
    // the `_ => allowed` arm below and defeating the fence entirely.
    let owning_org: std::collections::HashMap<Uuid, Uuid> = Apps::find()
        .filter(apps::Column::Id.is_in(ids.clone()))
        .all(db)
        .await
        .map_err(|e| {
            tracing::error!("batch scope lookup failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .into_iter()
        .map(|a| (a.id, a.org_id))
        .collect();

    let mut allowed = Vec::with_capacity(ids.len());
    let mut denied = Vec::new();
    for id in ids {
        // An id with no row is passed THROUGH, not denied: the per-id op returns its own
        // "not found", and answering differently here would tell a bounded operator
        // which unknown ids are real.
        match owning_org.get(&id) {
            Some(org_id) if !orgs.contains(org_id) => {
                denied.push(BatchItemResult::failed(id, "App not found.".to_string()));
            }
            _ => allowed.push(id),
        }
    }
    Ok((allowed, denied))
}

/// `POST /api/customer-apps/batch/publish` — publish many apps at once.
pub async fn batch_publish_apps(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    // The saga's side of each move, the console port (custom-apps split C10a).
    State(lifecycle): State<Arc<dyn AppLifecycle>>,
    actor: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Json(req): Json<BatchIdsRequest>,
) -> Result<Json<BatchResponse>, ApiErr> {
    validate_batch(&req.ids)?;
    let db = establish_connection().await.map_err(internal)?;
    // Scope exception #2 — ids come from the body; see `split_by_scope`.
    let (ids, mut results) = split_by_scope(&db, &scope, req.ids)
        .await
        .map_err(|s| api_err(s, "Could not verify grant scope."))?;
    let checks = ConsoleChecks {
        override_reason: req.override_checks.as_ref().map(|o| o.reason.as_str()),
        publish_token: false,
    };
    for id in ids {
        let published = lifecycle.batch_publish(&db, id, &actor, checks).await;
        results.push(match published {
            Ok(_) => BatchItemResult::ok(id),
            Err(e) => BatchItemResult::refused(id, e),
        });
    }
    // One global access-cache invalidation for the whole batch (per-app
    // canonical-dir caches are dropped inside publish_one). Skip when nothing
    // changed.
    if results.iter().any(|r| r.ok) {
        crate::custom_apps_auth::invalidate_access_cache();
    }
    Ok(Json(BatchResponse::from_results(results)))
}

/// `POST /api/customer-apps/batch/promote-latest` — roll many apps forward to
/// their newest build in one call (the bulk "mass promote latest versions"
/// action). Best-effort per id; an app with no builds is reported as a
/// per-item failure.
pub async fn batch_promote_latest_apps(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    // The saga's side of each move, the console port (custom-apps split C10a).
    State(lifecycle): State<Arc<dyn AppLifecycle>>,
    actor: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Json(req): Json<BatchIdsRequest>,
) -> Result<Json<BatchResponse>, ApiErr> {
    validate_batch(&req.ids)?;
    let db = establish_connection().await.map_err(internal)?;
    // Scope exception #2 — ids come from the body; see `split_by_scope`.
    let (ids, mut results) = split_by_scope(&db, &scope, req.ids)
        .await
        .map_err(|s| api_err(s, "Could not verify grant scope."))?;
    let checks = ConsoleChecks {
        override_reason: req.override_checks.as_ref().map(|o| o.reason.as_str()),
        publish_token: false,
    };
    for id in ids {
        let promoted = lifecycle
            .batch_promote_latest(&db, id, &actor, checks)
            .await;
        results.push(match promoted {
            Ok(_) => BatchItemResult::ok(id),
            Err(e) => BatchItemResult::refused(id, e),
        });
    }
    if results.iter().any(|r| r.ok) {
        crate::custom_apps_auth::invalidate_access_cache();
    }
    Ok(Json(BatchResponse::from_results(results)))
}

/// `POST /api/customer-apps/batch/unpublish` — unpublish many apps at once.
pub async fn batch_unpublish_apps(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    State(lifecycle): State<Arc<dyn AppLifecycle>>,
    actor: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Json(req): Json<BatchIdsRequest>,
) -> Result<Json<BatchResponse>, ApiErr> {
    validate_batch(&req.ids)?;
    let db = establish_connection().await.map_err(internal)?;
    // Scope exception #2 — ids come from the body; see `split_by_scope`.
    let (ids, mut results) = split_by_scope(&db, &scope, req.ids)
        .await
        .map_err(|s| api_err(s, "Could not verify grant scope."))?;
    for id in ids {
        results.push(match lifecycle.batch_unpublish(&db, id, &actor).await {
            Ok(_) => BatchItemResult::ok(id),
            Err(e) => BatchItemResult::failed(id, e.message),
        });
    }
    if results.iter().any(|r| r.ok) {
        crate::custom_apps_auth::invalidate_access_cache();
    }
    Ok(Json(BatchResponse::from_results(results)))
}

/// `POST /api/customer-apps/batch/delete` — delete many app registrations at
/// once. POST (not DELETE) because the id set travels in the request body.
pub async fn batch_delete_apps(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    actor: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    // One extractor, so the handler stays within five arguments.
    (State(routes), State(queue)): (
        State<Arc<dyn oxy_custom_apps::custom_domains::DomainRoutes>>,
        State<crate::task_queue::TaskQueueHandle>,
    ),
    Json(req): Json<BatchIdsRequest>,
) -> Result<Json<BatchResponse>, ApiErr> {
    validate_batch(&req.ids)?;
    let db = establish_connection().await.map_err(internal)?;
    // Scope exception #2 — ids come from the body; see `split_by_scope`.
    let (ids, mut results) = split_by_scope(&db, &scope, req.ids)
        .await
        .map_err(|s| api_err(s, "Could not verify grant scope."))?;
    for id in ids {
        results.push(
            match delete_one(&db, queue.as_ref(), id, routes.as_ref()).await {
                Ok(deleted) => {
                    oxy_surface_core::audit::record_best_effort(
                        &db,
                        deleted_entry(&actor, &deleted),
                    )
                    .await;
                    BatchItemResult::ok(id)
                }
                Err(e) => BatchItemResult::failed(id, e.message),
            },
        );
    }
    Ok(Json(BatchResponse::from_results(results)))
}
