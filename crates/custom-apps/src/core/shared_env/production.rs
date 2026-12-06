//! The half of the `shared` rule that reads production: the build production
//! serves, for the runtime overlay ([`effective_shared_env`]) and the publish
//! gate (`check_publish`, publish's in `oxy-api-custom-apps`).
//!
//! "The build production serves" is `EnvironmentBuilds::resolve(Production)`,
//! never `resolve_for_functions`: the latter falls back to staging's build for
//! an app never promoted, which would let a staging build agree with itself.
//!
//! Moved from `oxy-api-custom-apps`' `custom_apps_secrets::shared_env` (the
//! publish group) in custom-apps split C10b-prep: the function runtime reads
//! the overlay, and the publish crate cut next must not be what it reads.

use std::collections::BTreeSet;

use entity::{app_builds, apps};
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use serde_json::Value;

use super::{effective_shared, shared_env_keys};

/// The build production serves; `None` for an app never promoted.
pub async fn production_build(
    db: &DatabaseConnection,
    app: &apps::Model,
) -> Result<Option<app_builds::Model>, DbErr> {
    let builds = crate::env_resolve::load_environment_builds(db, app).await?;
    let Some(build_id) = builds.resolve(&AppEnvironment::Production).build_id else {
        return Ok(None);
    };
    app_builds::Entity::find_by_id(build_id).one(db).await
}

/// The keys a run of `app` in `environment` may read from production through
/// `ctx.env`'s shared fallback: [`effective_shared`] of the running build's
/// manifest and production's. Empty in production, and — failing closed — when
/// production's build cannot be read.
pub async fn effective_shared_env(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
    running_manifest: Option<&Value>,
) -> BTreeSet<String> {
    if *environment == AppEnvironment::Production || shared_env_keys(running_manifest).is_empty() {
        return BTreeSet::new();
    }
    match production_build(db, app).await {
        Ok(build) => effective_shared(
            running_manifest,
            build.as_ref().and_then(|b| b.manifest_json.as_ref()),
        ),
        Err(e) => {
            tracing::warn!(app_id = %app.id, "production build lookup failed; nothing is shared: {e}");
            BTreeSet::new()
        }
    }
}
