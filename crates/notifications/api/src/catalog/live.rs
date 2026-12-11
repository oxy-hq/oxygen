//! An app's catalogue as its live build declares it.
//!
//! "Live" is the build production's functions run
//! (`EnvironmentBuilds::production_runs`): production's build, or a
//! never-promoted app's staging build. That is the build whose `ctx.notify` calls are
//! being sent, so it is the one that describes them. Which build that is, is
//! the custom-apps domain's answer, asked through its `LiveBuilds` port
//! ([`LiveBuildsPort`], which `oxy-server` hands in). The manifest is read from
//! Oxy's database (`app_builds.manifest_json`) — config, never the bundle or a
//! working copy.

use std::collections::HashMap;
use std::sync::Arc;

use entity::{app_builds, apps, notification_sends};
use oxy_custom_apps_contracts::live_builds::LiveBuilds;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QuerySelect};
use serde_json::Value;
use uuid::Uuid;

use super::parse;
use super::platform::oxygen;
use super::source::{KindInfo, SourceCatalogue};

/// The custom-apps domain's `LiveBuilds` port, as this surface holds it: which
/// build production runs, per app, answered with the database's own error.
/// `oxy-server`'s one implementation, handed in as router state, a router
/// `Extension`, the delivery task's dependency and the inline transport's.
pub type LiveBuildsPort = Arc<dyn LiveBuilds<DatabaseConnection, Error = DbErr>>;

/// Oxy's database and the [`LiveBuildsPort`] together: what a function that
/// reads an app's live catalogue among its other reads takes, as one argument.
#[derive(Clone, Copy)]
pub struct CatalogReads<'a> {
    pub db: &'a DatabaseConnection,
    pub live: &'a LiveBuildsPort,
}

/// The catalogue a manifest declares, with the kinds its functions may send.
pub fn from_manifest(manifest: Option<&Value>) -> SourceCatalogue {
    SourceCatalogue::app(parse::catalogue(manifest), parse::declared_kinds(manifest))
}

/// The build production runs for `app`, if any.
pub async fn live_build(
    db: &DatabaseConnection,
    live: &LiveBuildsPort,
    app: &apps::Model,
) -> Result<Option<Uuid>, DbErr> {
    Ok(live
        .live_builds(db, std::slice::from_ref(&app.id))
        .await?
        .remove(&app.id)
        .flatten())
}

/// `app`'s live catalogue. An app with no live build has an empty one.
pub async fn load(
    db: &DatabaseConnection,
    live: &LiveBuildsPort,
    app: &apps::Model,
) -> Result<SourceCatalogue, DbErr> {
    let mut all = load_many(db, live, std::slice::from_ref(app)).await?;
    Ok(all.remove(&app.id).unwrap_or_else(|| from_manifest(None)))
}

/// The live catalogue of each of `apps`, reading every manifest in one query.
/// Each app's live build is the `LiveBuilds` port's answer, asked once for all
/// of them (one read of every app's environments and one of the
/// never-promoted apps' staging marks).
pub async fn load_many(
    db: &DatabaseConnection,
    live: &LiveBuildsPort,
    apps: &[apps::Model],
) -> Result<HashMap<Uuid, SourceCatalogue>, DbErr> {
    let ids: Vec<Uuid> = apps.iter().map(|a| a.id).collect();
    let live_builds = live.live_builds(db, &ids).await?;
    let mut build_of: HashMap<Uuid, Uuid> = HashMap::new();
    for app in apps {
        if let Some(build) = live_builds.get(&app.id).copied().flatten() {
            build_of.insert(build, app.id);
        }
    }
    let manifests: Vec<(Uuid, Option<Value>)> = if build_of.is_empty() {
        Vec::new()
    } else {
        app_builds::Entity::find()
            .select_only()
            .column(app_builds::Column::Id)
            .column(app_builds::Column::ManifestJson)
            .filter(app_builds::Column::Id.is_in(build_of.keys().copied()))
            .into_tuple()
            .all(db)
            .await?
    };
    let mut out: HashMap<Uuid, SourceCatalogue> =
        apps.iter().map(|a| (a.id, from_manifest(None))).collect();
    for (build, manifest) in manifests {
        if let Some(app) = build_of.get(&build) {
            out.insert(*app, from_manifest(manifest.as_ref()));
        }
    }
    Ok(out)
}

/// What a send's kind is, by the catalogue it is read against today: the
/// app's live build, or Oxygen's own. An app that no longer exists has an
/// empty catalogue — its kinds land in `general`.
pub async fn describe_send(
    db: &DatabaseConnection,
    live: &LiveBuildsPort,
    send: &notification_sends::Model,
) -> Result<KindInfo, DbErr> {
    let Some(app_id) = send.app_id else {
        return Ok(oxygen().describe(&send.kind));
    };
    let catalogue = match apps::Entity::find_by_id(app_id).one(db).await? {
        Some(app) => load(db, live, &app).await?,
        None => from_manifest(None),
    };
    Ok(catalogue.describe(&send.kind))
}
