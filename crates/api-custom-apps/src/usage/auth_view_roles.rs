//! [`ViewRoles`] over the access chain: the one implementation of the port the
//! custom-app usage drain reads a viewer's roles through. Here so
//! `oxy_custom_apps::usage_queue` names nothing of `auth` (CA split B1).

use async_trait::async_trait;
use oxy_custom_apps::usage_queue::ViewRoles;

/// Resolves the roles with `oxy_custom_apps::auth::resolve_view_roles`.
#[derive(Default, Clone, Copy)]
pub struct AuthViewRoles;

#[async_trait]
impl ViewRoles for AuthViewRoles {
    async fn view_roles(
        &self,
        db: &sea_orm::DatabaseConnection,
        app: &entity::apps::Model,
        caller: &oxy_authz::Caller,
    ) -> (Option<String>, Option<String>) {
        oxy_custom_apps::auth::resolve_view_roles(db, app, caller).await
    }
}
