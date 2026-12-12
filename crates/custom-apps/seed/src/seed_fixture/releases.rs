//! The fixture's release history, made by the real code paths, in the seed
//! process: five channel publishes (`publish_to`, which admits, inflates,
//! validates, stores, records the build and its functions, moves staging and
//! reconciles staging's schedules), each followed by the publish audit row the
//! HTTP handler writes, and four promotes through the plan routes' own act
//! (`custom_apps_promote::act::promote`: plan, blockers, the one production
//! function, production's schedule reconcile, the audit row).
//!
//! The actor is the seeded App Operator — publish resolves an unscoped
//! operator as staff. Sequence: r1, r2, r3 and r4 each published and promoted;
//! r5 published to staging only. Production ends on r4, the bad release.

use entity::{app_builds, organizations};
use oxy_authz::AuthenticatedUser;
use oxy_surface_core::audit::RequestActor;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

use super::bundle::Release;
use super::calendar::LIVE;
use super::{APP_SLUG, FixtureError};
use crate::seed::{FixtureRelease, SeedMoves};

/// Publish every release and promote the first [`LIVE`]; the `app_builds.id`
/// of each, in release order. The publishes and promotes are the saga's,
/// reached through the seed's port (`SeedMoves`, custom-apps split C10a).
pub async fn run(
    (db, moves): (&DatabaseConnection, &dyn SeedMoves),
    operator: &AuthenticatedUser,
    org: &organizations::Model,
    workspace_id: Uuid,
    app_id: Uuid,
    releases: &[Release],
) -> Result<Vec<Uuid>, FixtureError> {
    let actor = RequestActor::session(operator.clone());
    let mut builds = Vec::with_capacity(releases.len());
    let mut production: Option<Uuid> = None;
    for release in releases {
        let input = input(org, workspace_id, release);
        moves
            .publish_release(db, &actor, input)
            .await
            .map_err(|e| FixtureError::step(format!("publish {}", release.label()), e))?;
        let build = build_pk(db, app_id, &release.build_id).await?;
        builds.push(build);
        if release.index > LIVE {
            continue;
        }
        moves
            .promote_release(db, &actor, app_id, (&release.build_id, production))
            .await
            .map_err(|e| FixtureError::step(format!("promote {}", release.label()), e))?;
        production = Some(build);
    }
    Ok(builds)
}

fn input<'a>(
    org: &organizations::Model,
    workspace_id: Uuid,
    release: &'a Release,
) -> FixtureRelease<'a> {
    FixtureRelease {
        org_id: org.id,
        workspace_id,
        app_slug: APP_SLUG,
        build_id: &release.build_id,
        tarball: release.tarball(),
    }
}

async fn build_pk(
    db: &DatabaseConnection,
    app_id: Uuid,
    build_id: &str,
) -> Result<Uuid, FixtureError> {
    app_builds::Entity::find()
        .filter(app_builds::Column::AppId.eq(app_id))
        .filter(app_builds::Column::BuildId.eq(build_id))
        .one(db)
        .await
        .map_err(|e| FixtureError::step("read the published build", e))?
        .map(|b| b.id)
        .ok_or_else(|| {
            FixtureError::step("read the published build", format!("no build {build_id}"))
        })
}
