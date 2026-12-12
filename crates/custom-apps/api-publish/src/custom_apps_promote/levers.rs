//! Decision levers: a lever has one owner per environment (`oxy_custom_apps::decision_uses`).
//! Every pointer move asks [`refuse_lever_clash`] under the app's row lock; a production
//! move also asks [`lever_clash`] before it migrates anything.

use entity::{app_builds, apps};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use uuid::Uuid;

use super::error::{Blocker, PromoteError};

/// `409 decision_lever_owned` when `build` claims a decision lever (its manifest's
/// `decisions` block) that another app's `environment` build already owns. Every move of a
/// pointer asks it under the app's row lock and a workspace-wide lever lock
/// ([`lock_levers`]), so no path (promote, Make Live, promote latest,
/// rollback, a staging move) gives a lever two owners. A manifest that does not parse claims
/// nothing: publish refuses one.
pub(crate) async fn refuse_lever_clash<C: ConnectionTrait>(
    conn: &C,
    app: &apps::Model,
    build: &app_builds::Model,
    environment: &AppEnvironment,
) -> Result<(), PromoteError> {
    if claims_levers(build) {
        lock_levers(conn, app.project_id, environment).await?;
    }
    lever_clash(conn, app, build, environment).await
}

/// [`refuse_lever_clash`] without the lock: the check a production move makes before it
/// migrates anything, since a lever owned by another app is no race and every retry would
/// migrate again only to be refused under the lock.
pub(crate) async fn lever_clash<C: ConnectionTrait>(
    conn: &C,
    app: &apps::Model,
    build: &app_builds::Model,
    environment: &AppEnvironment,
) -> Result<(), PromoteError> {
    use oxy_custom_apps::decision_uses;
    let Ok(uses) = decision_uses::parse(build.manifest_json.as_ref()) else {
        return Ok(());
    };
    let clashes =
        decision_uses::claim_conflicts(conn, app.project_id, app.id, &environment.name(), &uses)
            .await
            .map_err(|e| PromoteError::internal("read the workspace's decision levers", e))?;
    if clashes.is_empty() {
        return Ok(());
    }
    Err(PromoteError::Blocked(
        clashes
            .into_iter()
            .map(|message| Blocker {
                code: super::error::DECISION_LEVER_OWNED,
                message,
            })
            .collect(),
    ))
}

/// Whether `build`'s manifest claims any lever; one that does not parse claims none.
fn claims_levers(build: &app_builds::Model) -> bool {
    oxy_custom_apps::decision_uses::parse(build.manifest_json.as_ref())
        .is_ok_and(|uses| uses.values().any(|u| !u.levers.is_empty()))
}

/// Serialize lever claims in one workspace and environment until `conn`'s transaction
/// ends. The app row lock alone lets two *different* apps each read "no owner" and both
/// move; with this, the second waits, then reads the first's committed pointer.
async fn lock_levers<C: ConnectionTrait>(
    conn: &C,
    project_id: Uuid,
    environment: &AppEnvironment,
) -> Result<(), PromoteError> {
    let key = format!("decision_levers:{project_id}:{}", environment.name());
    conn.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        [key.into()],
    ))
    .await
    .map(|_| ())
    .map_err(|e| PromoteError::internal("lock the workspace's decision levers", e))
}
