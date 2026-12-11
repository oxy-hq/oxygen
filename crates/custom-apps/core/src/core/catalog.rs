//! Catalog apps: an app built once and installed into many orgs
//! (`internal-docs/catalog-apps.md`).
//!
//! Two rows, one build:
//!
//! - The **catalog app** is an ordinary `s3` app in its publisher's org. It
//!   holds the builds, publishes and promotes like any app, and is offered for
//!   install by a `catalog_apps` row.
//! - An **install** is an `apps` row in the installing org with
//!   `source_type = 'catalog'` ([`crate::source::AppSource::Catalog`]). It
//!   carries everything that is the installing org's (its workspace, slug,
//!   visibility, members, grants, usage) and no builds: it serves the catalog
//!   app's, at its own base path and under its own `window.__OXY_APP__`.
//!
//! What an install does not do yet, each refused rather than half-done:
//!
//! - **Publish.** A publish naming an install is refused in admit, just after
//!   authorization (`custom_apps_publish::admit`), so an org Admin cannot
//!   publish over it and a caller with no standing learns nothing.
//! - **Run functions off the route.** A route call (`/fn`) runs the catalog
//!   app's production build as the install
//!   (`env_resolve::resolve_function_environment_cached`), and a function that
//!   declares a data home or a power an admin approves is refused there
//!   (`custom_apps_functions::pipeline::install_gate`). Every other reader (schedules,
//!   webhooks, events, queued jobs) resolves no build for an install
//!   (`env_resolve::resolve_function_environment`): those need the install's
//!   own data homes (an OLTP writer named after the catalog app) and
//!   schedules, which are the next phase.
//!
//! A release reaches an install within the app-resolution cache's TTL (60 s):
//! the install's cached entry carries the catalog app's pointers, read when the
//! entry was filled.

pub mod install_state;

use entity::{apps, catalog_apps};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter,
    QueryOrder,
};
use uuid::Uuid;

use crate::env_resolve::EnvironmentBuilds;
use crate::source::{AppSource, CATALOG_SOURCE_TYPE};

/// The builds a row serves and the app they belong to: the row itself for an
/// `s3` app, the catalog app for an install. Build rows, their stored objects
/// and the asset manifest are all keyed by [`Self::app_id`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServingBuilds {
    pub app_id: Uuid,
    pub environments: EnvironmentBuilds,
}

/// What [`serving_builds`] serves for `app`, given the app's own pointers.
///
/// An `s3` app (and a row whose source does not parse, which serving refuses
/// on its own) serves its own pointers, with no query. An install reads the
/// catalog app's pointers, but only while that app is listed: an install of
/// an app that is not (a row written by hand) serves nothing. An install whose
/// store failed a release serves its pinned build as production
/// ([`install_state`]).
pub async fn serving_builds<C: ConnectionTrait>(
    db: &C,
    app: &apps::Model,
    own: &EnvironmentBuilds,
) -> Result<ServingBuilds, DbErr> {
    let Ok(AppSource::Catalog { catalog_app_id }) = AppSource::from_model(app) else {
        return Ok(ServingBuilds {
            app_id: app.id,
            environments: own.clone(),
        });
    };
    if listing(db, catalog_app_id).await?.is_none() {
        tracing::warn!(
            install = %app.id,
            catalog_app = %catalog_app_id,
            "catalog install names an app that is not listed; serving nothing"
        );
        return Ok(ServingBuilds {
            app_id: catalog_app_id,
            environments: EnvironmentBuilds::default(),
        });
    }
    let mut environments: EnvironmentBuilds =
        crate::environments::fixed_pointers(db, catalog_app_id)
            .await?
            .into();
    if let Some(pinned) = install_state::state_of(db, app.id)
        .await?
        .and_then(|row| row.pinned_build_id)
    {
        environments.production = Some(pinned);
    }
    Ok(ServingBuilds {
        app_id: catalog_app_id,
        environments,
    })
}

/// The build `environment` of `app` serves and the app it belongs to — what a
/// reader that asks one environment at a time (the health endpoint, the
/// manifest read) needs. For an `s3` app this is
/// [`crate::env_resolve::resolve_environment`] and the app itself; for an
/// install, the catalog app's build (no sandbox: an install has none) and the
/// catalog app's id.
pub async fn resolve_serving_environment<C: ConnectionTrait>(
    db: &C,
    app: &apps::Model,
    environment: &oxy_shared::custom_app_environment::AppEnvironment,
) -> Result<(Uuid, crate::env_resolve::ResolvedEnvironment), DbErr> {
    if !crate::source::is_catalog_install(app) {
        let resolved = crate::env_resolve::resolve_environment(db, app, environment).await?;
        return Ok((app.id, resolved));
    }
    let serving = serving_builds(db, app, &EnvironmentBuilds::default()).await?;
    Ok((serving.app_id, serving.environments.resolve(environment)))
}

/// [`serving_builds`] for the installs among `apps`, in two queries however
/// many there are — for list endpoints, which must not pay a query per row.
/// Keyed by install id; an app that is not an install is absent (it serves its
/// own pointers, which the caller already holds). An install of an app that
/// is not listed maps to no builds.
pub async fn serving_environments_batch<C: ConnectionTrait>(
    db: &C,
    apps: &[apps::Model],
) -> Result<std::collections::HashMap<Uuid, EnvironmentBuilds>, DbErr> {
    use std::collections::{HashMap, HashSet};
    let installs: Vec<(Uuid, Uuid)> = apps
        .iter()
        .filter_map(|app| match AppSource::from_model(app) {
            Ok(AppSource::Catalog { catalog_app_id }) => Some((app.id, catalog_app_id)),
            _ => None,
        })
        .collect();
    if installs.is_empty() {
        return Ok(HashMap::new());
    }
    let owners: Vec<Uuid> = installs
        .iter()
        .map(|(_, owner)| *owner)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let listed: HashSet<Uuid> = catalog_apps::Entity::find()
        .filter(catalog_apps::Column::AppId.is_in(owners.iter().copied()))
        .all(db)
        .await?
        .into_iter()
        .map(|row| row.app_id)
        .collect();
    let listed_owners: Vec<Uuid> = owners.into_iter().filter(|o| listed.contains(o)).collect();
    let pointers = crate::environments::fixed_pointers_batch(db, &listed_owners).await?;
    let install_ids: Vec<Uuid> = installs.iter().map(|(install, _)| *install).collect();
    let states = install_state::states_of(db, &install_ids).await?;
    Ok(installs
        .into_iter()
        .map(|(install, owner)| {
            let mut builds = pointers
                .get(&owner)
                .cloned()
                .map(EnvironmentBuilds::from)
                .unwrap_or_default();
            // A pin holds only while the app is listed, as the single read's does.
            if let Some(pinned) = states
                .get(&install)
                .and_then(|row| row.pinned_build_id)
                .filter(|_| listed.contains(&owner))
            {
                builds.production = Some(pinned);
            }
            (install, builds)
        })
        .collect())
}

/// `own` (each app's own pointers, as `load_environment_builds_batch` reads
/// them) with every install's entry replaced by the builds it serves
/// ([`serving_environments_batch`]): what a reader that names a served build,
/// such as a launcher card's `?v=` pin, reads. No query for a page without
/// installs.
pub async fn with_installs_serving<C: ConnectionTrait>(
    db: &C,
    apps: &[apps::Model],
    mut own: std::collections::HashMap<Uuid, EnvironmentBuilds>,
) -> Result<std::collections::HashMap<Uuid, EnvironmentBuilds>, DbErr> {
    own.extend(serving_environments_batch(db, apps).await?);
    Ok(own)
}

/// The `catalog_apps` row of `app_id`, if it is listed.
pub async fn listing<C: ConnectionTrait>(
    db: &C,
    app_id: Uuid,
) -> Result<Option<catalog_apps::Model>, DbErr> {
    catalog_apps::Entity::find_by_id(app_id).one(db).await
}

/// Every install of `catalog_app_id`, oldest first.
pub async fn installs_of<C: ConnectionTrait>(
    db: &C,
    catalog_app_id: Uuid,
) -> Result<Vec<apps::Model>, DbErr> {
    apps::Entity::find()
        .filter(apps::Column::SourceType.eq(CATALOG_SOURCE_TYPE))
        .filter(Expr::cust_with_values(
            "source_config->>'catalog_app_id' = $1",
            [catalog_app_id.to_string()],
        ))
        .order_by_asc(apps::Column::CreatedAt)
        .all(db)
        .await
}

/// Why an app cannot be installed, or cannot be listed or unlisted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CatalogRefusal {
    #[error("no app {0}")]
    NotFound(Uuid),
    #[error(
        "app {0} is not offered for install: list it first (PUT /api/customer-apps/{0}/catalog)"
    )]
    NotListed(Uuid),
    /// Installs serve their catalog app's builds; one serving another
    /// install's would be a chain with no builds at the end.
    #[error(
        "app {0} is itself an install; only an app with builds of its own can be listed or installed"
    )]
    IsInstall(Uuid),
    #[error(
        "app {app} still has {installs} install(s); delete them before unlisting it, or it would stop serving them"
    )]
    HasInstalls { app: Uuid, installs: usize },
}

/// The catalog app an install of `catalog_app_id` would serve: it exists, has
/// builds of its own, and is listed.
pub async fn install_target<C: ConnectionTrait>(
    db: &C,
    catalog_app_id: Uuid,
) -> Result<Result<apps::Model, CatalogRefusal>, DbErr> {
    let Some(app) = apps::Entity::find_by_id(catalog_app_id).one(db).await? else {
        return Ok(Err(CatalogRefusal::NotFound(catalog_app_id)));
    };
    if crate::source::is_catalog_install(&app) {
        return Ok(Err(CatalogRefusal::IsInstall(catalog_app_id)));
    }
    if listing(db, catalog_app_id).await?.is_none() {
        return Ok(Err(CatalogRefusal::NotListed(catalog_app_id)));
    }
    Ok(Ok(app))
}

/// What [`list`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listed {
    /// A new listing.
    Listed(catalog_apps::Model),
    /// It already was; the row is unchanged.
    Already(catalog_apps::Model),
}

/// List `app` for install. Idempotent: listing a listed app changes nothing.
pub async fn list<C: ConnectionTrait>(
    db: &C,
    app: &apps::Model,
    listed_by: Option<Uuid>,
) -> Result<Result<Listed, CatalogRefusal>, DbErr> {
    if crate::source::is_catalog_install(app) {
        return Ok(Err(CatalogRefusal::IsInstall(app.id)));
    }
    if let Some(existing) = listing(db, app.id).await? {
        return Ok(Ok(Listed::Already(existing)));
    }
    let row = catalog_apps::ActiveModel {
        app_id: ActiveValue::Set(app.id),
        listed_by: ActiveValue::Set(listed_by),
        listed_at: ActiveValue::Set(chrono::Utc::now().fixed_offset()),
        is_default: ActiveValue::Set(false),
    }
    .insert(db)
    .await?;
    // An install of an app that was not listed serves nothing, and its cached
    // resolution says so: drop it, so the listing serves it at once.
    crate::cache::invalidate_app_resolution_cache_for_app(app.id);
    Ok(Ok(Listed::Listed(row)))
}

/// Unlist `app_id`. Refused while it has installs, which would otherwise stop
/// being served. `Ok(None)`: it was not listed.
pub async fn unlist<C: ConnectionTrait>(
    db: &C,
    app_id: Uuid,
) -> Result<Result<Option<catalog_apps::Model>, CatalogRefusal>, DbErr> {
    let Some(existing) = listing(db, app_id).await? else {
        return Ok(Ok(None));
    };
    let installs = installs_of(db, app_id).await?.len();
    if installs > 0 {
        return Ok(Err(CatalogRefusal::HasInstalls {
            app: app_id,
            installs,
        }));
    }
    catalog_apps::Entity::delete_by_id(app_id).exec(db).await?;
    crate::cache::invalidate_app_resolution_cache_for_app(app_id);
    Ok(Ok(Some(existing)))
}

/// The error code of a publish that failed to install a catalog app
/// (`oxy-api-custom-apps`' `PublishError::CatalogInstall`), which the
/// functions' pipeline answers with too.
pub const CATALOG_INSTALL_CODE: &str = "catalog_install";
