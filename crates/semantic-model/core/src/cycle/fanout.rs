//! The second half of a cycle: rebuild every stale rollup, bounded, and settle
//! each as it finishes.

use std::sync::{Arc, RwLock};

use agentic_core::connector::ConnectorProvider;
use agentic_core::delegation::TaskOutcome;
use agentic_core::preagg_event::PreaggEvent;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use tokio::sync::mpsc;

use super::engines::Engines;
use super::rebuild_queue::RebuildQueue;
use super::scan::StaleWork;
use super::settle::{FinishedRebuild, RebuildTally};
use super::{Cycle, REBUILD_TIMEOUT};
use crate::generation::{GenerationSweep, PREAGG_BUILDER_GENERATION, resolve_failed_rollup};
use crate::rebuild::{RebuildContext, rebuild_rollup};

/// A stale rollup's rebuild, owned so it can run on its own task.
struct RebuildJob {
    work: StaleWork,
    today: String,
    provider: Arc<dyn ConnectorProvider>,
    rebuild_ctx: RebuildContext,
    cache: Arc<RwLock<RefreshKeyCache>>,
    event_tx: mpsc::Sender<(String, serde_json::Value)>,
}

impl RebuildJob {
    async fn run(self) -> FinishedRebuild {
        let Self {
            work,
            today,
            provider,
            rebuild_ctx,
            cache,
            event_tx,
        } = self;
        let names = (
            work.view.name.clone(),
            work.rollup.name.clone(),
            work.rollup.hash.clone(),
        );
        // Sent when the rebuild starts. A rollup the cycle's cancel skips
        // before then never shows as started. Every started one gets a
        // terminal event (see `RebuildTally::settle`), including one
        // cancelled while it waits for a permit or its workspace's lock.
        let _ = event_tx
            .send(
                PreaggEvent::RollupStarted {
                    view: work.view.name.clone(),
                    rollup: work.rollup.name.clone(),
                }
                .to_wire(),
            )
            .await;
        let outcome = rebuild_rollup(
            work.view,
            work.rollup,
            work.current_value,
            today,
            provider,
            rebuild_ctx,
            cache,
        )
        .await;
        (names, outcome)
    }
}

/// What the fan-out accumulates while it runs.
struct Fanout {
    sweep: GenerationSweep,
    tally: RebuildTally,
    /// At most `MAX_CONCURRENT_REBUILDS` rebuilds run at once in this process,
    /// and a cancel stops the ones still waiting for a permit.
    set: RebuildQueue<FinishedRebuild>,
}

impl Cycle<'_> {
    /// Rebuild `stale_work` and settle every rebuild that ran.
    pub(super) async fn rebuild_all(
        &self,
        stale_work: Vec<StaleWork>,
        engines: &Engines,
        today: &str,
        sweep: GenerationSweep,
    ) -> (RebuildTally, GenerationSweep) {
        let mut fanout = Fanout {
            sweep,
            tally: RebuildTally::default(),
            set: RebuildQueue::new(self.cancel),
        };
        for work in stale_work {
            if self.cancel.is_cancelled() {
                break;
            }
            self.dispatch(work, engines, today, &mut fanout).await;
        }
        self.join_all(&mut fanout).await;
        (fanout.tally, fanout.sweep)
    }

    async fn dispatch(&self, work: StaleWork, engines: &Engines, today: &str, fanout: &mut Fanout) {
        if let Some(error) = engines.database_error(&work.database_name) {
            self.fail_unreachable(&work, error.clone(), fanout).await;
            return;
        }

        // Present by construction: `Engines::build` made an engine for every
        // database in `stale_work` that resolved, and the one case it skips —
        // a database whose connector failed — was just reported and returned
        // from. A layer that fails to validate still fails the cycle, so no
        // `stale_work` item reaches here without an engine.
        let Some(engine) = engines.engine(&work.database_name) else {
            return;
        };
        let job = RebuildJob {
            rebuild_ctx: self.rebuild_context(&work.database_name, engine),
            provider: Arc::clone(&self.host.ctx),
            cache: Arc::clone(self.cache),
            event_tx: self.event_tx.clone(),
            today: today.to_string(),
            work,
        };
        fanout.set.spawn(job.run());
    }

    /// A rollup whose database is unreachable: the identical `get_connector`
    /// failure `rebuild_rollup` would have returned as `Err` had the pre-loop
    /// happened to succeed, so it resolves identically: same sweep
    /// bookkeeping, same decision about the artifact. Skipping it here is
    /// what used to leave the hash pending and hold the workspace's sweep
    /// open behind one unreachable warehouse.
    async fn fail_unreachable(&self, work: &StaleWork, error: String, fanout: &mut Fanout) {
        fanout.tally.failed += 1;
        resolve_failed_rollup(
            &mut fanout.sweep,
            &work.rollup.hash,
            &work.view.name,
            &work.rollup.name,
            &self.cache_dir,
            self.config,
            self.cache,
        )
        .await;
        self.emit(PreaggEvent::RollupFailed {
            view: work.view.name.clone(),
            rollup: work.rollup.name.clone(),
            error,
        })
        .await;
    }

    fn rebuild_context(
        &self,
        database_name: &str,
        engine: &Arc<oxy_airlayer_compat::SemanticEngine>,
    ) -> RebuildContext {
        RebuildContext {
            schema: self.config.schema.clone(),
            workspace_id: self.config.workspace_id,
            database_name: database_name.to_string(),
            manifest_write_lock: Arc::clone(&self.config.manifest_write_lock),
            engine: Arc::clone(engine),
            builder_generation: PREAGG_BUILDER_GENERATION,
            cancel: self.cancel.clone(),
            pull_timeout: REBUILD_TIMEOUT,
            permits: Arc::clone(crate::rebuild::bounded::process_rebuild_permits()),
            blob: Arc::clone(&self.config.blob),
            parquet: Arc::clone(&self.config.parquet),
        }
    }

    async fn join_all(&self, fanout: &mut Fanout) {
        while let Some(join_result) = fanout.set.join_next().await {
            match join_result {
                // Cancelled before it started: it sent no `RollupStarted`, built
                // and retracted nothing, and is counted in no outcome. Its hash
                // stays pending in the sweep for the next cycle.
                Ok(None) => {}
                Ok(Some(finished)) => {
                    let event = fanout
                        .tally
                        .settle(
                            finished,
                            &mut fanout.sweep,
                            &self.cache_dir,
                            self.config,
                            self.cache,
                        )
                        .await;
                    self.emit(event).await;
                }
                Err(join_err) => {
                    fanout.tally.failed += 1;
                    tracing::warn!(error = %join_err, "preagg rollup task panicked");
                }
            }
        }
    }
}

/// The answer a cycle that rebuilt something gives.
pub(super) fn rebuild_outcome(
    tally: RebuildTally,
    total: usize,
    skipped_suffix: &str,
) -> TaskOutcome {
    // Named, not folded into `succeeded`: a run row reading "rebuilt 3 of 3"
    // for a rollup whose artifact was deleted is the run disagreeing with the
    // table the reader is looking at.
    let RebuildTally {
        succeeded,
        failed,
        retracted,
    } = tally;
    let retracted_suffix = if retracted > 0 {
        format!(", {retracted} retracted as empty")
    } else {
        String::new()
    };
    if failed == 0 {
        TaskOutcome::Done {
            answer: format!(
                "rebuilt {succeeded} of {total} rollups{retracted_suffix}{skipped_suffix}"
            ),
            metadata: None,
        }
    } else {
        TaskOutcome::Failed(format!(
            "{failed} of {total} rollups failed{retracted_suffix}{skipped_suffix}"
        ))
    }
}
