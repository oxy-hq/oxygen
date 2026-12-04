//! A [`WorkspaceManager`] built from nothing but a database handle, for the
//! background drivers that run on any node (the preagg cycle, experiment
//! panels). Moved from `oxy-workspace-runtime` in depth G4a (wave G).
//!
//! The cycle runs as a `TaskSpec::Custom { kind: "preagg_cycle" }` on the
//! worker fleet — any node, picked fresh per task from a bare `workspace_id`
//! in the payload (see `preagg_executor::PreaggTaskExecutor`), the same shape
//! `HealthEvalTaskExecutor` uses. Unlike health eval, a rebuild also needs a
//! [`WorkspaceManager`] (to resolve the view definitions and the pre-agg
//! config), which is what this module builds.

use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use super::builder::WorkspaceBuilder;
use super::manager::WorkspaceManager;
use crate::config::WorkingCopy;
use oxy_platform::secrets::secret_manager::SecretManagerService;
use oxy_platform::secrets::store::SecretsManager;

/// Build a [`WorkspaceManager`] for `workspace_id` from nothing but a
/// database handle.
///
/// **Reads the promoted revision, not the working copy.** The builder is
/// handed the default branch's promoted revision (resolved below), so
/// `compiled_semantic_views()` answers from Postgres and a cycle reads the same
/// views on every node — including a worker with no checkout. Only a workspace
/// that has never promoted a revision falls back to the working copy
/// (`origin_for(_, None)` is `Origin::Disk`). See the comment at the
/// `with_working_copy` call below.
///
/// Trimmed relative to the request-path resolver
/// (`oxy_workspace_runtime::request::workspace_context::try_attach_workspace_manager`): no branch parameter
/// (a scheduled or on-demand cycle always targets the default branch — same
/// as the pre-scheduling worker), no worktree bookkeeping, no HTTP-shaped
/// error type. Errors are a plain string: the caller reports task failure
/// through the executor's `TaskOutcome`, not an HTTP status.
///
/// The secrets manager is NOT among the trimmings, and this is the one place
/// where the request path's shape has to be copied rather than simplified —
/// see the comment at its construction below.
///
/// `revisions` resolves the promoted revision (`RuntimeHost::revisions`, or
/// `oxy_app_core::app_state::compiled_revisions()` where a surface holds no
/// host; depth E10).
///
/// Moved here from `oxy_workspace_runtime::preagg_workspace` in depth G4a
/// (wave G), which re-exports it for one release; its DB test stays there,
/// since it needs the runtime migrator and app-core's revision resolver.
pub async fn build_workspace_manager(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    revisions: &dyn oxy_compile::CompiledRevisions,
) -> Result<WorkspaceManager<WorkingCopy>, String> {
    let row = entity::workspaces::Entity::find_by_id(workspace_id)
        .one(db)
        .await
        .map_err(|e| format!("workspace lookup failed: {e}"))?
        .ok_or_else(|| format!("workspace {workspace_id} does not exist"))?;
    let path = row
        .path
        .as_deref()
        .ok_or_else(|| format!("workspace {workspace_id} has no path"))?;

    // The cycle always targets the default branch, so resolve its promoted
    // revision here (branch hint `None`), the way `drivers::recovery` does. The
    // builder does NOT do this for us: a `None` revision means `Origin::Disk`,
    // and on a worker — no working copy — the semantic scan then finds nothing
    // and enqueues a lazy self-heal compile. That compile succeeds, so the
    // failure backoff never engages, and every preagg heartbeat promoted a
    // fresh `local-<uuid>` revision. A workspace with no promoted revision yet
    // still falls through to the working copy, as before.
    //
    // `OnMissing::Empty` rather than a hard error because a workspace that has
    // never been compiled is a real state here, and the rebuild has nothing to
    // do rather than something to fail at.
    let revision_id = revisions.resolve_request_revision(workspace_id, None).await;
    let builder = WorkspaceBuilder::new(workspace_id)
        .with_working_copy(
            std::path::Path::new(path),
            revision_id,
            crate::config::OnMissing::Empty,
        )
        .await
        .map_err(|e| format!("preagg: workspace build failed: {e}"))?;

    // DB-first with env fallback, exactly as the request path does it
    // (`oxy_workspace_runtime::request::workspace_context::try_attach_workspace_manager`), so a workspace's
    // stored warehouse credentials are visible to the cycle.
    //
    // FAILING here rather than warning, which is where this diverges from the
    // request path: `WorkspaceBuilder::build` falls back to
    // `SecretsManager::from_environment()` when none is set, so without this
    // every `{{ secrets.* }}` in a connection resolves to an EMPTY STRING —
    // and a warehouse driver reads empty as absent, not as an error. A
    // ClickHouse rollup then dials airlayer's default `http://localhost:8123`
    // with `database = ''` and reports a connection failure that names a host
    // nobody configured. On the request path a missing secrets manager
    // degrades a live query the caller can retry; here it would silently
    // rebuild every rollup in the workspace against the wrong warehouse.
    let secrets_manager =
        SecretsManager::from_database_with_env_fallback(SecretManagerService::new(workspace_id))
            .map_err(|e| {
                format!("preagg: secrets manager unavailable for workspace {workspace_id}: {e}")
            })?;

    builder
        .with_secrets_manager(secrets_manager)
        .build()
        .await
        .map_err(|e| format!("preagg: workspace build failed: {e}"))
}
