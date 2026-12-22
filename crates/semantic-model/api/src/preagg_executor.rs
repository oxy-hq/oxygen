//! PreaggTaskExecutor: runs `preagg_cycle` tasks via the agentic Worker
//! infrastructure.
//!
//! One executor instance per process, holding only a `db` handle — like
//! `HealthEvalTaskExecutor`, not like the pre-scheduling worker this replaced.
//! Everything workspace-specific (the `WorkspaceManager`, the pre-agg config,
//! the Layer-1 cache, the manifest write lock) is built fresh per task from
//! `workspace_id` in the payload, so the SAME executor instance correctly
//! serves however many workspaces' cycles the fleet schedules onto this node —
//! see `oxy_config_loader::adapters::workspace::background::build_workspace_manager`.
//!
//! Out of `oxy-workspace-runtime` in depth step E2, so that crate no longer
//! takes `oxy-preagg`. Since domain S3-3 it opens each workspace through
//! [`SemanticRuntime::open_cycle`]: `oxy-server`'s adapter builds the
//! workspace's `OxyProjectContext` and the cycle's `CycleWorkspace` over it
//! (`crates/server/src/surface_contexts/semantic.rs`), so this crate never
//! names the workspace runtime. The same context is the cycle's
//! `ConnectorProvider`, so the connector and every refresh-key probe still
//! dispatch to `OxyProjectContext`.

use std::sync::{Arc, RwLock};

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use sea_orm::DatabaseConnection;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use oxy_preagg::cycle::{CycleHost, run_preagg_task};
use oxy_preagg::manifest_lock::manifest_write_lock_for;
use oxy_preagg::worker_config::PreaggWorkerConfig;

use crate::ports::{CycleWorkspaceOpened, SemanticRuntime};

use oxy_preagg::cycle::PreaggCycleRequest;

#[derive(Clone)]
pub struct PreaggTaskExecutor {
    pub db: DatabaseConnection,
    /// What the cycle's context is opened through (domain S3-3; the host
    /// ports it was built with before, depth E3, are the adapter's).
    pub runtime: Arc<dyn SemanticRuntime>,
}

#[async_trait]
impl TaskExecutor for PreaggTaskExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let TaskSpec::Custom { kind, payload } = &assignment.spec else {
            return Err(format!(
                "unexpected spec for PreaggTaskExecutor: {:?}",
                assignment.spec
            ));
        };
        if kind != "preagg_cycle" {
            return Err(format!("unknown preagg kind: {kind}"));
        }
        let request: PreaggCycleRequest = serde_json::from_value(payload.clone()).map_err(|e| {
            format!(
                "bad preagg_cycle payload: {e} (a task queued before workspace_id was \
                 required in this payload can no longer be served — it will not be retried)"
            )
        })?;

        let (event_tx, event_rx) = mpsc::channel(256);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let cancel = CancellationToken::new();
        let exec = self.clone();
        let cancel_clone = cancel.clone();

        tokio::spawn(async move {
            run_preagg_task_for_workspace(exec, request, event_tx, outcome_tx, cancel_clone).await;
        });

        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// Build everything `run_preagg_task` needs for one workspace: its cycle
/// host (the `OxyProjectContext` and the views over it), the config bag, and
/// a throwaway Layer-1 cache.
///
/// The cache is fresh per task rather than shared process-wide: unlike the
/// pre-scheduling worker (one workspace, one long-lived cache, shared with
/// every query the same process served), a cycle here may run for a different
/// workspace each time, and the cache exists only to avoid re-probing a `sql:`
/// refresh key within its `renewal_threshold` across ticks of the SAME
/// workspace. A cold cache costs one extra probe on the rare case two
/// consecutive cycles for the same workspace land on different processes;
/// sharing it would cost a lookup keyed across every workspace this process
/// ever touches for no benefit a fleet-scheduled cycle can actually collect.
async fn build_task_config(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    runtime: &dyn SemanticRuntime,
) -> Result<(CycleHost, PreaggWorkerConfig, Arc<RwLock<RefreshKeyCache>>), String> {
    // Its own directory databases (every rollup rebuild writes first), with
    // the renewal threshold its own `pre_aggregations:` block sets.
    let CycleWorkspaceOpened {
        host,
        pre_aggregations: cfg,
    } = runtime.open_cycle(db, workspace_id).await?;
    let renewal_threshold = oxy_config::preagg_check::resolve_renewal_threshold(cfg.as_ref());

    let config = PreaggWorkerConfig {
        renewal_threshold,
        workspace_id,
        schema: oxy_config::preagg_check::resolve_schema(cfg.as_ref()),
        database: oxy_config::preagg_check::resolve_database(cfg.as_ref()),
        manifest_write_lock: manifest_write_lock_for(workspace_id),
        blob: Arc::new(crate::preagg_blob_store::CompilePreaggBlobStore),
        parquet: Arc::new(crate::rollup_parquet::DuckDbRollupParquet),
        leftover_sweep: oxy_surface_core::config::BootConfig::current().preagg_leftover_sweep,
        ducklake_catalog: oxy_surface_core::config::BootConfig::current()
            .preagg_ducklake_catalog
            .clone(),
    };
    let cache = Arc::new(RwLock::new(RefreshKeyCache::new()));
    Ok((host, config, cache))
}

// ── Main task function ────────────────────────────────────────────────────────

/// Resolve `request.workspace_id`'s context, then delegate to
/// [`run_preagg_task`] — the actual stale-detection + rebuild loop, unchanged
/// from before this module ran per-workspace instead of per-process.
async fn run_preagg_task_for_workspace(
    exec: PreaggTaskExecutor,
    request: PreaggCycleRequest,
    event_tx: mpsc::Sender<(String, serde_json::Value)>,
    outcome_tx: mpsc::Sender<TaskOutcome>,
    cancel: CancellationToken,
) {
    let PreaggTaskExecutor { db, runtime } = exec;
    let workspace_id = request.workspace_id;
    let (host, config, cache) = match build_task_config(&db, workspace_id, &*runtime).await {
        Ok(v) => v,
        Err(e) => {
            let _ = outcome_tx
                .send(TaskOutcome::Failed(format!(
                    "preagg: could not build workspace context for {workspace_id}: {e}"
                )))
                .await;
            return;
        }
    };
    run_preagg_task(
        Arc::new(config),
        cache,
        host,
        request,
        event_tx,
        outcome_tx,
        cancel,
    )
    .await;
}
