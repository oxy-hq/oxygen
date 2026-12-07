//! The adapters of the two ports callers outside the publish saga reach it
//! through (custom-apps split C10a):
//!
//! - **The console port** (`oxy_surface_core::app_lifecycle::AppLifecycle`):
//!   its one implementation is the publish group's `Lifecycle`, built here and
//!   handed to the partner console (an `Extension`) and the staff console (the
//!   surface's state).
//! - **The dev seed's port** (`oxy_api_custom_apps::seed::SeedMoves`): each
//!   method forwards to the publish group's `custom_apps_seed_moves`, whose
//!   bodies are the seed's own, moved. It sits at the composition root because
//!   the port is the admin group's and the bodies are the saga's: an adapter in
//!   either would make one name the other.
//!
//! And the publish piece's routes (custom-apps split C10b): its console and
//! publish routes for `oxy_api_custom_apps::routes`, and its public route and
//! role for the public seam.
//!
//! No line here logs, so no Sentry path changes.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_api_custom_apps::seed::{FixtureRelease, SeedMoves};
use oxy_api_custom_apps_publish::custom_apps_seed_moves as seed_moves;
use oxy_custom_apps::publisher::Publisher;
use oxy_shared::errors::OxyError;
use oxy_surface_core::audit::RequestActor;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The saga's side of the console port, for both consoles, its steps run
/// through `custom_apps_publisher`.
pub(crate) fn app_lifecycle() -> Arc<dyn oxy_surface_core::app_lifecycle::AppLifecycle> {
    Arc::new(oxy_api_custom_apps_publish::app_lifecycle::Lifecycle {
        publisher: crate::custom_apps_publisher(),
    })
}

/// The demo seed's moves through the publish saga: the one adapter, over
/// `custom_apps_publisher`. Public so the surface's demo-fixture tests seed
/// through it as `oxy dev seed` does.
pub fn custom_apps_seed_moves() -> Arc<dyn SeedMoves> {
    Arc::new(SagaSeedMoves {
        publisher: crate::custom_apps_publisher(),
    })
}

/// [`SeedMoves`] over the publish saga, its steps run through `publisher`.
pub(crate) struct SagaSeedMoves {
    pub(crate) publisher: Publisher,
}

#[async_trait]
impl SeedMoves for SagaSeedMoves {
    async fn point_live(
        &self,
        conn: &DatabaseConnection,
        app_id: Uuid,
        build_pk: Uuid,
    ) -> Result<(), OxyError> {
        seed_moves::point_live((conn, &self.publisher), app_id, build_pk).await
    }

    async fn publish_release(
        &self,
        db: &DatabaseConnection,
        actor: &RequestActor,
        release: FixtureRelease<'_>,
    ) -> Result<(), String> {
        let org = (release.org_id, release.workspace_id);
        let bundle = (release.app_slug, release.build_id, release.tarball);
        seed_moves::publish_release((db, &self.publisher), actor, org, bundle).await
    }

    async fn promote_release(
        &self,
        db: &DatabaseConnection,
        actor: &RequestActor,
        app_id: Uuid,
        release: (&str, Option<Uuid>),
    ) -> Result<(), String> {
        seed_moves::promote_release((db, &self.publisher), actor, app_id, release).await
    }
}

/// The publish saga's routes (`oxy-api-custom-apps-publish`, custom-apps
/// split C10b), for `oxy_api_custom_apps::routes` to mount in its
/// `/customer-apps` nest: promote, rollback and the trusted-publisher config
/// inside its guard stack, `POST /publish` after it, over `publisher` (the
/// state's own, so a tree and its publish routes run one saga), lifted into
/// the tree's state. Public so a sibling surface's tests mount them as served.
pub fn custom_apps_publish_routes(
    publisher: oxy_custom_apps::publisher::Publisher,
) -> oxy_api_custom_apps::PublishRoutes {
    oxy_api_custom_apps::PublishRoutes {
        console: oxy_api_custom_apps_publish::console_routes(publisher.clone()).with_state(()),
        after_guard: oxy_api_custom_apps_publish::after_guard_routes(publisher).with_state(()),
    }
}

/// The publish saga's public route, the OIDC exchange, and its role, as the
/// public seam mounts them beside `oxy_api_custom_apps::public_routes`
/// (custom-apps split C10b): the doors a sibling surface's tests build the
/// same tree through.
pub fn custom_apps_publish_public_routes() -> axum::Router {
    oxy_api_custom_apps_publish::public_routes()
}

/// See [`custom_apps_publish_public_routes`].
pub fn custom_apps_publish_public_route_roles() -> &'static [oxy_shared::fleet_role::RouteRoleDecl]
{
    oxy_api_custom_apps_publish::public_route_roles()
}
