//! Who asks a build-checks route: the request's user, and the publish token it
//! rode in on when it rode one.
//!
//! The same pair as `oxy-api-custom-apps`' `admin::apps::environment_scope::Caller`
//! (a sibling surface, so not named from here, domain CA3). Its one decision,
//! [`Caller::has_reach`], is not restated: both ask
//! `oxy_custom_apps::non_production::may_read_non_production`, the rule's one
//! statement.

use entity::apps;
use oxy_auth::types::{AppPublishTokenAuth, AuthenticatedUser};
use oxy_custom_apps::non_production::may_read_non_production;
use sea_orm::DatabaseConnection;

/// Who asks: the caller, and the publish token the request rode in on when it
/// rode one.
pub(crate) struct Caller<'a> {
    pub user: &'a AuthenticatedUser,
    pub marker: Option<&'a AppPublishTokenAuth>,
}

impl<'a> Caller<'a> {
    pub(crate) fn new(
        user: &'a AuthenticatedUser,
        marker: Option<&'a axum::Extension<AppPublishTokenAuth>>,
    ) -> Self {
        Self {
            user,
            marker: marker.map(|axum::Extension(marker)| marker),
        }
    }

    /// Whether this caller may read `app`'s non-production rows: never a
    /// publish token, otherwise whoever oxy-authz lets open the app's
    /// non-production environments (`Action::AppNonProduction`).
    pub(crate) async fn has_reach(&self, db: &DatabaseConnection, app: &apps::Model) -> bool {
        let caller = oxy_server_authz::Caller::from_user(self.user);
        may_read_non_production(db, &caller, self.marker.is_some(), app).await
    }
}
