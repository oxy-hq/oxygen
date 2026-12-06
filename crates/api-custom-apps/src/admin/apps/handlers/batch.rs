//! Batch endpoints: ids travel in the request body, so each one fences them itself
//! through [`split_by_scope`].

use axum::Json;
use axum::http::StatusCode;
use entity::apps;
use entity::prelude::Apps;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;

// `pub`: the extracted `oxy-api-partner-console` surface publishes/unpublishes a
// client's app through these.
use crate::custom_apps_console_moves::{promote_latest_one, publish_one_asking, unpublish_one};
// `pub`, beside `publish_one`: whoever calls it says who records the audit row.
use crate::custom_apps_promote::MoveChecks;
use crate::custom_apps_promote::audit::deleted_entry;
use oxy_custom_apps::promotion::AuditedBy;

// refuses with — the coded `409` for a build a sandbox agent token published,
// not its bare status. The partner console takes it from here, the one module
// of this crate it already promotes through.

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
    // What each move runs its steps through (domain CA3).
    axum::extract::State(publisher): axum::extract::State<oxy_custom_apps::publisher::Publisher>,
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
    let checks = MoveChecks {
        override_checks: req.override_checks.as_ref(),
        publish_token: false,
    };
    for id in ids {
        let published =
            publish_one_asking((&db, &publisher), id, &actor, AuditedBy::Move, checks).await;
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
    // What each move runs its steps through (domain CA3).
    axum::extract::State(publisher): axum::extract::State<oxy_custom_apps::publisher::Publisher>,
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
    let checks = MoveChecks {
        override_checks: req.override_checks.as_ref(),
        publish_token: false,
    };
    for id in ids {
        let promoted =
            promote_latest_one((&db, &publisher), id, &actor, AuditedBy::Move, checks).await;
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
        results.push(
            match unpublish_one(&db, id, &actor, AuditedBy::Move).await {
                Ok(_) => BatchItemResult::ok(id),
                Err(e) => BatchItemResult::failed(id, e.message),
            },
        );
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
    Json(req): Json<BatchIdsRequest>,
) -> Result<Json<BatchResponse>, ApiErr> {
    validate_batch(&req.ids)?;
    let db = establish_connection().await.map_err(internal)?;
    // Scope exception #2 — ids come from the body; see `split_by_scope`.
    let (ids, mut results) = split_by_scope(&db, &scope, req.ids)
        .await
        .map_err(|s| api_err(s, "Could not verify grant scope."))?;
    for id in ids {
        results.push(match delete_one(&db, id).await {
            Ok(deleted) => {
                oxy_surface_core::audit::record_best_effort(&db, deleted_entry(&actor, &deleted))
                    .await;
                BatchItemResult::ok(id)
            }
            Err(e) => BatchItemResult::failed(id, e.message),
        });
    }
    Ok(Json(BatchResponse::from_results(results)))
}
