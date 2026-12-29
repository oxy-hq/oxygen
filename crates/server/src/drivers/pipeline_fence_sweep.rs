//! The fence sweep: clear the page fences a deleted app left in its Airhouse
//! schema (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §5.7, §11.12), run by the periodic tick's global step.
//!
//! The app delete records the debt (`agentic_runtime::pipeline_fence_store`,
//! which also says why the grace period is 24 hours). Once it is due, this
//! root, for each environment the app's pipelines ran in:
//!
//! 1. derives the schema the pages wrote ([`dataset_for`], as the page and
//!    the control task do);
//! 2. clears the schema's fence tables on the pipeline loader's credential
//!    (`agentic_airway::pages::fence_sweep`), asking, per table and inside
//!    its Airhouse transaction ([`Owners`]), which live apps of the workspace
//!    write that schema now and what they did with the pipeline. Owners are
//!    found by schema, not slug ([`owners_of`]): a legacy slug with `--`
//!    derives another app's sibling.
//!
//! Every environment done, the debt is closed. A failure retries with
//! backoff and is parked after `MAX_ATTEMPTS`, with one `error!`. A
//! workspace without an Airhouse tenant has no fences, so its debt closes.
//! While another deleted app that wrote the same schema is inside its own
//! grace period, the debt waits, open, and comes back when its lease ends.
//! The periodic tick starts the sweep in its own task ([`start`]), at most
//! one per process, so Airhouse never holds the tick up. One debt may take
//! [`SETTLE_BUDGET`], and a sweep starts none after [`SWEEP_BUDGET`].
//!
//! It never runs while the worker's execution limits are off: the grace
//! period is sized from them. Several nodes may sweep at once: a claim moves
//! each debt out under `SKIP LOCKED`, so a debt is swept by one node, and a
//! second sweep of the same tables finds nothing to delete.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use agentic_airway::pages::fence_sweep::{
    AirhouseFenceSweep, Clear, OwnerCheck, OwnerFootprint, decide,
};
use agentic_runtime::pipeline_fence_store::{self as store, FENCE_SWEEP_BATCH, Failure, FenceDebt};
use async_trait::async_trait;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QuerySelect};
use uuid::Uuid;

use super::pipeline_page::{LoaderDsn, dataset_for};

/// The longest one debt may take, Airhouse included: a wedged Airhouse
/// connection has no timeout of its own. Under the claim's lease, so no
/// other node takes the debt while this one still works on it.
const SETTLE_BUDGET: Duration = Duration::from_secs(300);
const _: () = assert!(SETTLE_BUDGET.as_secs() < store::CLAIM_LEASE_SECS as u64);

/// After this long, a sweep starts no other debt. The ones it claimed and did
/// not start come back when their lease ends.
const SWEEP_BUDGET: Duration = Duration::from_secs(60);
// A debt started just inside the sweep's budget still ends inside its lease.
const _: () =
    assert!(SWEEP_BUDGET.as_secs() + SETTLE_BUDGET.as_secs() < store::CLAIM_LEASE_SECS as u64);

/// Set while this process has a sweep running.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Clears [`RUNNING`] when the sweep ends, panics included.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

/// Start a sweep in its own task, unless this process already has one
/// running. The periodic tick calls this: the sweep talks to Airhouse, which
/// may be slow, and the tick's other work (cron fires, recovery, monitors)
/// must not wait on it.
pub(crate) fn start(db: &DatabaseConnection) {
    if RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let db = db.clone();
    agentic_core::hub_task::spawn_with_hub(async move {
        let _running = Running;
        let cleared = sweep(&db).await;
        if cleared > 0 {
            tracing::info!(target: "pipelines", cleared, "fence sweep cleared deleted apps' fences");
        }
    });
}

/// Sweep once. Returns how many debts it closed.
pub(crate) async fn sweep(db: &DatabaseConnection) -> usize {
    if !oxy_surface_core::config::BootConfig::current().worker_execution_limits {
        return 0;
    }
    let debts = match store::claim_due(db, FENCE_SWEEP_BATCH).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(target: "pipelines", error = %e, "fence sweep: reading debts failed");
            return 0;
        }
    };
    let started = Instant::now();
    let mut closed = 0;
    for debt in debts {
        if started.elapsed() > SWEEP_BUDGET {
            break;
        }
        let settled = tokio::time::timeout(SETTLE_BUDGET, settle(db, &debt))
            .await
            .unwrap_or_else(|_| Err(format!("timed out after {}s", SETTLE_BUDGET.as_secs())));
        match settled {
            Ok(Settled::Cleared(deleted)) => closed += usize::from(close(db, &debt, deleted).await),
            Ok(Settled::Wait) => tracing::info!(
                target: "pipelines",
                app_id = %debt.app_id,
                "fence sweep waits: another deleted app that wrote the schema is inside its grace period"
            ),
            Err(why) => record_failure(db, &debt, &why).await,
        }
    }
    closed
}

/// Close the debt after its fences went. `true` when it closed.
async fn close(db: &DatabaseConnection, debt: &FenceDebt, deleted: u64) -> bool {
    match store::clear(db, debt.app_id).await {
        Ok(()) => {
            tracing::info!(
                target: "pipelines",
                app_id = %debt.app_id,
                workspace_id = %debt.workspace_id,
                deleted,
                "fence sweep cleared a deleted app's fences"
            );
            true
        }
        Err(e) => {
            tracing::warn!(target: "pipelines", app_id = %debt.app_id, error = %e, "fence sweep: closing the debt failed");
            false
        }
    }
}

async fn record_failure(db: &DatabaseConnection, debt: &FenceDebt, why: &str) {
    match store::fail(db, debt.app_id, why).await {
        Ok(Failure::Abandoned { attempts }) => tracing::error!(
            target: "pipelines",
            app_id = %debt.app_id,
            workspace_id = %debt.workspace_id,
            attempts,
            error = %why,
            "fence sweep gave up on a deleted app's fences; they stay until a person retries it"
        ),
        Ok(Failure::Retry { attempts }) => tracing::warn!(
            target: "pipelines",
            app_id = %debt.app_id,
            attempts,
            error = %why,
            "fence sweep failed; it retries"
        ),
        Ok(Failure::Settled) => {}
        Err(e) => {
            tracing::warn!(target: "pipelines", app_id = %debt.app_id, error = %e, "fence sweep: recording a failure failed");
        }
    }
}

/// How a debt's sweep ended.
enum Settled {
    /// Every environment is done: the rows deleted.
    Cleared(u64),
    /// A schema is still guarded by another deleted app in its grace period:
    /// the debt stays open, and its lease brings it back.
    Wait,
}

/// Clear the debt's fences in every environment.
async fn settle(db: &DatabaseConnection, debt: &FenceDebt) -> Result<Settled, String> {
    if !has_tenant(db, debt.workspace_id).await? {
        return Ok(Settled::Cleared(0));
    }
    let mut deleted = 0;
    let mut wait = false;
    for env in &debt.environments {
        let Some(environment) = AppEnvironment::parse(env) else {
            continue;
        };
        // A slug that names no schema for this environment never loaded a
        // page there.
        let Ok(dataset) = dataset_for(&debt.app_slug, &environment) else {
            continue;
        };
        let owners = Owners {
            db: db.clone(),
            workspace_id: debt.workspace_id,
            deleted: debt.app_id,
            dataset: dataset.clone(),
        };
        let provider = Arc::new(LoaderDsn {
            workspace_id: debt.workspace_id,
            app_slug: debt.app_slug.clone(),
            schema: dataset.clone(),
        });
        let swept = AirhouseFenceSweep::new(&dataset, provider)
            .sweep(&owners)
            .await
            .map_err(|e| format!("{env}: {e}"))?;
        for t in swept {
            deleted += t.deleted;
            wait |= t.clear == Clear::Wait;
            if t.clear == Clear::Keep {
                tracing::info!(
                    target: "pipelines",
                    app_id = %debt.app_id,
                    pipeline = %t.pipeline,
                    env = %env,
                    "fence sweep kept a fence: the app that took the schema moved its epoch"
                );
            }
        }
    }
    Ok(if wait {
        Settled::Wait
    } else {
        Settled::Cleared(deleted)
    })
}

async fn has_tenant(db: &DatabaseConnection, workspace_id: Uuid) -> Result<bool, String> {
    use airhouse::entity::tenants;
    tenants::Entity::find()
        .filter(tenants::Column::WorkspaceId.eq(workspace_id))
        .select_only()
        .column(tenants::Column::WorkspaceId)
        .into_tuple::<Uuid>()
        .one(db)
        .await
        .map(|row| row.is_some())
        .map_err(|e| format!("reading the workspace's Airhouse tenant: {e}"))
}

/// The workspace's apps, but the deleted one: `(id, slug)`.
async fn live_apps(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    deleted: Uuid,
) -> Result<Vec<(Uuid, String)>, String> {
    use entity::apps;
    apps::Entity::find()
        .filter(apps::Column::ProjectId.eq(workspace_id))
        .filter(apps::Column::Id.ne(deleted))
        .select_only()
        .column(apps::Column::Id)
        .column(apps::Column::Slug)
        .into_tuple::<(Uuid, String)>()
        .all(db)
        .await
        .map_err(|e| format!("reading the workspace's apps: {e}"))
}

/// The apps that write `dataset`: an app's own schema is it, or it is one of
/// that schema's environment siblings (`<schema>__<label>`). Conservative: a
/// name that only looks like a sibling still counts.
pub(crate) fn owners_of(dataset: &str, apps: &[(Uuid, String)]) -> Vec<Uuid> {
    use oxy_custom_apps::app_migrations::airhouse_rules::airhouse_schema_for;
    let sep = airhouse::app_schema::ENVIRONMENT_SEPARATOR;
    apps.iter()
        .filter(|(_, slug)| {
            airhouse_schema_for(slug).is_ok_and(|own| {
                own == dataset
                    || dataset
                        .strip_prefix(own.as_str())
                        .is_some_and(|rest| rest.starts_with(sep))
            })
        })
        .map(|(id, _)| *id)
        .collect()
}

/// The [`OwnerCheck`] over Postgres. Everything is read when the sweep's
/// Airhouse transaction asks, after its read pinned the snapshot, so an app
/// created before that read is seen (`fence_sweep`'s module docs).
struct Owners {
    db: DatabaseConnection,
    workspace_id: Uuid,
    deleted: Uuid,
    dataset: String,
}

#[async_trait]
impl OwnerCheck for Owners {
    async fn clear_for(&self, pipeline: &str) -> Result<Clear, String> {
        let recent = store::deleted_in_grace(&self.db, self.workspace_id, self.deleted)
            .await
            .map_err(|e| format!("reading the workspace's other deleted apps: {e}"))?;
        let in_grace = !owners_of(&self.dataset, &recent).is_empty();
        let apps = live_apps(&self.db, self.workspace_id, self.deleted).await?;
        let owners = owners_of(&self.dataset, &apps);
        let mut footprints = Vec::with_capacity(owners.len());
        for app in &owners {
            let f = store::owner_footprint(&self.db, self.workspace_id, *app, pipeline)
                .await
                .map_err(|e| format!("reading app {app}'s pipeline rows: {e}"))?;
            footprints.push(OwnerFootprint {
                controls: f.controls,
                max_epoch: f.max_epoch,
            });
        }
        Ok(decide(&footprints, in_grace))
    }
}

#[cfg(test)]
#[path = "pipeline_fence_sweep_tests.rs"]
mod tests;
