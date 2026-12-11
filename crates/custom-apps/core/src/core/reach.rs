//! A signed-in viewer's standing on a customer-app surface, resolved against
//! the app's own roles: the half of `ctx.user.reach` that needs
//! [`resolve_app_role`], which sits in this crate, and the viewer's org
//! membership.
//!
//! The other half — the viewer's positions (`held_by`) and the rule
//! (`reach_of`) — is `oxy_surface_core::operating_graph::reach`. Until depth D5 one
//! function here (`reach_for_viewer`) ran both; it named app-core, which this
//! crate no longer depends on. Each surface now composes the two
//! (`oxy_server::custom_apps_launcher_door::gates::reach_of_viewer`,
//! `oxy_server::surface_contexts::world_model::reach_of_viewer`), reading them together
//! in one `tokio::join!` as before, and the operating-graph tests pin that the
//! two compositions agree.
//!
//! Org membership is asked through the kernel's tenancy port
//! (`oxy_shared::domain::tenancy::TenancyMembership`, domain K6), not read from
//! `org_members` here: the surface hands the port in with the connection.

use entity::apps;
use oxy_shared::domain::tenancy::TenancyMembership;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

use crate::auth::resolve_app_role;

/// What [`viewer_standing`] reads through: the connection for the app row and
/// its roles, and the tenancy port for org membership. One value so the
/// surfaces that compose the reach keep their parameter lists as they were.
#[derive(Clone, Copy)]
pub struct StandingReads<'a> {
    pub db: &'a DatabaseConnection,
    pub tenancy: &'a dyn TenancyMembership,
}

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
/// user WITH their credential (`oxy_access::Caller::from_user(..)`,
/// `as_contract()`): its `user_id` is the user's id.
pub async fn viewer_standing(
    reads: StandingReads<'_>,
    org_id: Uuid,
    viewer: &oxy_authz::Caller,
    project_id: Uuid,
    app_id: Option<Uuid>,
) -> ViewerStanding {
    // Two independent facts, read together: this sits on the app-bootstrap
    // path, which is per-viewer and uncached, so a serial chain here is paid
    // on every app load.
    let db = reads.db;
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
        is_member(reads.tenancy, org_id, viewer.user_id),
    );
    ViewerStanding { app_admin, member }
}

/// Whether `user_id` holds a membership in `org_id`, through the port. Fails
/// closed: a lookup that errors is "not a member", as the direct read was.
async fn is_member(tenancy: &dyn TenancyMembership, org_id: Uuid, user_id: Uuid) -> bool {
    match tenancy.member_role(org_id, user_id).await {
        Ok(role) => role.is_some(),
        Err(e) => {
            tracing::warn!(%org_id, %user_id, "reach: org membership lookup failed: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_shared::domain::tenancy::OrgRole;
    use oxy_shared::errors::OxyError;

    /// Answers for exactly one `(org, user)` pair, so a call that swaps the two
    /// ids finds no one.
    struct OneMember {
        org_id: Uuid,
        user_id: Uuid,
    }

    #[async_trait::async_trait]
    impl TenancyMembership for OneMember {
        async fn member_role(
            &self,
            org_id: Uuid,
            user_id: Uuid,
        ) -> Result<Option<OrgRole>, OxyError> {
            Ok((org_id == self.org_id && user_id == self.user_id).then_some(OrgRole::Member))
        }
    }

    struct Unreachable;

    #[async_trait::async_trait]
    impl TenancyMembership for Unreachable {
        async fn member_role(&self, _: Uuid, _: Uuid) -> Result<Option<OrgRole>, OxyError> {
            Err(OxyError::DBError("pool timed out".to_string()))
        }
    }

    #[tokio::test]
    async fn a_member_of_the_org_is_a_member() {
        let (org_id, user_id) = (Uuid::new_v4(), Uuid::new_v4());
        assert!(is_member(&OneMember { org_id, user_id }, org_id, user_id).await);
    }

    #[tokio::test]
    async fn a_member_elsewhere_is_not_one_here() {
        let (org_id, user_id) = (Uuid::new_v4(), Uuid::new_v4());
        let port = OneMember { org_id, user_id };
        assert!(!is_member(&port, Uuid::new_v4(), user_id).await);
        assert!(!is_member(&port, org_id, Uuid::new_v4()).await);
        // Org first, then user: the ids the other way round find no one.
        assert!(!is_member(&port, user_id, org_id).await);
    }

    #[tokio::test]
    async fn a_failed_lookup_fails_closed() {
        let (org_id, user_id) = (Uuid::new_v4(), Uuid::new_v4());
        assert!(!is_member(&Unreachable, org_id, user_id).await);
    }
}
