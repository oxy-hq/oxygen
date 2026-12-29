//! Steps 7 and 8 of a page (pipelines design §5.2): the commit in one
//! Postgres transaction, a lost state CAS, and the end of a run with its
//! `replace` swaps. A second `impl` block of [`super::Page`].

use airway::Schema;
use airway::connector::destinations::airhouse::{LedgerRow, StageSwap, SwapOutcome, swap_load_id};
use sea_orm::TransactionTrait;

use agentic_core::pipeline_manifest::Disposition;
use agentic_core::pipeline_task::PipelinePageTask;

use super::super::state::{
    ResourceRow, ResourceSave, SaveError, load_resource, save_resource_in, with_cursor,
};
use super::{
    Commit, Guard, Landed, Page, PageEnd, PageFailure, RunEnding, RunView, guard, page_seq_i32,
};

impl Page<'_> {
    /// The page after this one, and where the run stands once this one is
    /// saved.
    fn next(
        &self,
        run: &RunView,
        idx: usize,
        has_more: bool,
    ) -> (Option<String>, i32, Option<PipelinePageTask>) {
        let t = self.task();
        if has_more {
            let next = PipelinePageTask {
                page_seq: t.page_seq + 1,
                ..t.clone()
            };
            return (
                Some(t.resource.clone()),
                page_seq_i32(t.page_seq),
                Some(next),
            );
        }
        match self.order.get(idx + 1) {
            Some(resource) => {
                let next = PipelinePageTask {
                    resource: resource.to_string(),
                    page_seq: 1,
                    epoch: run.epochs_at_start.get(*resource).copied().unwrap_or(0),
                    ..t.clone()
                };
                (Some(resource.to_string()), 0, Some(next))
            }
            None => (None, page_seq_i32(t.page_seq), None),
        }
    }

    /// Save a page's new schema on its state row **before** the load, without
    /// moving the cursor (so `cursor_version`, and the page's `load_id`, stay
    /// put). A crash between the load and the commit then replays from the
    /// ledger with the row already holding the tables the load created: the
    /// end-of-run swap reads them there, and a replace stage is never left
    /// out. `Ok(version)` is what the commit expects next; `Err(end)` inside
    /// is a lost CAS that turned out to be a replay. A page that adds nothing
    /// to the schema writes nothing.
    pub(super) async fn save_schema_first(
        &self,
        row: &ResourceRow,
        schema: &Schema,
    ) -> Result<Result<i64, PageEnd>, PageFailure> {
        let unchanged = row
            .schema
            .as_ref()
            .is_some_and(|old| serde_json::to_value(old).ok() == serde_json::to_value(schema).ok());
        if unchanged {
            return Ok(Ok(row.version));
        }
        let t = self.task();
        let saved = save_resource_in(
            self.deps.db,
            self.job.workspace_id,
            &self.pipeline,
            &t.resource,
            ResourceSave {
                state: &row.state,
                schema,
                expected_version: row.version,
                epoch: t.epoch,
                moves_cursor: false,
            },
        )
        .await;
        match saved {
            Ok(()) => Ok(Ok(row.version + 1)),
            Err(SaveError::Conflict { .. }) => {
                let (idx, _) = self.resource()?;
                self.after_conflict(idx).await.map(Err)
            }
            Err(SaveError::Db(e)) => Err(PageFailure::retry("schema_save", e)),
        }
    }

    /// Step 7, in one Postgres transaction, then step 8 after the last page.
    pub(super) async fn commit(
        &self,
        run: &RunView,
        idx: usize,
        row: &ResourceRow,
        load_id: &str,
        landed: Landed,
    ) -> Result<PageEnd, PageFailure> {
        let t = self.task();
        let state = with_cursor(&row.state, &t.resource, landed.cursor.clone());
        let schema = landed
            .schema
            .clone()
            .or_else(|| row.schema.clone())
            .unwrap_or_else(|| Schema::new(&t.resource));
        let (current_resource, current_page_seq, next) = self.next(run, idx, landed.has_more);
        let last = next.is_none();
        let txn = self
            .deps
            .db
            .begin()
            .await
            .map_err(|e| PageFailure::retry("commit", e))?;
        let saved = save_resource_in(
            &txn,
            self.job.workspace_id,
            &self.pipeline,
            &t.resource,
            ResourceSave {
                state: &state,
                schema: &schema,
                expected_version: landed.version,
                epoch: t.epoch,
                moves_cursor: true,
            },
        )
        .await;
        match saved {
            Ok(()) => {}
            Err(SaveError::Conflict { .. }) => {
                let _ = txn.rollback().await;
                return self.after_conflict(idx).await;
            }
            Err(SaveError::Db(e)) => return Err(PageFailure::retry("commit", e)),
        }
        let commit = Commit {
            run_id: t.run_id,
            resource: &t.resource,
            page_seq: page_seq_i32(t.page_seq),
            load_id,
            rows: &landed.rows,
            current_resource,
            current_page_seq,
            next,
        };
        let live = self
            .deps
            .runs
            .commit_in(&txn, commit)
            .await
            .map_err(|e| PageFailure::retry("commit", e))?;
        if !live {
            let _ = txn.rollback().await;
            return Ok(PageEnd::Superseded {
                code: "run_not_live",
            });
        }
        txn.commit()
            .await
            .map_err(|e| PageFailure::retry("commit", e))?;
        if last {
            return self.finish(run, landed.replayed).await;
        }
        Ok(PageEnd::Committed {
            has_more: landed.has_more,
            replayed: landed.replayed,
        })
    }

    /// The state CAS lost (§5.2 step 7). Most often a second claim of this
    /// page (a lease that ran out mid-page) saved first: the run has passed
    /// the page, and this claim ends as the replay it is. Otherwise the run
    /// is gone, or something else moved the row: retried, and the next attempt
    /// reads it again (an epoch that moved supersedes it there).
    async fn after_conflict(&self, idx: usize) -> Result<PageEnd, PageFailure> {
        let Some(run) = self.read_run().await? else {
            return Ok(PageEnd::Superseded {
                code: "run_missing",
            });
        };
        if !run.live {
            return Ok(PageEnd::Superseded {
                code: "run_not_live",
            });
        }
        match guard(&run, &self.order, idx, self.task().page_seq) {
            Guard::Ahead => Err(PageFailure::retry(
                "state_conflict",
                "the resource's state moved under the page; the next attempt reads it again",
            )),
            Guard::Passed | Guard::Finishing => Ok(PageEnd::AlreadyPassed),
        }
    }

    /// Step 8: swap every `replace` resource's stage in, then mark the run
    /// succeeded. Idempotent: each swap has its own ledger row, so a replay
    /// after a crash here installs nothing twice.
    pub(super) async fn finish(
        &self,
        run: &RunView,
        replayed: bool,
    ) -> Result<PageEnd, PageFailure> {
        let t = self.task();
        let replace = self.order.iter().filter(|r| {
            self.job
                .spec
                .resources
                .get(**r)
                .is_some_and(|s| s.disposition == Disposition::Replace)
        });
        for resource in replace {
            if let Some(end) = self.swap(run, resource).await? {
                return Ok(end);
            }
        }
        self.deps
            .runs
            .end(t.run_id, RunEnding::Succeeded)
            .await
            .map_err(|e| PageFailure::retry("run_end", e))?;
        Ok(PageEnd::RunSucceeded { replayed })
    }

    /// One resource's swap. `Some(end)` when the fence or the stage owner
    /// turned it away.
    async fn swap(&self, run: &RunView, resource: &str) -> Result<Option<PageEnd>, PageFailure> {
        let t = self.task();
        let row = load_resource(
            self.deps.db,
            self.job.workspace_id,
            &self.pipeline,
            resource,
        )
        .await
        .map_err(|e| PageFailure::retry("state_read", e))?;
        let Some(schema) = row.schema else {
            return Ok(None);
        };
        let epoch = run.epochs_at_start.get(resource).copied().unwrap_or(0);
        let run_id = t.run_id.to_string();
        let swap = StageSwap {
            pipeline: t.pipeline.clone(),
            resource: resource.to_string(),
            epoch,
            ledger: LedgerRow {
                load_id: swap_load_id(&self.pipeline.pipeline_key(), resource, epoch, &run_id),
                run_id,
                chunk: 0,
                page_seq: 0,
                key_version: "swap".to_string(),
                cursor_out: serde_json::Value::Null,
                has_more: false,
            },
        };
        let outcome = self
            .deps
            .loader
            .swap(&swap, &schema)
            .await
            .map_err(|e| PageFailure::retry("swap_failed", e))?;
        match outcome {
            SwapOutcome::Swapped { .. } | SwapOutcome::AlreadySwapped => Ok(None),
            SwapOutcome::Superseded { .. } => self
                .supersede(
                    "fence_raised",
                    "the resource's fence is above the run's epoch",
                )
                .await
                .map(Some),
            SwapOutcome::StageNotOwned { .. } => self
                .supersede(
                    "stage_not_owned",
                    "another run owns the resource's replace stage",
                )
                .await
                .map(Some),
        }
    }
}
