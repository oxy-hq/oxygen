//! `GET /admin/apps/{id}/builds`: newest-first build history.

use std::collections::HashMap;

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use entity::prelude::{AppBuilds, Apps};
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

use crate::admin::apps::dto::*;

// `pub`: the extracted `oxy-api-partner-console` surface publishes/unpublishes a
// client's app through these.
// `pub`, beside `publish_one`: whoever calls it says who records the audit row.

/// `GET /api/customer-apps/{id}/builds` — newest-first build history. Empty
/// for an app that has never been published via `oxyc publish`.
pub async fn list_builds(Path(id): Path<Uuid>) -> Result<Json<BuildHistoryResponse>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("list_builds DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let app = Apps::find_by_id(id)
        .one(&db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let builds = AppBuilds::find()
        .filter(entity::app_builds::Column::AppId.eq(id))
        .order_by_desc(entity::app_builds::Column::CreatedAt)
        .all(&db)
        .await
        .map_err(|e| {
            tracing::error!("list_builds query failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    let emails = publisher_emails(&db, &builds, app.last_promoted_by).await?;
    let serving = crate::custom_apps_environments::fixed_pointers(&db, id)
        .await
        .map_err(|e| {
            tracing::error!("list_builds environment lookup failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    let builds_out = summarize(builds, &serving, &emails);
    Ok(Json(BuildHistoryResponse {
        builds: builds_out,
        promoted_by_email: app
            .last_promoted_by
            .and_then(|uid| emails.get(&uid).cloned()),
        promoted_at: app.last_promoted_at.map(|t| t.to_rfc3339()),
    }))
}

/// Resolve emails in a single query for the "who deployed" column: each
/// build's original publisher + whoever last promoted (made live). Missing
/// ids (legacy/NULL) simply render without an email.
async fn publisher_emails(
    db: &sea_orm::DatabaseConnection,
    builds: &[entity::app_builds::Model],
    promoter: Option<Uuid>,
) -> Result<HashMap<Uuid, String>, StatusCode> {
    let mut publisher_ids: Vec<Uuid> = builds.iter().filter_map(|b| b.published_by).collect();
    publisher_ids.extend(promoter);
    if publisher_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let users = entity::prelude::Users::find()
        .filter(entity::users::Column::Id.is_in(publisher_ids))
        .all(db)
        .await
        .map_err(|e| {
            tracing::error!("list_builds publisher lookup failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    Ok(users
        .into_iter()
        .map(|u| (u.id, u.label().to_string()))
        .collect())
}

fn summarize(
    builds: Vec<entity::app_builds::Model>,
    serving: &crate::custom_apps_environments::FixedPointers,
    emails: &HashMap<Uuid, String>,
) -> Vec<BuildSummary> {
    builds
        .into_iter()
        .map(|b| BuildSummary {
            is_draft: serving.staging == Some(b.id),
            is_published: serving.production == Some(b.id),
            published_by_email: b.published_by.and_then(|uid| emails.get(&uid).cloned()),
            published_via: b.published_via,
            id: b.id,
            build_id: b.build_id,
            created_at: b.created_at.to_rfc3339(),
            source_repo: b.source_repo,
            commit_sha: b.commit_sha,
            source_branch: b.source_branch,
            validation_status: b.validation_status,
            validation_detail: b.validation_detail,
            published_to: b.published_to,
        })
        .collect()
}
