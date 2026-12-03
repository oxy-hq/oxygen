//! Rebuild helpers for the pre-aggregation background worker.
//!
//! Each function owns one phase of the rebuild pipeline:
//! `rebuild_rollup` orchestrates them in sequence.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::sync::Mutex as TokioMutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use agentic_core::connector::{ConnectorProvider, DatabaseConnector, SqlDialect};
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;

use crate::blob::PreaggBlobStore;
use crate::warehouse::RollupParquetWriter;

// ── Shared context for a single rollup rebuild within a cycle ─────────────────

#[derive(Clone)]
pub struct RebuildContext {
    pub schema: String,
    /// The pre-aggregation cache key — see `state_dir::airlayer_cache_key`.
    pub workspace_id: Uuid,
    pub database_name: String,
    pub manifest_write_lock: Arc<TokioMutex<()>>,
    /// An engine over EVERY view the cycle loaded, not just the one being
    /// rebuilt. Planning a rollup's SQL has to see the whole layer: a view
    /// whose entity declares `parent:` on an entity owned by another view, or
    /// whose measure reaches through another view, is only resolvable against
    /// the full set. Planning against a one-view layer fails validation
    /// ("the hierarchy dead-ends", "references unknown entity/view") for
    /// schemas that are in fact valid.
    ///
    /// Built ONCE PER CYCLE (per dialect) by the executor and shared by
    /// pointer, not per rollup. Two reasons, and both are correctness as much
    /// as cost: `SemanticEngine::from_semantic_layer` validates the layer, so
    /// building it per rollup turns one malformed view into a failure of every
    /// rollup in the workspace — including well-formed ones that built
    /// yesterday — reported N times; and it deep-copied every view for each of
    /// an unbounded fan-out of rebuild tasks.
    pub engine: Arc<oxy_airlayer_compat::SemanticEngine>,
    /// `PREAGG_BUILDER_GENERATION` as of this cycle. Recorded per committed
    /// hash in the node-local ledger so a later sweep can CHECK whether this
    /// node's artifact is the current builder's rather than infer it from a
    /// manifest the fleet shares — see `preagg_ledger`.
    pub builder_generation: u32,
    /// The cycle's token. It stops a rebuild only in its droppable phase,
    /// before anything is published (see `bounded`).
    pub cancel: CancellationToken,
    /// How long the two droppable phases (CTAS, pull) may run between them
    /// (`cycle::REBUILD_TIMEOUT` in a cycle), not counting the waits for a
    /// permit or the publish lock. The publish is never bounded.
    pub pull_timeout: Duration,
    /// The permits a droppable phase runs under: the process's, in a cycle
    /// (`bounded::process_rebuild_permits`). Held only while a phase runs.
    pub permits: Arc<tokio::sync::Semaphore>,
    /// Where the manifest and Parquet are mirrored for the other nodes (the
    /// cycle's [`crate::worker_config::PreaggWorkerConfig::blob`]).
    pub blob: Arc<dyn PreaggBlobStore>,
    /// What writes the pulled rollup's Parquet (the cycle's
    /// [`crate::worker_config::PreaggWorkerConfig::parquet`]).
    pub parquet: Arc<dyn RollupParquetWriter>,
}

/// How a rebuild ended.
pub enum RebuildOutcome {
    /// It reached an answer. `Ok(true)`: built and published. `Ok(false)`:
    /// empty, and retracted. `Err`: it failed; a pull past its time limit is
    /// one way, and fails before anything is published.
    Done(Result<bool, String>),
    /// The cycle was cancelled during the droppable phase, so nothing was
    /// published and the rollup's artifact is exactly as it was.
    CancelledBeforePublish,
}

// ── Orchestrator ──────────────────────────────────────────────────────────────

/// Orchestrate a full rebuild for one stale rollup: CTAS → pull → manifest + cache.
///
/// Permit → connector + CTAS → release → workspace publish lock → permit →
/// pull into a staging file → release → publish under the lock → release →
/// mirrors (see `bounded`). The CTAS and the pull share one time budget,
/// `rebuild_ctx.pull_timeout`, and stop when `rebuild_ctx.cancel` fires. The
/// waits can be cancelled but are not counted. The publish always runs to
/// the end.
///
/// `Done(Ok(true))` means the manifest was committed — a new Parquet is on disk
/// and the entry points at it. `Done(Ok(false))` is the zero-row case: the
/// rollup is genuinely empty now, so the entry and its Parquet are RETRACTED
/// rather than left behind. Either way the caller can rely on nothing older
/// still being served for this hash (see `PREAGG_BUILDER_GENERATION`).
pub async fn rebuild_rollup(
    view: oxy_airlayer_compat::View,
    rollup: oxy_airlayer_compat::preagg::RollupSpec,
    current_refresh_key_value: Option<String>,
    date_str: String,
    ctx: Arc<dyn ConnectorProvider>,
    rebuild_ctx: RebuildContext,
    cache: Arc<RwLock<RefreshKeyCache>>,
) -> RebuildOutcome {
    // Claimed before the CTAS, so a twin build in this process that finishes
    // first leaves the table for this one to pull (see `built_table`).
    let claim = crate::built_table::BuiltTable::enter(
        &rebuild_ctx.database_name,
        &rebuild_ctx.schema,
        &crate::built_table::built_table_name(&view.name, &rollup.hash, &date_str),
    );
    let mut budget = rebuild_ctx.pull_timeout;
    let (permits, cancel) = (&rebuild_ctx.permits, &rebuild_ctx.cancel);
    let prepare = async {
        let connector = ctx
            .get_connector(&rebuild_ctx.database_name)
            .await
            .map_err(|e| format!("get_connector failed: {e}"))?;
        let entry = build_warehouse_table(
            &view,
            &rollup,
            &current_refresh_key_value,
            &date_str,
            &connector,
            &rebuild_ctx,
        )
        .await?;
        let cache_dir = oxy_shared::state_dir::get_airlayer_cache_dir(rebuild_ctx.workspace_id);
        tokio::fs::create_dir_all(&cache_dir)
            .await
            .map_err(|e| e.to_string())?;
        Ok::<_, String>((connector, entry, cache_dir))
    };
    // A halt here drops `claim`, which releases it: either the CTAS never ran,
    // or it failed and what it left is the sweep's (`leftover_tables`).
    let (connector, entry, cache_dir) =
        match bounded::run_phase(permits, &mut budget, cancel, prepare).await {
            Ok(prepared) => prepared,
            Err(halt) => return halted(halt),
        };
    let outcome = pull_and_publish(
        Built {
            view_name: view.name,
            rollup_name: rollup.name,
            rollup_hash: rollup.hash,
            current_refresh_key_value,
            entry,
            cache_dir,
        },
        &connector,
        budget,
        &rebuild_ctx,
        cache,
    )
    .await;
    // Pulled, published or failed, the build is done with its warehouse table:
    // nothing reads it again (the module doc of `built_table`).
    claim.finish(Some(&connector)).await;
    outcome
}

/// A rollup whose CTAS ran: what the pull and the publish need of it.
struct Built {
    view_name: String,
    rollup_name: String,
    rollup_hash: String,
    current_refresh_key_value: Option<String>,
    entry: oxy_airlayer_compat::preagg::ManifestEntry,
    cache_dir: std::path::PathBuf,
}

/// Lock, pull, publish: the half of [`rebuild_rollup`] after the CTAS.
async fn pull_and_publish(
    built: Built,
    connector: &Arc<dyn DatabaseConnector>,
    mut budget: Duration,
    rebuild_ctx: &RebuildContext,
    cache: Arc<RwLock<RefreshKeyCache>>,
) -> RebuildOutcome {
    let (permits, cancel) = (&rebuild_ctx.permits, &rebuild_ctx.cancel);
    let Built {
        view_name,
        rollup_name,
        rollup_hash,
        current_refresh_key_value,
        entry,
        cache_dir,
    } = built;

    // The per-workspace lock spans pull → hot-swap → manifest → ledger. A
    // workspace's pulls and publishes therefore run one at a time, and each
    // publish is of the pull just made, so publishes follow pull order. The
    // CTAS runs before the lock, so this does not order the CTAS snapshots
    // themselves; the next cycle's refresh-key probe catches an older snapshot
    // that published last. It also keeps a concurrent rename between our
    // hot-swap and our manifest write from leaving the manifest describing one
    // build and the file on disk another. It is waited for holding no permit
    // (see `bounded`).
    let guard =
        match bounded::lock_unless_cancelled(Arc::clone(&rebuild_ctx.manifest_write_lock), cancel)
            .await
        {
            Ok(guard) => guard,
            Err(halt) => return halted(halt),
        };
    // On a timeout or cancel the guard drops with this function and the
    // staging file with the pull.
    let pull = pull_to_staging(&entry, connector, &cache_dir, rebuild_ctx);
    let staged = match bounded::run_phase(permits, &mut budget, cancel, pull).await {
        Ok(staged) => staged,
        Err(halt) => return halted(halt),
    };

    // From here the rebuild publishes: no time limit, no cancel.
    let published = publish::publish_and_mirror(
        publish::Publish {
            staged,
            entry,
            view_name,
            rollup_name,
            rollup_hash,
            current_refresh_key_value,
            cache_dir,
            database_name: rebuild_ctx.database_name.clone(),
            builder_generation: rebuild_ctx.builder_generation,
            cache,
            blob: Arc::clone(&rebuild_ctx.blob),
        },
        guard,
    )
    .await;
    RebuildOutcome::Done(published)
}

/// The outcome of a rebuild stopped before it published.
fn halted(halt: bounded::Halt) -> RebuildOutcome {
    match halt {
        bounded::Halt::Failed(e) => RebuildOutcome::Done(Err(e)),
        bounded::Halt::Cancelled => RebuildOutcome::CancelledBeforePublish,
    }
}

/// Best-effort S3 mirror of a rollup's just-written Parquet file, so a query
/// or the status tab on a DIFFERENT node than the one that just built this
/// finds it too. `cache_key` is the local directory name — the workspace id
/// both sides of the read/write split derive from
/// `oxy_shared::state_dir::get_airlayer_cache_dir`, so this can't drift from
/// what a reader looks up under, and it is the identity that belongs in a
/// shared multi-tenant bucket prefix.
async fn mirror_parquet_to_s3(
    blob: &dyn PreaggBlobStore,
    entry: &oxy_airlayer_compat::preagg::ManifestEntry,
    cache_dir: &std::path::Path,
) {
    let Some(cache_key) = cache_dir.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let file_name = format!("{}__{}.parquet", entry.view_name, entry.rollup_hash);
    let path = cache_dir.join(&file_name);
    match tokio::fs::read(&path).await {
        Ok(bytes) => crate::blob::mirror_parquet(blob, cache_key, &file_name, bytes).await,
        Err(e) => tracing::warn!(
            error = %e,
            file = %file_name,
            "preagg: could not re-read just-written parquet to mirror it; cross-node reads \
             of this rollup will miss until the next rebuild"
        ),
    }
}

/// Best-effort S3 mirror of the manifest after `commit_manifest_and_cache`
/// updates it — every rebuild rewrites the whole file, so this always mirrors
/// the current, complete manifest, not just the rollup that just changed.
pub(crate) async fn mirror_manifest_to_s3(blob: &dyn PreaggBlobStore, cache_dir: &std::path::Path) {
    let Some(cache_key) = cache_dir.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let path = cache_dir.join("manifest.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => crate::blob::mirror_manifest(blob, cache_key, bytes).await,
        Err(e) => tracing::warn!(
            error = %e,
            "preagg: could not re-read just-written manifest to mirror it; cross-node \
             reads of this workspace's cache will miss until the next rebuild"
        ),
    }
}

// ── Phase 1: warehouse CTAS ───────────────────────────────────────────────────

/// Execute the warehouse CTAS statement for a single rollup.
///
/// Marks every other rollup in the view as fresh so the planner only
/// generates a CTAS for the target rollup, avoiding invalid SQL from other
/// rollups (e.g. aggregate-only rollups with no GROUP BY).
///
/// The engine is built from the cycle's whole layer while generation stays
/// scoped to this one view — see `RebuildContext::engine` for why the two
/// scopes have to differ.
///
/// Returns the `ManifestEntry` for the rebuilt rollup on success.
async fn build_warehouse_table(
    view: &oxy_airlayer_compat::View,
    rollup: &oxy_airlayer_compat::preagg::RollupSpec,
    current_refresh_key_value: &Option<String>,
    date_str: &str,
    connector: &Arc<dyn DatabaseConnector>,
    rebuild_ctx: &RebuildContext,
) -> Result<oxy_airlayer_compat::preagg::ManifestEntry, String> {
    let dialect = connector_to_airlayer_dialect(connector.dialect());

    let plan = plan_rollup_build(
        view,
        rollup,
        current_refresh_key_value,
        &rebuild_ctx.engine,
        &rebuild_ctx.schema,
        date_str,
        &dialect,
    )?;

    crate::warehouse::execute_build_plan(connector, &plan)
        .await
        .map_err(|e| e.to_string())?;

    plan.manifest_entries
        .into_iter()
        .find(|e| e.rollup_hash == rollup.hash)
        .ok_or_else(|| format!("manifest entry not found for {}", rollup.hash))
}

/// Build the cycle's shared planning engine over the whole layer.
///
/// Separate from [`plan_rollup_build`] on purpose: this is the step that
/// validates the layer, and it must happen ONCE per cycle so a single
/// malformed view is one reported failure rather than a failure attributed to
/// every rollup in the workspace. See [`RebuildContext::engine`].
pub fn build_layer_engine(
    layer_views: Vec<oxy_airlayer_compat::View>,
    dialect: &oxy_airlayer_compat::Dialect,
) -> Result<Arc<oxy_airlayer_compat::SemanticEngine>, String> {
    let layer = oxy_airlayer_compat::SemanticLayer::new(layer_views, None);
    let dialects = oxy_airlayer_compat::DatasourceDialectMap::with_default(dialect.clone());
    oxy_airlayer_compat::SemanticEngine::from_semantic_layer(layer, dialects)
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

/// Plan the CTAS for one rollup against the cycle's layer-wide engine,
/// generating SQL for this view alone.
///
/// The two scopes are deliberately different. The engine sees every view the
/// cycle loaded, because that is what resolves a `parent:` chain or a measure
/// that reaches into another view; `views` passed to the generator is just
/// this one, because only this rollup is being rebuilt. Handing the generator
/// the whole layer would build every view's rollups.
fn plan_rollup_build(
    view: &oxy_airlayer_compat::View,
    rollup: &oxy_airlayer_compat::preagg::RollupSpec,
    current_refresh_key_value: &Option<String>,
    engine: &oxy_airlayer_compat::SemanticEngine,
    schema: &str,
    date_str: &str,
    dialect: &oxy_airlayer_compat::Dialect,
) -> Result<oxy_airlayer_compat::preagg::BuildPlan, String> {
    let all_rollups =
        oxy_airlayer_compat::preagg::resolve_rollups(view).map_err(|e| e.to_string())?;
    let freshness: Vec<oxy_airlayer_compat::preagg::RollupFreshness> = all_rollups
        .iter()
        .map(|r| oxy_airlayer_compat::preagg::RollupFreshness {
            view_name: view.name.clone(),
            rollup_name: r.name.clone(),
            rollup_hash: r.hash.clone(),
            is_fresh: r.hash != rollup.hash,
            current_refresh_key_value: if r.hash == rollup.hash {
                current_refresh_key_value.clone()
            } else {
                None
            },
        })
        .collect();

    oxy_airlayer_compat::preagg::collect_build_sql_with_engine(
        engine,
        &[view],
        schema,
        date_str,
        dialect,
        None,
        Some(&freshness),
    )
    .map_err(|e| e.to_string())
}

// ── Phase 2: Parquet pull ─────────────────────────────────────────────────────

/// Monotonic per-process counter, so two builds of the same rollup in the same
/// process never pick the same staging filename.
fn next_build_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Pull the warehouse rollup table into a run-scoped temp Parquet file. The
/// publish step hot-swaps it into place (see `publish`).
///
/// Returns `None` if `pull_rollup` produced zero rows (no file on disk).
async fn pull_to_staging(
    entry: &oxy_airlayer_compat::preagg::ManifestEntry,
    connector: &Arc<dyn DatabaseConnector>,
    cache_dir: &std::path::Path,
    rebuild_ctx: &RebuildContext,
) -> Result<Option<publish::Staged>, String> {
    let dialect = connector_to_airlayer_dialect(connector.dialect());

    let parquet_filename = format!("{}__{}.parquet", entry.view_name, entry.rollup_hash);
    let final_path = cache_dir.join(&parquet_filename);
    // Run-scoped, not a fixed `.tmp`: two cycles rebuilding the same rollup —
    // a schedule tick racing a Rebuild click, or two nodes draining the same
    // workspace — would otherwise write the same temp file concurrently, and
    // whichever renamed second would publish a Parquet the other was still
    // writing into. The pid+counter suffix makes each build's staging file its
    // own, so the rename is the only thing they contend on.
    let temp_path = cache_dir.join(format!(
        "{parquet_filename}.{}.{}.tmp",
        std::process::id(),
        next_build_seq()
    ));

    let fq_table = if let Some((s, t)) = entry.table_name.split_once('.') {
        dialect.qualify_table(s, t)
    } else {
        dialect.qualify_table(&rebuild_ctx.schema, &entry.table_name)
    };

    // Armed before the pull starts, so a pull that fails, or is dropped by a
    // rebuild timeout or cancel, takes its partial file with it.
    let staging = staging::StagingFile::new(temp_path);
    let file_written = crate::warehouse::pull_rollup(
        connector,
        rebuild_ctx.parquet.as_ref(),
        &fq_table,
        staging.path(),
    )
    .await
    .map_err(|e| e.to_string())?;

    Ok(file_written.then_some(publish::Staged {
        staging,
        final_path,
    }))
}

// ── Phase 3: manifest + cache ─────────────────────────────────────────────────

/// Is this manifest row the rollup `(view_name, rollup_name)` addresses?
///
/// THE identity predicate for a rollup, and deliberately the only one. The
/// manifest is keyed on `rollup_hash`, but a hash is a fact about one
/// DEFINITION — fold `definition_fingerprint` into `compute_rollup_hash` and
/// every already-built rollup's hash moves — whereas `(view_name,
/// rollup_name)` is the one declared `pre_aggregations:` entry that the status
/// endpoint joins on and a person names. Both places that remove an artifact
/// on this rollup's behalf ask the question through here: the publish-time
/// reap in [`commit_manifest_and_cache`], and the zero-row retraction in
/// [`rebuild_rollup`]. Two matchers would be two chances to disagree about
/// what is still being served.
pub(crate) fn same_rollup_identity(
    entry: &oxy_airlayer_compat::preagg::LocalRollupEntry,
    view_name: &str,
    rollup_name: &str,
) -> bool {
    entry.view_name == view_name && entry.rollup_name == rollup_name
}

/// Manifest rows that a build under `new_hash` for `(view_name, rollup_name)`
/// would reap: same identity, different hash. Pulled out of the retain below
/// so the degenerate case — more than one candidate — can be checked and
/// warned on without duplicating the reap's own matching logic.
fn superseded_candidates<'a>(
    rollups: &'a [oxy_airlayer_compat::preagg::LocalRollupEntry],
    view_name: &str,
    rollup_name: &str,
    new_hash: &str,
) -> Vec<&'a oxy_airlayer_compat::preagg::LocalRollupEntry> {
    rollups
        .iter()
        .filter(|r| same_rollup_identity(r, view_name, rollup_name) && r.rollup_hash != new_hash)
        .collect()
}

/// Update the local manifest and seed the in-memory refresh-key cache.
///
/// Called after a successful Parquet pull, with the caller already holding the
/// per-workspace publish lock — the hot-swap and this write are one atomic
/// publish, so the lock cannot be taken here (see `rebuild_rollup`).
///
/// Publishing is also where a rollup's PREVIOUS build is reaped: the manifest
/// row and local Parquet this identity held under an older hash go with the
/// same write. See the comment at the `retain` below for why that identity is
/// `(view_name, rollup_name)` and what survives it. The reach is one
/// workspace's directory — `cache_dir` is
/// `<state>/airlayer/cache/<workspace_id>/`, and the lock guarding it is keyed
/// by the same id (`manifest_lock::manifest_write_lock_for`) — so no other tenant's cache,
/// and no other view's or rollup's artifact, is visible from here.
async fn commit_manifest_and_cache(
    entry: &oxy_airlayer_compat::preagg::ManifestEntry,
    rollup_hash: &str,
    current_refresh_key_value: &Option<String>,
    cache_dir: &std::path::Path,
    database_name: &str,
    cache: &Arc<RwLock<RefreshKeyCache>>,
) -> Result<(), String> {
    let parquet_filename = format!("{}__{}.parquet", entry.view_name, entry.rollup_hash);
    let measures = serde_json::from_str(&entry.measures_json)
        .map_err(|e| format!("measures_json parse error: {e}"))?;
    let local_entry = oxy_airlayer_compat::preagg::LocalRollupEntry {
        view_name: entry.view_name.clone(),
        rollup_name: entry.rollup_name.clone(),
        rollup_hash: entry.rollup_hash.clone(),
        file: parquet_filename,
        dimensions: entry.dimensions.clone(),
        measures,
        time_dimension: entry.time_dimension.clone(),
        granularity: entry.granularity.clone(),
        build_date: entry.build_date.clone(),
        refresh_key_value: current_refresh_key_value.clone(),
        refresh_key_checked_at: Some(chrono::Utc::now().to_rfc3339()),
    };

    let cache_dir_owned = cache_dir.to_path_buf();
    let database_name_owned = database_name.to_string();
    let rollup_hash_owned = rollup_hash.to_string();
    let local_entry_owned = local_entry;

    let superseded = tokio::task::spawn_blocking(move || {
        let mut manifest = crate::local_cache::load_local_manifest(&cache_dir_owned)
            .unwrap_or_else(|| oxy_airlayer_compat::preagg::LocalManifest {
                pulled_at: chrono::Utc::now().to_rfc3339(),
                source_database: database_name_owned,
                rollups: vec![],
            });

        if let Some(existing) = manifest
            .rollups
            .iter_mut()
            .find(|r| r.rollup_hash == rollup_hash_owned)
        {
            *existing = local_entry_owned.clone();
        } else {
            manifest.rollups.push(local_entry_owned.clone());
        }

        // Reap what this build just SUPERSEDED. The manifest is keyed on
        // `rollup_hash` alone, but the rollup's IDENTITY is
        // `(view_name, rollup_name)` — one declared `pre_aggregations:` entry,
        // whatever hash its current definition happens to compute to. The
        // status endpoint already joins on that pair, and airlayer's own
        // liveness check (`live_rollups`) is `(view_name, rollup_hash)`, so an
        // entry under this identity's OLD hash is a row no schema declares any
        // more: nothing will ever rebuild it and nothing may serve it, while
        // its Parquet keeps a full copy of the rollup on disk forever. That is
        // not a rare edge — folding `definition_fingerprint` into
        // `compute_rollup_hash` moved the hash of every rollup already built,
        // so one airlayer bump doubles a workspace's cache.
        //
        // Identity, not view: two rollups of the same view with different
        // NAMES are different rollups and both survive, including a sibling
        // `plan_rollup_build` marked fresh and skipped this cycle — it never
        // reaches this function, and its name does not match.
        //
        // Nothing in airlayer enforces that `pre_aggregations` names are
        // unique WITHIN a view — the status endpoint's `(view, rollup)`
        // HashMap (`oxy-api-semantic`'s `preagg::read_cache_facts`) already
        // collapses two such rows arbitrarily for display. Here it is worse
        // than a display bug: two differently-defined rollups sharing a name
        // both land under this one identity, so whichever one just built
        // reaps the OTHER as "superseded", and the next rebuild of that other
        // one reaps this one right back — churn, not convergence. That schema
        // is already broken; this only warns so an operator sees the cause
        // instead of a manifest that never settles.
        let candidates = superseded_candidates(
            &manifest.rollups,
            &local_entry_owned.view_name,
            &local_entry_owned.rollup_name,
            &local_entry_owned.rollup_hash,
        );
        if candidates.len() > 1 {
            let hashes: Vec<String> = candidates.iter().map(|r| r.rollup_hash.clone()).collect();
            tracing::warn!(
                view = %local_entry_owned.view_name,
                rollup = %local_entry_owned.rollup_name,
                new_hash = %local_entry_owned.rollup_hash,
                superseded_hashes = ?hashes,
                "preagg: more than one manifest entry supersedes this rollup identity — the \
                 view likely declares two differently-defined pre_aggregations under the same \
                 name, and the reap will keep colliding on them instead of converging"
            );
        }
        let mut reaped: Vec<String> = Vec::new();
        manifest.rollups.retain(|r| {
            let superseded = same_rollup_identity(
                r,
                &local_entry_owned.view_name,
                &local_entry_owned.rollup_name,
            ) && r.rollup_hash != local_entry_owned.rollup_hash;
            if superseded {
                reaped.push(r.file.clone());
            }
            !superseded
        });
        // A file another surviving entry still names is not ours to delete.
        // Belt and braces — two entries sharing a `file` means two identities
        // resolved to one `{view}__{hash}.parquet`, which the filename shape
        // rules out — but the cost of being wrong here is deleting a live
        // rollup, so it is checked rather than argued.
        reaped.retain(|file| !manifest.rollups.iter().any(|r| &r.file == file));

        manifest.pulled_at = chrono::Utc::now().to_rfc3339();

        // ORDERING: both edits are applied to the in-memory manifest before it
        // is written, so the single atomic `save_local_manifest` rename is the
        // only thing a reader ever observes — it goes straight from "the old
        // entry" to "the new entry", never through a state where this identity
        // names no rollup. And the Parquet unlinks below happen only after
        // this returns, so no reader can hold an entry pointing at a file we
        // already removed. This is `retract`'s manifest-first rule
        // applied to a replacement rather than a removal.
        crate::local_cache::save_local_manifest(&cache_dir_owned, &manifest)
            .map_err(|e| e.to_string())?;
        Ok::<Vec<String>, String>(reaped)
    })
    .await
    .map_err(|e| format!("manifest write task panicked: {e}"))??;

    for file in &superseded {
        // Best-effort by design: the entry is already gone from the manifest,
        // so nothing resolves to this path any more and a failed unlink costs
        // disk, not correctness. A file that is simply ABSENT is the normal
        // case on any node that did not build the old artifact itself — it
        // holds the fleet-synced manifest and no Parquet — and on a node whose
        // previous reap was interrupted. Neither may fail the publish.
        let path = cache_dir.join(file);
        match tokio::fs::remove_file(&path).await {
            Ok(()) => tracing::info!(
                view = %entry.view_name,
                rollup = %entry.rollup_name,
                superseded_file = %file,
                new_hash = %entry.rollup_hash,
                "preagg: reaped the superseded build of this rollup — its manifest entry \
                 and local parquet are gone, replaced by the hash just published"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => tracing::info!(
                view = %entry.view_name,
                rollup = %entry.rollup_name,
                superseded_file = %file,
                "preagg: reaped the superseded manifest entry for this rollup; its parquet \
                 was not on this node, which is normal for a manifest synced from the fleet"
            ),
            Err(e) => tracing::warn!(
                error = %e,
                superseded_file = %file,
                "preagg: dropped the superseded manifest entry but could not delete its \
                 parquet; the file is unreferenced and costs disk until it is cleaned up"
            ),
        }
    }
    // S3 IS NOT CLEANED. The shrunken manifest is re-mirrored by the caller, so
    // no entry references the old blob any more and no node will read it — but
    // the object itself stays in the bucket. `crate::blob` has no
    // delete path at all; `retract` documents the same gap for the
    // artifacts it removes. Reaping locally does not close it.

    {
        let mut guard = cache.write().expect("preagg cache lock poisoned");
        guard.insert(rollup_hash.to_string(), current_refresh_key_value.clone());
    }

    Ok(())
}

// ── Utility ───────────────────────────────────────────────────────────────────

pub fn connector_to_airlayer_dialect(dialect: SqlDialect) -> oxy_airlayer_compat::Dialect {
    match dialect {
        SqlDialect::Snowflake => oxy_airlayer_compat::Dialect::Snowflake,
        SqlDialect::BigQuery => oxy_airlayer_compat::Dialect::BigQuery,
        SqlDialect::DuckDb => oxy_airlayer_compat::Dialect::DuckDB,
        SqlDialect::Postgres => oxy_airlayer_compat::Dialect::Postgres,
        SqlDialect::Other(s) if s.to_lowercase().contains("clickhouse") => {
            oxy_airlayer_compat::Dialect::ClickHouse
        }
        ref unknown => {
            tracing::warn!(
                dialect = ?unknown,
                "preagg: unrecognized connector dialect, falling back to Postgres"
            );
            oxy_airlayer_compat::Dialect::Postgres
        }
    }
}

pub(crate) mod bounded;
mod publish;
mod staging;

#[cfg(test)]
mod tests;
