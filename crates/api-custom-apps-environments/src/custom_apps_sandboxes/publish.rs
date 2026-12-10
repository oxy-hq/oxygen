//! What a sandbox publish queues (`internal-docs/custom-app-sandboxes.md`
//! §5.2): the sandbox's Airhouse sibling and its own OLTP schema on the org's
//! staging branch, each queued. The sandbox publish's checks and its pointer
//! move are `custom_apps_sandbox_publish`'s, in the publish group.

use oxy_surface_core::custom_app_environment::AppEnvironment;
use uuid::Uuid;

use super::migrations_task::{self, SandboxMigrationsTask};
use super::oltp_task::{self, SandboxOltpTask};
use crate::custom_apps_env_branch::publish::queue_branch_migrations;
use crate::custom_apps_nonproduction::staging_task::QueuedMigration;
use crate::task_queue::OnQueue;
use oxy_custom_apps::app_migrations::types::DeclaredMigration;

/// The build a publish queues a sandbox's migrations for.
#[derive(Clone, Copy, Debug)]
pub struct SandboxBuild<'a> {
    pub app_id: Uuid,
    pub app_slug: &'a str,
    /// The app's workspace: where the run is filed, and whose Airhouse the
    /// sibling schema lives in.
    pub workspace_id: Uuid,
    /// Whose OLTP staging branch the sandbox's own schema lives in.
    pub org_id: Uuid,
    pub build_pk: Uuid,
    pub environment: &'a AppEnvironment,
}

/// The last thing a sandbox publish does: queue the sandbox's own OLTP schema
/// on the org's staging branch — seeded if need be, then migrated with the
/// build's OLTP files — or, for a sandbox whose planes ask for an OLTP branch
/// of its own, the migration of that branch instead
/// (`custom_apps_env_branch::publish`); and the build's Airhouse migrations
/// for the sandbox's sibling. The warnings are the publish's.
pub async fn queue_migrations(
    on: OnQueue<'_>,
    build: SandboxBuild<'_>,
    oltp: &[DeclaredMigration],
    airhouse: &[DeclaredMigration],
) -> Vec<String> {
    let OnQueue { db, queue } = on;
    let mut warnings = match queue_branch_migrations(db, queue, build).await {
        Some(warnings) => warnings,
        None => queue_oltp_schema(on, build, oltp).await,
    };
    if airhouse.is_empty() {
        return warnings;
    }
    let task = SandboxMigrationsTask {
        app_id: build.app_id,
        app_slug: build.app_slug.to_string(),
        workspace_id: build.workspace_id,
        build_pk: build.build_pk,
        environment: build.environment.name(),
        migrations: queued(airhouse),
    };
    if let Err(e) = migrations_task::enqueue(db, queue, &task).await {
        tracing::warn!(app_id = %build.app_id, environment = %build.environment, error = %e,
            "publish: could not queue the sandbox's Airhouse migrations");
        warnings.push(format!(
            "{}'s Airhouse migrations were not queued ({e}); the publish went on, and the \
             sandbox's Airhouse writes will fail until a later publish to it migrates it",
            build.environment
        ));
    }
    warnings
}

fn queued(declared: &[DeclaredMigration]) -> Vec<QueuedMigration> {
    declared
        .iter()
        .map(|m| QueuedMigration {
            filename: m.filename.clone(),
            checksum: m.checksum.clone(),
            sql: m.sql.clone(),
        })
        .collect()
}

/// Queue the sandbox's OLTP schema task when the org has an active staging
/// branch and the app an OLTP writer (`oltp_home::wants_schema`) — for every
/// such publish, whether or not the bundle declares OLTP migrations: the
/// schema must be there for the build's `ctx.oltp`. With no branch nothing is
/// queued, and files the bundle declares are named in a warning rather than
/// dropped in silence.
async fn queue_oltp_schema(
    OnQueue { db, queue }: OnQueue<'_>,
    build: SandboxBuild<'_>,
    oltp: &[DeclaredMigration],
) -> Vec<String> {
    let environment = build.environment;
    let not_queued = |why: String| {
        tracing::warn!(app_id = %build.app_id, %environment, "publish: {why}");
        vec![format!(
            "{environment}'s own OLTP schema was not queued ({why}); the publish went on, and \
             the sandbox's ctx.oltp may be refused until a later publish to it queues it"
        )]
    };
    match super::oltp_home::wants_schema(db, build.org_id, build.app_slug).await {
        Ok(true) => {}
        Ok(false) => return oltp_warning(environment, oltp.len()).into_iter().collect(),
        Err(e) => return not_queued(e),
    }
    let task = SandboxOltpTask {
        app_id: build.app_id,
        app_slug: build.app_slug.to_string(),
        org_id: build.org_id,
        workspace_id: build.workspace_id,
        build_pk: build.build_pk,
        environment: environment.name(),
        migrations: queued(oltp),
    };
    match oltp_task::enqueue(db, queue, &task).await {
        Ok(_) => Vec::new(),
        Err(e) => not_queued(e.to_string()),
    }
}

/// With no OLTP staging branch (or no OLTP writer) a sandbox has no schema of
/// its own to migrate; `declared` files are named in a warning rather than
/// dropped in silence.
fn oltp_warning(environment: &AppEnvironment, declared: usize) -> Option<String> {
    (declared > 0).then(|| {
        format!(
            "{declared} OLTP migration file(s) were not applied: a publish to {environment} \
             applies them to the sandbox's own schema on the org's OLTP staging branch, and \
             this org has no active branch (or the app no OLTP writer). The sandbox's ctx.oltp \
             writes are held; provision one with `oxyc oltp provision --branch staging`"
        )
    })
}

#[cfg(test)]
#[path = "publish_tests.rs"]
mod tests;
