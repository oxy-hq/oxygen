//! Who may preview a workspace's branch: the [`WorkspacePreviewer`] decision
//! over the request's extensions.
//!
//! It reads nothing of the request but its extensions, so it takes them rather
//! than axum's `Parts`: `role_guards::may_preview` (the `Parts` form) and the
//! enforcement port's `may_preview` both delegate here. Moved out of
//! `role_guards.rs` with its body unchanged (C3a, 2026-11-28).
//!
//! [`WorkspacePreviewer`]: crate::role_guards::WorkspacePreviewer

use axum::http::Extensions;
use contracts_authz::Enforce;
use entity::platform_db::PlatformDb;
use oxy_shared::errors::OxyError;

/// `existing_allow` is the shipped staff door — what the `/admin` console grants
/// today (`OXY_OWNER` or a platform-grant row, any role). The ring then subtracts
/// what that door is too coarse to see: an App Operator (apps and nothing else)
/// and a grant whose scope does not reach this org. A workspace with no org has
/// no tenant to be staff *in*, so it is never previewable.
pub async fn may_preview_in(
    extensions: &mut Extensions,
    platform: &dyn PlatformDb<Error = OxyError>,
) -> bool {
    let Some(ws) = extensions.get::<entity::workspaces::Model>().cloned() else {
        return false;
    };
    let Some(org_id) = ws.org_id else {
        return false;
    };
    let Some(caller) = crate::Caller::from_extensions(extensions) else {
        return false;
    };
    // No database, no standing we can vouch for: previews fail closed.
    let Ok(db) = crate::platform_db::connect(platform).await else {
        return false;
    };
    may_preview_with(&db, extensions, ws.id, org_id, &caller).await
}

/// [`may_preview_in`] over a connection already open: what the enforcement port's
/// `may_preview` delegates to. The same decision, the same fail-closed answers.
pub async fn may_preview_on(db: &sea_orm::DatabaseConnection, extensions: &mut Extensions) -> bool {
    let Some(ws) = extensions.get::<entity::workspaces::Model>().cloned() else {
        return false;
    };
    let Some(org_id) = ws.org_id else {
        return false;
    };
    let Some(caller) = crate::Caller::from_extensions(extensions) else {
        return false;
    };
    may_preview_with(db, extensions, ws.id, org_id, &caller).await
}

async fn may_preview_with(
    db: &sea_orm::DatabaseConnection,
    extensions: &mut Extensions,
    workspace_id: uuid::Uuid,
    org_id: uuid::Uuid,
    caller: &crate::Caller,
) -> bool {
    let legacy = crate::globals::platform_standing(db, caller)
        .await
        .is_staff();
    let ask = Enforce {
        label: "guard.workspace_previewer",
        action: crate::Action::WorkspacePreview,
        resource: crate::Resource::workspace(workspace_id, org_id),
        existing_allow: legacy,
    };
    match crate::request_facts_with(db, extensions).await {
        Some(facts) => crate::enforce(
            ask.label,
            &facts,
            ask.action,
            &ask.resource,
            ask.existing_allow,
        ),
        None => ask.existing_allow,
    }
}
