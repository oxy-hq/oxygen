//! Decision builds past retention, after each publish (as a custom app's `gc_builds`).
//!
//! A run opens the build its environment serves when it is claimed
//! ([`crate::decision::locate`]) and pins only the module's hash, never a build id, so a
//! build matters while an environment serves it, and as a promote target (a rollback names
//! one). Kept: the newest `keep` builds by publish time, plus any older build an environment
//! serves. Row first, then the bytes: the environment's foreign key
//! (`ON DELETE RESTRICT`) refuses the row of a build a concurrent promote just pointed at,
//! and its bytes are then never touched; a failed byte delete only leaves an orphan in the
//! build store, never a row naming missing bytes.

use entity::{decision_builds, decision_environments};
use oxy_surface_core::decision_ports::DecisionApps;
use sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, ModelTrait, QueryFilter, QueryOrder,
};
use uuid::Uuid;

use crate::decision::builds::store_key;

/// Delete the rows of decision `name`'s builds past the newest `keep` that no environment
/// serves; the build ids whose rows went.
pub async fn prune(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    name: &str,
    keep: u32,
) -> Result<Vec<String>, DbErr> {
    let served: Vec<Uuid> = decision_environments::Entity::find()
        .filter(decision_environments::Column::WorkspaceId.eq(workspace_id))
        .filter(decision_environments::Column::DecisionName.eq(name))
        .all(db)
        .await?
        .into_iter()
        .map(|e| e.build_id)
        .collect();
    let builds = decision_builds::Entity::find()
        .filter(decision_builds::Column::WorkspaceId.eq(workspace_id))
        .filter(decision_builds::Column::DecisionName.eq(name))
        .order_by_desc(decision_builds::Column::CreatedAt)
        .order_by_desc(decision_builds::Column::Id)
        .all(db)
        .await?;
    let mut gone = Vec::new();
    for build in builds.into_iter().skip(keep as usize) {
        if served.contains(&build.id) {
            continue;
        }
        let build_id = build.build_id.clone();
        match build.delete(db).await {
            Ok(_) => gone.push(build_id),
            // An environment pointed at it since the read: the foreign key keeps it.
            Err(e) => tracing::warn!(%workspace_id, decision = name, build = %build_id,
                error = %e, "decision build retention: row kept"),
        }
    }
    Ok(gone)
}

/// [`prune`], then each removed build's module from the build store. Best effort: a
/// publish never fails on it.
pub async fn prune_with_bytes(
    db: &DatabaseConnection,
    apps: &dyn DecisionApps,
    workspace_id: Uuid,
    name: &str,
    keep: u32,
) {
    let gone = match prune(db, workspace_id, name, keep).await {
        Ok(gone) => gone,
        Err(e) => {
            tracing::warn!(%workspace_id, decision = name, error = %e,
                "decision build retention failed; retried at the next publish");
            return;
        }
    };
    let owner = store_key(workspace_id, name);
    for build_id in &gone {
        if let Err(e) = apps.delete_build(owner, build_id).await {
            // The row is gone, so this log line is the only record of the orphan.
            tracing::warn!(%workspace_id, decision = name, build = %build_id, %owner,
                error = %e, "decision build retention: module left in the build store");
        }
    }
    if !gone.is_empty() {
        tracing::info!(%workspace_id, decision = name, removed = gone.len(), kept = keep,
            "decision build retention: removed builds past the newest kept");
    }
}
