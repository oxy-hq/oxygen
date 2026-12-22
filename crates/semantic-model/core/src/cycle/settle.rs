//! What the cycle does with each rebuild that ran: count it, record it in the
//! generation sweep, resolve a failure, and pick the event that reports it.

use std::path::Path;
use std::sync::{Arc, RwLock};

use agentic_core::preagg_event::PreaggEvent;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;

use crate::generation::{GenerationSweep, resolve_failed_rollup};
use crate::rebuild::RebuildOutcome;
use crate::worker_config::PreaggWorkerConfig;

/// A queued rebuild's rollup: view, rollup, rollup hash.
pub(super) type RollupNames = (String, String, String);

/// One rebuild that ran, and how it ended.
pub(super) type FinishedRebuild = (RollupNames, RebuildOutcome);

/// How the rebuilds a cycle attempted ended.
#[derive(Default)]
pub(super) struct RebuildTally {
    pub(super) succeeded: usize,
    pub(super) failed: usize,
    /// A rollup that rebuilt to zero rows. Its own count because it is neither
    /// outcome: the cycle did its job, and the rollup stopped being served.
    pub(super) retracted: usize,
}

impl RebuildTally {
    /// Settle one rebuild that ran: record it in the sweep, count it, resolve a
    /// failure, and return the event that reports it.
    pub(super) async fn settle(
        &mut self,
        ((view_name, rollup_name, rollup_hash), outcome): FinishedRebuild,
        sweep: &mut GenerationSweep,
        cache_dir: &Path,
        config: &PreaggWorkerConfig,
        cache: &Arc<RwLock<RefreshKeyCache>>,
    ) -> PreaggEvent {
        let result = match outcome {
            RebuildOutcome::Done(result) => result,
            // Cancelled before publishing. It sent `RollupStarted`, so it needs
            // a terminal event or the run page spins on it forever. But nothing
            // was published and the artifact is as it was, so it is not
            // resolved as a failure (no retraction), not counted, and its hash
            // stays pending in the sweep for the next cycle.
            RebuildOutcome::CancelledBeforePublish => {
                return PreaggEvent::RollupFailed {
                    view: view_name,
                    rollup: rollup_name,
                    error: "cancelled before publishing".to_string(),
                };
            }
        };
        // Every outcome goes through the same mapping: both `Ok`s discharge the
        // hash, an `Err` leaves it pending for the retraction below.
        sweep.record(&rollup_hash, &result);
        match result {
            Ok(true) => {
                self.succeeded += 1;
                PreaggEvent::RollupDone {
                    view: view_name,
                    rollup: rollup_name,
                }
            }
            // Counted apart from `succeeded`, and reported as its own event,
            // because the artifact was DELETED: answering "rebuilt N of M" for
            // a rollup that went from Cached to Not built is the run row
            // disagreeing with the table. The tab reads this to clear the row
            // with an explanation instead of spinning until its deadline.
            Ok(false) => {
                self.retracted += 1;
                PreaggEvent::RollupRetracted {
                    view: view_name,
                    rollup: rollup_name,
                }
            }
            Err(e) => {
                self.failed += 1;
                tracing::warn!(
                    view = %view_name,
                    rollup = %rollup_name,
                    error = %e,
                    "preagg rollup rebuild failed"
                );
                resolve_failed_rollup(
                    sweep,
                    &rollup_hash,
                    &view_name,
                    &rollup_name,
                    cache_dir,
                    config,
                    cache,
                )
                .await;
                PreaggEvent::RollupFailed {
                    view: view_name,
                    rollup: rollup_name,
                    error: e,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::{Arc, RwLock};

    use crate::ledger::RollupLedger;
    use agentic_core::preagg_event::PreaggEvent;
    use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;

    use super::RebuildTally;
    use crate::generation::GenerationSweep;
    use crate::rebuild::RebuildOutcome;
    use crate::worker_config::PreaggWorkerConfig;

    /// A rebuild cancelled during its pull had already sent `RollupStarted`,
    /// so it must get a terminal event, but it published nothing: it is not
    /// counted, not resolved as a failure, and its hash stays pending.
    #[tokio::test]
    async fn a_rebuild_cancelled_before_publishing_closes_its_row_and_changes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = PreaggWorkerConfig {
            renewal_threshold: std::time::Duration::from_secs(60),
            workspace_id: uuid::Uuid::nil(),
            schema: "preagg".to_string(),
            database: None,
            manifest_write_lock: Arc::new(tokio::sync::Mutex::new(())),
            blob: Arc::new(crate::blob::NoBucket),
            parquet: Arc::new(crate::warehouse::DuckDbParquetForTests),
            leftover_sweep: false,
            ducklake_catalog: "lake".to_string(),
        };
        let cache = Arc::new(RwLock::new(RefreshKeyCache::new()));
        let hashes: HashSet<String> = ["h".to_string()].into();
        let mut sweep = GenerationSweep::new(hashes.clone(), &hashes, &RollupLedger::default(), 1);
        let mut tally = RebuildTally::default();

        let names = (
            "orders".to_string(),
            "by_status".to_string(),
            "h".to_string(),
        );
        let event = tally
            .settle(
                (names, RebuildOutcome::CancelledBeforePublish),
                &mut sweep,
                dir.path(),
                &config,
                &cache,
            )
            .await;

        match event {
            PreaggEvent::RollupFailed {
                view,
                rollup,
                error,
            } => {
                assert_eq!((view.as_str(), rollup.as_str()), ("orders", "by_status"));
                assert!(error.contains("cancelled before publishing"), "{error}");
            }
            _ => panic!("a started rollup needs a terminal event"),
        }
        assert_eq!(
            (tally.succeeded, tally.failed, tally.retracted),
            (0, 0, 0),
            "a cancelled rebuild was counted"
        );
        assert!(
            sweep.contains("h"),
            "a cancelled rebuild discharged its hash"
        );
    }
}
