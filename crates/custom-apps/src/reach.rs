//! A signed-in viewer's standing on a customer-app surface, resolved against
//! the app's own roles: the half of `ctx.user.reach` that needs
//! [`resolve_app_role`] / [`resolve_org_role`], which sit in this crate.
//!
//! The other half — the viewer's positions (`held_by`) and the rule
//! (`reach_of`) — is `oxy_app_core::operating_graph::reach`. Until depth D5 one
//! function here (`reach_for_viewer`) ran both; it named app-core, which this
//! crate no longer depends on. Each surface now composes the two
//! (`oxy_api_custom_apps::custom_apps_gates::reach_of_viewer`,
//! `oxy_api_world_model::customer_app::reach_of_viewer`), reading them together
//! in one `tokio::join!` as before, and the operating-graph tests pin that the
//! two compositions agree.

use entity::apps;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

use crate::auth::{resolve_app_role, resolve_org_role};

/// What the viewer is on this surface, as `reach_of`'s caller wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewerStanding {
    /// An admin of the app the surface names. `false` when it names none.
    pub app_admin: bool,
    /// A member of the org.
    pub member: bool,
}

/// The viewer's standing: app-admin standing resolved only when the surface
/// names its app. Every lookup fails closed to `false` — a blip must not widen
/// what a screen shows or a query returns.
///
/// `viewer` is the request's caller, built by the surface from the signed-in
/// user WITH their credential (`oxy_server_authz::Caller::from_user(..)`,
/// `as_contract()`): its `user_id` is the user's id.
pub async fn viewer_standing(
    db: &DatabaseConnection,
    org_id: Uuid,
    viewer: &contracts_authz::Caller,
    project_id: Uuid,
    app_id: Option<Uuid>,
) -> ViewerStanding {
    // Two independent facts, read together: this sits on the app-bootstrap
    // path, which is per-viewer and uncached, so a serial chain here is paid
    // on every app load.
    let (app_admin, member) = tokio::join!(
        async {
            let Some(id) = app_id else { return false };
            let app = apps::Entity::find_by_id(id)
                .filter(apps::Column::ProjectId.eq(project_id))
                .one(db)
                .await
                .ok()
                .flatten();
            match app {
                Some(app) => {
                    // The user WITH their credential: an API token's grants and
                    // standing flags decide app-admin here as everywhere else.
                    resolve_app_role(db, viewer, &app).await.ok().flatten() == Some("admin")
                }
                None => false,
            }
        },
        async {
            resolve_org_role(db, viewer.user_id, org_id)
                .await
                .map(|role| role.is_some())
                .unwrap_or(false)
        },
    );
    ViewerStanding { app_admin, member }
}
