//! The adapters of the two ports callers outside the publish saga reach it
//! through (custom-apps split C10a):
//!
//! - **The console port** (`oxy_surface_core::app_lifecycle::AppLifecycle`):
//!   its one implementation is the publish group's `Lifecycle`, built here and
//!   handed to the partner console (an `Extension`) and the staff console (the
//!   surface's state).
//! - **The dev seed's port** (`oxy_custom_apps_seed::SeedMoves`): each
//!   method forwards to the publish group's `custom_apps_seed_moves`, whose
//!   bodies are the seed's own, moved. It sits at the composition root because
//!   the port is the seed's (`oxy-custom-apps-seed`, custom-apps split C11c)
//!   and the bodies are the saga's: an adapter in either would make one name
//!   the other.
//!
//! And the publish piece's routes (custom-apps split C10b): its console and
//! publish routes for `oxy_api_custom_apps::routes`, and its public route and
//! role for the public seam.
//!
//! And the console's port onto the function host (custom-apps split
//! C8-prep), so the admin console names no part of the host: the app-data
//! browser's (`oxy_api_custom_apps_operate::data::AppDataStores`, custom-apps
//! split C11b), whose
//! one implementation, [`OltpAppDataStores`], forwards to the host's
//! `oltp_connection::admitted_home` and `host::writer_connection`, so the browser
//! decides and connects an environment's store as a function run does.
//!
//! And the launcher's port onto the console's app verdicts (custom-apps split
//! C11 prep): `oxy_custom_apps::verdicts::AppVerdicts`, whose one
//! implementation, [`ConsoleAppVerdicts`], forwards to the console's evaluator
//! (`oxy_api_custom_apps::admin::apps::verdict::verdicts_for`). The evaluator
//! holds a process-wide cache and evaluation cap, so it has one owner, and
//! the launcher asks it here rather than copying it.
//!
//! And the console routes siblings hand into the console's guard stack
//! ([`custom_apps_console_routes`]): the serve surface's live tail and outbox,
//! and the notifications surface's "Test notifications".
//!
//! No line here logs, so no Sentry path changes.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_api_custom_apps_functions::custom_apps_functions::host;
use oxy_api_custom_apps_functions::custom_apps_functions::oltp_connection::{
    self, AdmittedHomeError,
};
use oxy_api_custom_apps_operate::data::{AppDataStores, HomeReadError};
use oxy_api_custom_apps_publish::custom_apps_seed_moves as seed_moves;
use oxy_custom_apps::publisher::Publisher;
use oxy_custom_apps_runtime::env_policy::{EnvBranchHomes, OltpHome};
use oxy_custom_apps_seed::{FixtureRelease, SeedMoves};
use oxy_oltp::resolver::WriterConnection;
use oxy_shared::errors::OxyError;
use oxy_surface_core::audit::RequestActor;
use oxy_surface_core::custom_app_environment::AppEnvironment;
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

/// The app-data browser's port over the function host: the one adapter, over
/// this binary's env-branch homes (`custom_apps_env_branch_homes`).
pub(crate) fn app_data_stores() -> Arc<dyn AppDataStores> {
    Arc::new(OltpAppDataStores {
        homes: crate::custom_apps_environment_seams::custom_apps_env_branch_homes(),
    })
}

/// The launcher's verdict port over the console's evaluator: the one adapter.
pub(crate) fn app_verdicts() -> Arc<dyn oxy_custom_apps::verdicts::AppVerdicts> {
    Arc::new(ConsoleAppVerdicts)
}

/// [`oxy_custom_apps::verdicts::AppVerdicts`] over the console's evaluator
/// (`admin::apps::verdict`), the same one its `/customer-apps` list rows and
/// `GET /customer-apps/fleet-health` answer from.
pub(crate) struct ConsoleAppVerdicts;

#[async_trait]
impl oxy_custom_apps::verdicts::AppVerdicts for ConsoleAppVerdicts {
    async fn verdicts_for(
        &self,
        apps: &[oxy_custom_apps::verdicts::AppRef],
    ) -> std::collections::HashMap<Uuid, oxy_custom_apps::verdicts::ListVerdict> {
        oxy_api_custom_apps::admin::apps::verdict::verdicts_for(apps).await
    }
}

/// The console routes sibling surfaces hand into `oxy_api_custom_apps::routes`,
/// merged there inside the console's guard stack (`/customer-apps`), where each
/// always was: the serve surface's live tail and outbox (custom-apps split C7),
/// the notifications surface's "Test notifications" (notifications contracts
/// PR4), which reads which build is live through the custom-apps `LiveBuilds`
/// port and queues its delivery on [`crate::runtime_host::run_queue`], and the
/// operate surface's read-backs, Run now, app-data browser, data flow and OLTP
/// change stream (custom-apps split C11b), over its own state built from `state`.
pub fn custom_apps_console_routes<S>(state: &crate::app_state::AppState) -> axum::Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    oxy_api_custom_apps_serve::console_routes()
        .merge(oxy_api_notifications::console_test::console_routes(
            crate::custom_apps_contract_ports::live_builds(),
            crate::runtime_host::run_queue(),
        ))
        .merge(
            oxy_api_custom_apps_operate::console_routes(crate::custom_apps_operate_state(state))
                .with_state(()),
        )
}

/// [`AppDataStores`] over the function host's `oltp_connection`: the home is
/// the function gate's (planes, then the OLTP home, a sandbox's own branch read
/// through `homes`), the connection the one `ctx.oltp` opens.
pub(crate) struct OltpAppDataStores {
    pub(crate) homes: Arc<dyn EnvBranchHomes>,
}

#[async_trait]
impl AppDataStores for OltpAppDataStores {
    async fn oltp_home(
        &self,
        db: &DatabaseConnection,
        app: &entity::apps::Model,
        environment: &AppEnvironment,
    ) -> Result<Result<OltpHome, String>, HomeReadError> {
        oltp_connection::admitted_home((db, &*self.homes), app, environment)
            .await
            .map_err(|e| match e {
                AdmittedHomeError::Planes(e) => HomeReadError::Planes(e),
                AdmittedHomeError::Home(e) => HomeReadError::Home(e),
            })
    }

    async fn writer_connection(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        writer: &str,
        home: &OltpHome,
    ) -> Result<WriterConnection, String> {
        host::writer_connection(db, org_id, writer, home).await
    }
}
