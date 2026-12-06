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
//! No line here logs, so no Sentry path changes.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_api_custom_apps::custom_apps_seed_moves as seed_moves;
use oxy_api_custom_apps::seed::{FixtureRelease, SeedMoves};
use oxy_custom_apps::publisher::Publisher;
use oxy_shared::errors::OxyError;
use oxy_surface_core::audit::RequestActor;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The saga's side of the console port, for both consoles, its steps run
/// through `custom_apps_publisher`.
pub(crate) fn app_lifecycle() -> Arc<dyn oxy_surface_core::app_lifecycle::AppLifecycle> {
    Arc::new(oxy_api_custom_apps::app_lifecycle::Lifecycle {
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
