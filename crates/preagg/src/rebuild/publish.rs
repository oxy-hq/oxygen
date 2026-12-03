//! The publish phase of a rebuild: under the workspace's publish lock,
//! hot-swap the pulled Parquet into place and write the manifest and ledger
//! (or, for a zero-row pull, retract the rollup), then mirror to S3.
//!
//! Nothing bounds or cancels this phase: it changes what is served, so it
//! runs to the end and reports what it actually did (see `bounded`). The
//! lock-held part also runs as its own task, so even a drop from outside (an
//! aborted cycle) cannot split it. A split between the hot-swap and the
//! manifest write would leave the file on disk and the manifest describing
//! different builds, the mismatch the publish lock exists to prevent.
//!
//! The workspace's publish lock is taken before the pull (see
//! `rebuild_rollup`) and handed in here held, so one lock spans pull →
//! hot-swap → manifest → ledger. Rebuilds of a workspace therefore publish in
//! the order they pulled: when two overlapping cycles rebuild the same rollup,
//! an older pull can never overwrite a newer one. The lock is released before
//! the S3 mirrors.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use tokio::sync::OwnedMutexGuard;

use super::staging::StagingFile;
use super::{commit_manifest_and_cache, mirror_manifest_to_s3, mirror_parquet_to_s3};
use crate::blob::PreaggBlobStore;
use crate::ledger as preagg_ledger;
use crate::retract::{Retraction, retract_under_publish_lock};

/// A pulled Parquet waiting in its run-scoped temp file. The file is removed
/// if this is dropped before the hot-swap moves it into place.
pub(super) struct Staged {
    pub(super) staging: StagingFile,
    pub(super) final_path: PathBuf,
}

/// Everything the publish step needs, owned, so it can outlive the rebuild.
pub(super) struct Publish {
    /// `None` when the pull returned zero rows and wrote no file.
    pub(super) staged: Option<Staged>,
    pub(super) entry: oxy_airlayer_compat::preagg::ManifestEntry,
    pub(super) view_name: String,
    pub(super) rollup_name: String,
    pub(super) rollup_hash: String,
    pub(super) current_refresh_key_value: Option<String>,
    pub(super) cache_dir: PathBuf,
    pub(super) database_name: String,
    pub(super) builder_generation: u32,
    pub(super) cache: Arc<RwLock<RefreshKeyCache>>,
    /// Where the mirrors go once the publish is done.
    pub(super) blob: Arc<dyn PreaggBlobStore>,
}

/// What the publish step did.
enum Published {
    /// The Parquet is in place and the manifest points at it.
    Built(oxy_airlayer_compat::preagg::ManifestEntry),
    /// The rollup was empty and was retracted; `true` if a manifest entry was
    /// actually removed, so the manifest needs mirroring.
    Retracted(bool),
}

/// Publish under `lock` (the workspace's publish lock, already held since
/// before the pull), release it, then mirror. `Ok(true)` built, `Ok(false)`
/// retracted as empty.
pub(super) async fn publish_and_mirror(
    p: Publish,
    lock: OwnedMutexGuard<()>,
) -> Result<bool, String> {
    let (view_name, rollup_name, cache_dir, blob) = (
        p.view_name.clone(),
        p.rollup_name.clone(),
        p.cache_dir.clone(),
        Arc::clone(&p.blob),
    );
    let published = tokio::spawn(run(p, lock))
        .await
        .map_err(|e| format!("preagg publish task failed: {e}"))??;

    // Mirroring is outside the lock: it is best-effort network I/O against a
    // manifest already committed locally, and holding a per-workspace lock
    // across an S3 round-trip would serialize every rollup in the workspace
    // behind the slowest upload.
    match published {
        Published::Built(entry) => {
            mirror_parquet_to_s3(&*blob, &entry, &cache_dir).await;
            mirror_manifest_to_s3(&*blob, &cache_dir).await;
            tracing::info!(rollup = %rollup_name, "preagg: rebuild complete");
            Ok(true)
        }
        Published::Retracted(removed) => {
            if removed {
                mirror_manifest_to_s3(&*blob, &cache_dir).await;
            }
            tracing::info!(
                view = %view_name,
                rollup = %rollup_name,
                "preagg: rebuild produced zero rows; retracted every build still serving this \
                 rollup and recorded the empty result so the refresh key still gates the next cycle"
            );
            Ok(false)
        }
    }
}

/// Runs under the workspace's publish lock (`lock`), which it releases when it
/// returns. The lock covers the hot-swap AND the manifest write, not just the
/// manifest write: a concurrent cycle for the same workspace that renamed its
/// Parquet into place between our rename and our manifest write would leave
/// the manifest describing one build and the file on disk another, and the
/// read path trusts the manifest's `refresh_key_value` for freshness, so the
/// mismatch is silent.
async fn run(p: Publish, lock: OwnedMutexGuard<()>) -> Result<Published, String> {
    // Empty rollups (zero-row warehouse result) write no Parquet file.
    // Committing a manifest entry that points to a non-existent file poisons
    // the read path: the next semantic query would match the entry, resolve to
    // `LocalParquet`, and then fail with "Parquet cache file not found", with
    // no warehouse fallback. Skip the commit until a future rebuild produces
    // real rows.
    let Some(staged) = p.staged else {
        // Retract rather than leave the last good build in place. Zero rows is
        // the rollup's CURRENT answer, so an entry pointing at the previous
        // build serves last period's numbers under the Pre-aggregated badge —
        // a freshness lie with no generation bump involved. With the entry
        // gone the query falls back to the warehouse, which is right, and the
        // hash stops being something a builder-generation sweep waits on
        // forever (see `PREAGG_BUILDER_GENERATION`).
        //
        // What is retracted is the ROLLUP, not `rollup_hash`. Nothing was
        // committed for that hash — there is no staged file, so this returns
        // before `commit_manifest_and_cache`, the only place that reaps an
        // entry under a DIFFERENT hash. Retracting by hash alone held only
        // while a hash was stable across rebuilds of an unchanged definition:
        // folding `definition_fingerprint` into `compute_rollup_hash` moves
        // every rollup's hash once, and from then on the hash being built
        // matches nothing while the entry actually being served survives under
        // the old one — exactly the freshness lie above. `Retraction::Empty`
        // carries the `(view, rollup)` identity so the retraction reaches it,
        // through the same `same_rollup_identity` predicate the reap uses.
        //
        // `Retraction::Empty`, not `Wrong`: the artifact goes, but the ATTEMPT
        // stays on record. It is the only surviving evidence that this rollup
        // was evaluated — the manifest's `build_date` and `refresh_key_value`
        // are what the retraction just deleted — and without it a legitimately
        // empty rollup reads as never-built and rebuilds on every cadence tick
        // for as long as it stays empty. The record is keyed on `rollup_hash`,
        // the hash the NEXT cycle will resolve and check staleness for, and
        // `insert_replacing_same_rollup` drops the superseded hash's record in
        // the same write the manifest entry goes in.
        let retracted = retract_under_publish_lock(
            &p.rollup_hash,
            &p.cache_dir,
            p.builder_generation,
            Retraction::Empty {
                view: p.view_name.clone(),
                rollup: p.rollup_name.clone(),
                refresh_key_value: p.current_refresh_key_value.clone(),
            },
            &p.cache,
        )
        .await;
        drop(lock);
        return Ok(Published::Retracted(retracted?));
    };

    crate::local_cache::hot_swap_parquet(staged.staging.path(), &staged.final_path)
        .map_err(|e| e.to_string())?;
    // Renamed into place: it is the published Parquet now, not a leftover.
    staged.staging.disarm();
    commit_manifest_and_cache(
        &p.entry,
        &p.rollup_hash,
        &p.current_refresh_key_value,
        &p.cache_dir,
        &p.database_name,
        &p.cache,
    )
    .await?;
    // Inside the publish lock with the manifest write: the ledger entry and the
    // manifest entry are one publish, and a sweep reading a half-published pair
    // would draw the wrong conclusion about whose artifact is on disk.
    preagg_ledger::record_built(
        &p.cache_dir,
        &p.rollup_hash,
        p.builder_generation,
        &p.view_name,
        &p.rollup_name,
    )
    .await;
    drop(lock);
    Ok(Published::Built(p.entry))
}
