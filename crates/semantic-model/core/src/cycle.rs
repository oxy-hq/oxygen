//! One `preagg_cycle` task's body: load the layer, resolve every declared
//! rollup, decide which are stale, rebuild them, and answer with the cycle's
//! outcome. Out of `oxy-app`'s `server::preagg_executor` (now
//! `oxy_api_semantic::preagg_executor`), which keeps the executor shell
//! (`PreaggTaskExecutor`, `build_task_config`) that builds an
//! `OxyProjectContext` per task and hands it here twice: as the
//! [`ConnectorProvider`] and, through its `PreaggViews` adapter, as the
//! [`CycleWorkspace`].

use std::sync::{Arc, PoisonError, RwLock};

use agentic_core::connector::ConnectorProvider;
use agentic_core::delegation::TaskOutcome;
use agentic_core::preagg_event::PreaggEvent;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::generation::{
    GenerationSweep, PREAGG_BUILDER_GENERATION, built_rollup_hashes, read_builder_generation,
    write_builder_generation,
};
use crate::ledger as preagg_ledger;
use crate::worker_config::PreaggWorkerConfig;

mod engines;
mod fanout;
mod rebuild_queue;
#[cfg(test)]
mod run_tests;
mod scan;
mod settle;
use engines::Engines;
use fanout::rebuild_outcome;

/// Bounds concurrent CTAS and pull phases per worker process, across every
/// cycle it runs. A rebuild waiting on its workspace's lock holds no permit.
///
/// A rebuild takes one of the process's permits for its connector + CTAS
/// phase, gives it back, takes its workspace's publish lock, then takes a
/// permit again for its pull (see `rebuild::bounded`). Those are the phases
/// that use memory. A builder-generation change makes every built rollup stale
/// at once: on staging that started ~30 rebuilds within ~30 ms, and the worker
/// was OOMKilled at 2Gi about a second later, during the concurrent
/// connector/CTAS phase. The workspace lock already ran each workspace's pulls
/// one at a time, and each pull can buffer up to
/// `warehouse::PULL_ROLLUP_ROW_LIMIT` rows. Capping these phases bounds the
/// peak instead of raising the memory limit.
///
/// The cap is per process, not per cycle, because one worker runs many cycles
/// at once: one per workspace, all made stale by the same generation bump. A
/// capped cycle also takes longer, so it can still be running when the
/// schedule fires the next one for the same workspace. That overlap cannot
/// raise concurrency past this cap. It can only make both cycles rebuild the
/// same rollups. Skipping a scheduled fire while that workspace's cycle is
/// still in flight is a follow-up in the scheduler.
pub const MAX_CONCURRENT_REBUILDS: usize = 2;

/// How long a rebuild's pull may run. It bounds the pull, not the publish.
///
/// Precisely: it bounds the droppable phase of `rebuild_rollup` (connector,
/// CTAS, and the pull into a staging file). Past it, the rebuild fails before
/// publishing, with the old artifact untouched. The publish (hot-swap,
/// manifest, ledger, mirrors) is never bounded. Stopping it would report a
/// served rollup as failed, and the failure path could then retract the build
/// just published. The CTAS and the pull share this one budget. Waiting for a
/// permit or for the workspace's publish lock is not counted (a cancel still
/// stops it): every holder's phase is bounded and a publish is short.
///
/// The permits are process-wide, so a pull stuck on a warehouse that stops
/// answering would otherwise stall every workspace's rebuilds on the worker,
/// and nothing upstream bounds it: the cycle's run lease is renewed by
/// heartbeat for as long as the worker lives, and not every warehouse
/// connector sets a query timeout of its own. There is no cycle deadline to
/// derive this from, so it is a generous fixed bound: far longer than a
/// healthy CTAS plus a pull of at most `warehouse::PULL_ROLLUP_ROW_LIMIT`
/// rows, and short enough that a hung warehouse gives its permit back within
/// a couple of default 10-minute cadence ticks.
pub const REBUILD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// What a cycle asks of its workspace beyond [`ConnectorProvider`]'s
/// `get_connector`: whether a database is configured at all, and the declared
/// views with the database each one runs against.
///
/// Not a `ConnectorProvider` subtrait: [`run_preagg_task`] takes the
/// connector provider and this as two required values, so the implementor can be an
/// adapter in a crate that owns neither this trait nor `OxyProjectContext`
/// (the orphan rule) without re-forwarding every `ConnectorProvider` method.
/// `oxy-server` implements it (`surface_contexts::semantic::PreaggViews`, over an
/// `Arc<OxyProjectContext>`), where `load_views` resolves the compiled scan
/// source.
#[async_trait::async_trait]
pub trait CycleWorkspace: Send + Sync {
    /// Whether `name` resolves to a configured database.
    fn is_database_configured(&self, name: &str) -> bool;

    /// Whether `name` is an Airhouse database (`airhouse` or
    /// `airhouse_managed`): a warehouse whose tenant belongs to this
    /// workspace, so the only one whose rollup schema the leftover-table
    /// sweep may clear (`crate::leftover_tables`).
    fn is_airhouse_database(&self, name: &str) -> bool;

    /// Every declared view, paired with its database: `database_override`
    /// when set, else the view's own `datasource`, else `"default"`.
    async fn load_views(
        &self,
        database_override: Option<&str>,
    ) -> Result<Vec<(oxy_airlayer_compat::View, String)>, String>;
}

/// One rollup, addressed the way the UI addresses it.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct RollupTarget {
    pub view: String,
    pub rollup: String,
}

/// What a `preagg_cycle` task was asked to do.
///
/// `workspace_id` is REQUIRED, not defaulted: there is no more single
/// startup-bound workspace to fall back to (see the module doc). A task
/// without one is a stale payload from before this shape existed — the
/// executor fails it cleanly rather than guessing.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PreaggCycleRequest {
    pub workspace_id: Uuid,
    /// Rebuild whether or not the refresh key says the rollup is stale. A
    /// person pressing Rebuild is saying the key is not the authority right
    /// now — most often because they just changed the data behind it.
    #[serde(default)]
    pub force: bool,
    /// Restrict the cycle to one rollup. `None` covers every declared one.
    #[serde(default)]
    pub target: Option<RollupTarget>,
}

impl PreaggCycleRequest {
    /// Whether this cycle should touch `view.rollup` at all.
    pub(crate) fn covers(&self, view: &str, rollup: &str) -> bool {
        self.target
            .as_ref()
            .is_none_or(|t| t.view == view && t.rollup == rollup)
    }
}

/// The workspace one cycle runs against, as two required values over the same
/// workspace: `ctx` answers the connector and the refresh-key probes, `views`
/// the declared views and which databases are configured. Both are plain
/// fields, so a caller that leaves one out does not compile.
pub struct CycleHost {
    pub ctx: Arc<dyn ConnectorProvider>,
    pub views: Arc<dyn CycleWorkspace>,
}

/// Run one cycle against `host`: see the module doc.
pub async fn run_preagg_task(
    config: Arc<PreaggWorkerConfig>,
    cache: Arc<RwLock<RefreshKeyCache>>,
    host: CycleHost,
    request: PreaggCycleRequest,
    event_tx: mpsc::Sender<(String, serde_json::Value)>,
    outcome_tx: mpsc::Sender<TaskOutcome>,
    cancel: CancellationToken,
) {
    let (views, resolved) = match load_layer(&config, &cache, &host).await {
        Ok(layer) => layer,
        Err(message) => {
            let _ = outcome_tx.send(TaskOutcome::Failed(message)).await;
            return;
        }
    };
    let cycle = Cycle {
        config: &config,
        cache: &cache,
        host: &host,
        request: &request,
        event_tx: &event_tx,
        cancel: &cancel,
        cache_dir: oxy_shared::state_dir::get_airlayer_cache_dir(config.workspace_id),
    };
    let outcome = cycle.run(&views, &resolved).await;
    let _ = outcome_tx.send(outcome).await;
}

/// Everything one cycle's steps share.
struct Cycle<'a> {
    config: &'a PreaggWorkerConfig,
    cache: &'a Arc<RwLock<RefreshKeyCache>>,
    host: &'a CycleHost,
    request: &'a PreaggCycleRequest,
    event_tx: &'a mpsc::Sender<(String, serde_json::Value)>,
    cancel: &'a CancellationToken,
    cache_dir: std::path::PathBuf,
}

impl Cycle<'_> {
    /// The cycle after its layer loaded, answered as its outcome.
    async fn run(
        &self,
        views: &[(oxy_airlayer_compat::View, String)],
        resolved: &[Vec<oxy_airlayer_compat::preagg::RollupSpec>],
    ) -> TaskOutcome {
        // The planner needs the WHOLE layer, even for a targeted rebuild of one
        // rollup: cross-view `parent:` chains and measures that reach through
        // another view only resolve against the full set. One engine is built from
        // this per dialect, once per cycle — see `RebuildContext::engine`.
        let layer_views: Vec<oxy_airlayer_compat::View> =
            views.iter().map(|(view, _)| view.clone()).collect();

        // Whether the artifacts on disk were built by THIS builder. Not a
        // freshness question — no refresh key can answer it — so it is settled
        // once per cycle, before any key is probed. See
        // [`PREAGG_BUILDER_GENERATION`].
        let generation_stale =
            read_builder_generation(&self.cache_dir) != Some(PREAGG_BUILDER_GENERATION);
        let sweep = self.reconcile(views, resolved, generation_stale).await;

        let today = chrono::Utc::now().format("%Y%m%dT%H%M%S").to_string();
        let scan = self.scan(views, resolved, sweep).await;
        let skipped_suffix = skip_suffix(scan.skipped_no_key, scan.skipped_no_datasource);

        if scan.stale_work.is_empty() {
            // Nothing left to invalidate: every generation-stale rollup was either
            // already replaced, or is one no cycle can rebuild (its datasource is
            // not configured, or the layer no longer declares it). Same guard as
            // the one after the fan-out, for the same reason.
            self.stamp_generation(generation_stale, &scan.sweep);
            return TaskOutcome::Done {
                answer: format!("all rollups are up to date{skipped_suffix}"),
                metadata: None,
            };
        }

        let total = scan.total_rollups;
        let engines = match Engines::build(&*self.host.ctx, &layer_views, &scan.stale_work).await {
            Ok(engines) => engines,
            Err(message) => return TaskOutcome::Failed(message),
        };
        let (tally, sweep) = self
            .rebuild_all(scan.stale_work, &engines, &today, scan.sweep)
            .await;
        self.stamp_generation(generation_stale, &sweep);
        rebuild_outcome(tally, total, &skipped_suffix)
    }

    /// Housekeeping before any rollup is probed, and the generation sweep the
    /// cycle then owes.
    async fn reconcile(
        &self,
        views: &[(oxy_airlayer_compat::View, String)],
        resolved: &[Vec<oxy_airlayer_compat::preagg::RollupSpec>],
        generation_stale: bool,
    ) -> GenerationSweep {
        // Intersected with what the loaded layer still declares, which is what
        // makes the sweep converge. A manifest entry for a rollup no longer
        // declared — or for a database this workspace's config no longer selects —
        // can never be rebuilt, so requiring it would leave the stamp unwritten and
        // the cycle re-sweeping forever. What removes the leftovers depends on WHY
        // the hash went undeclared: a rollup whose definition merely changed is
        // superseded, and `commit_manifest_and_cache` reaps its manifest entry and
        // Parquet when the replacement publishes; one whose `pre_aggregations:`
        // block was DELETED outright has no replacement coming, so its artifacts
        // still sit until a retraction — which is only ever reached from a rebuild
        // — takes them. `preagg_ledger::prune` below drops the LEDGER entry either
        // way, which is a third thing again. The remaining gap is that second
        // case, and it is not this constant's problem.
        let declared: std::collections::HashSet<String> =
            resolved.iter().flatten().map(|r| r.hash.clone()).collect();
        let built = built_rollup_hashes(&self.cache_dir);

        // Nothing else bounds the ledger: a hash that stops existing — a rollup
        // whose dimensions were edited, or one deleted outright — is never written
        // again and never removed, while every status poll re-reads the file. Once
        // per cycle, under the publish lock, drop what the workspace no longer has.
        prune_ledger(self.config, &self.cache_dir, &built, &declared).await;

        // The tables an earlier build of this workspace could not drop. Before
        // the rebuilds, and on the up-to-date path too.
        crate::failed_drops::retry_workspace(self.host, self.config, self.request, self.cancel)
            .await;

        // Off unless the deployment opts in (`leftover_tables::sweep_enabled`).
        crate::leftover_tables::sweep_workspace(
            self.host,
            self.config,
            views,
            self.request,
            self.cancel,
        )
        .await;

        if !generation_stale {
            return GenerationSweep::default();
        }
        let sweep = GenerationSweep::new(
            built,
            &declared,
            &preagg_ledger::RollupLedger::load(&self.cache_dir),
            PREAGG_BUILDER_GENERATION,
        );
        tracing::info!(
            generation = PREAGG_BUILDER_GENERATION,
            rollups = sweep.len(),
            "preagg: builder generation changed; rebuilding every built rollup once"
        );
        sweep
    }

    /// The stamp has to prove its own claim — see `GenerationSweep`.
    fn stamp_generation(&self, generation_stale: bool, sweep: &GenerationSweep) {
        if generation_stale && sweep.is_complete() {
            write_builder_generation(&self.cache_dir);
        } else if generation_stale {
            // The one path where "why is this still sweeping?" would otherwise
            // have no log line: a targeted request that covered nothing.
            tracing::info!(
                remaining = sweep.len(),
                "preagg: builder generation sweep incomplete; the next cycle finishes it"
            );
        }
    }

    async fn emit(&self, event: PreaggEvent) {
        let _ = self.event_tx.send(event.to_wire()).await;
    }
}

/// Evict stale cache entries, load the layer's views and resolve every
/// declared rollup. `Err` is the cycle's failure message.
async fn load_layer(
    config: &PreaggWorkerConfig,
    cache: &RwLock<RefreshKeyCache>,
    host: &CycleHost,
) -> Result<LoadedLayer, String> {
    // Evict stale entries for rollups that may no longer exist in views.
    // Use 2× the renewal_threshold as max_age so entries older than that
    // are certainly from prior cycles and won't be re-validated this tick.
    {
        let mut guard = cache.write().unwrap_or_else(PoisonError::into_inner);
        guard.sweep(config.renewal_threshold * 2);
    }

    let views = host
        .views
        .load_views(config.database.as_deref())
        .await
        .map_err(|e| format!("load_view_files: {e}"))?;

    // Resolved once, before anything reads or prunes against the declared set.
    // A rollup that refuses to resolve fails the cycle here, naming itself: the
    // layer-wide engine below would refuse the same layer anyway, but only
    // after the ledger had been pruned against whatever the other views
    // declared.
    let resolved = resolve_cycle_rollups(&views).map_err(|e| format!("preagg: {e}"))?;
    Ok((views, resolved))
}

type LoadedLayer = (
    Vec<(oxy_airlayer_compat::View, String)>,
    Vec<Vec<oxy_airlayer_compat::preagg::RollupSpec>>,
);

// ── Helpers (moved from preagg_worker.rs) ────────────────────────────────────

/// Drop the ledger entries of hashes neither built nor declared, under the
/// publish lock.
async fn prune_ledger(
    config: &PreaggWorkerConfig,
    cache_dir: &std::path::Path,
    built: &std::collections::HashSet<String>,
    declared: &std::collections::HashSet<String>,
) {
    let publish = config.manifest_write_lock.lock().await;
    preagg_ledger::prune(cache_dir, built.union(declared).cloned().collect()).await;
    drop(publish);
}

/// Build the human-readable "(N skipped: …)" suffix for a cycle outcome
/// message. Returns an empty string when nothing was skipped.
fn skip_suffix(skipped_no_key: usize, skipped_no_datasource: usize) -> String {
    let total = skipped_no_key + skipped_no_datasource;
    if total == 0 {
        return String::new();
    }
    let mut parts = Vec::new();
    if skipped_no_key > 0 {
        parts.push(format!("{skipped_no_key} no refresh_key"));
    }
    if skipped_no_datasource > 0 {
        parts.push(format!("{skipped_no_datasource} datasource not configured"));
    }
    format!(" ({total} skipped: {})", parts.join(", "))
}

/// Every loaded view's rollups, index-aligned with `views`, or every refusal
/// in one message — the failure exists to name what to fix.
///
/// airlayer refuses a rollup naming a measure its view does not declare rather
/// than resolving it one measure short (#119). `load_views` does not validate,
/// so this is where the cycle meets that refusal — and it fails the cycle
/// rather than skipping the view, because the layer-wide engine every rollup is
/// planned against refuses the same layer regardless.
fn resolve_cycle_rollups(
    views: &[(oxy_airlayer_compat::View, String)],
) -> Result<Vec<Vec<oxy_airlayer_compat::preagg::RollupSpec>>, String> {
    let mut resolved = Vec::with_capacity(views.len());
    let mut refusals = Vec::new();
    for (view, _) in views {
        match oxy_airlayer_compat::preagg::resolve_rollups(view) {
            Ok(rollups) => resolved.push(rollups),
            Err(e) => refusals.push(e.to_string()),
        }
    }
    if refusals.is_empty() {
        Ok(resolved)
    } else {
        Err(refusals.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::{PreaggCycleRequest, RollupTarget, resolve_cycle_rollups};

    fn ws() -> uuid::Uuid {
        uuid::Uuid::nil()
    }

    // ── On-demand rebuild request semantics ───────────────────────────────

    #[test]
    fn workspace_id_is_required_a_stale_null_payload_fails_cleanly() {
        // Every already-queued task carried `null` (the old baked-workspace
        // default) or `{force, target}` with no `workspace_id` at all. Neither
        // has a valid interpretation any more — there is no single workspace
        // left to guess — so both must fail to deserialize rather than the
        // executor picking one silently.
        assert!(serde_json::from_value::<PreaggCycleRequest>(serde_json::Value::Null).is_err());
        assert!(
            serde_json::from_value::<PreaggCycleRequest>(serde_json::json!({ "force": true }))
                .is_err()
        );
    }

    #[test]
    fn a_well_formed_payload_round_trips() {
        let req = PreaggCycleRequest {
            workspace_id: ws(),
            force: false,
            target: None,
        };
        let round_tripped: PreaggCycleRequest =
            serde_json::from_value(serde_json::to_value(&req).unwrap()).unwrap();
        assert_eq!(round_tripped.workspace_id, ws());
        assert!(!round_tripped.force);
        assert!(round_tripped.target.is_none());
    }

    #[test]
    fn an_untargeted_request_covers_every_rollup() {
        let req = PreaggCycleRequest {
            workspace_id: ws(),
            force: true,
            target: None,
        };
        assert!(req.covers("orders", "orders_by_month"));
        assert!(req.covers("customers", "anything"));
    }

    #[test]
    fn a_targeted_request_covers_exactly_one_rollup() {
        let req = PreaggCycleRequest {
            workspace_id: ws(),
            force: true,
            target: Some(RollupTarget {
                view: "orders".into(),
                rollup: "orders_by_month".into(),
            }),
        };
        assert!(req.covers("orders", "orders_by_month"));
        // Same rollup name on another view is a different rollup.
        assert!(!req.covers("order_items", "orders_by_month"));
        assert!(!req.covers("orders", "orders_summary"));
    }

    // ── Rollup resolution ─────────────────────────────────────────────────

    fn loaded(yaml: &str) -> (oxy_airlayer_compat::View, String) {
        let view = oxy_airlayer_compat::parse_view_yaml(yaml).expect("fixture view parses");
        (view, "local".to_string())
    }

    const ORDERS: &str = r#"
name: orders
datasource: local
table: orders.csv
dimensions:
  - name: status
    type: string
    expr: status
measures:
  - name: total_orders
    type: count
pre_aggregations:
  - name: by_status
    dimensions: [status]
    measures: [total_orders]
"#;

    #[test]
    fn a_healthy_layer_resolves_index_aligned_with_its_views() {
        let resolved = resolve_cycle_rollups(&[loaded(ORDERS)]).expect("resolves");
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0][0].name, "by_status");
    }

    /// Before airlayer #119, `total_orderz` was dropped at resolution and
    /// `by_status` resolved one measure short: the sweep and ledger prune ran
    /// against that shortened hash, and only the per-rollup build caught the
    /// typo, after its refresh-key probe. The cycle now fails up front, and
    /// the failure names what to fix.
    #[test]
    fn an_unresolvable_rollup_measure_fails_the_cycle_naming_it() {
        let typo = ORDERS.replace(
            "measures: [total_orders]",
            "measures: [total_orders, total_orderz]",
        );

        let err = resolve_cycle_rollups(&[loaded(&typo)])
            .expect_err("a rollup naming an undeclared measure must fail the cycle");

        assert!(err.contains("orders"), "missing view: {err}");
        assert!(err.contains("by_status"), "missing rollup: {err}");
        assert!(err.contains("total_orderz"), "missing measure: {err}");
    }

    /// Every refusal in one message: the failure exists to name what to fix,
    /// and reporting only the first costs a fix-and-rerun per typo.
    #[test]
    fn every_refused_rollup_is_named_not_just_the_first() {
        let first = ORDERS.replace(
            "measures: [total_orders]",
            "measures: [total_orders, total_orderz]",
        );
        let second = ORDERS.replace("name: orders", "name: returns").replace(
            "measures: [total_orders]",
            "measures: [total_orders, total_returnz]",
        );

        let err = resolve_cycle_rollups(&[loaded(&first), loaded(ORDERS), loaded(&second)])
            .expect_err("refused rollups must fail the cycle");

        assert!(err.contains("total_orderz"), "first refusal missing: {err}");
        assert!(
            err.contains("total_returnz"),
            "second refusal missing: {err}"
        );
    }
}
