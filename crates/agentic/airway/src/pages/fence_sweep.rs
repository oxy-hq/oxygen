//! Clear the page fences a deleted app left in its Airhouse schema
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §5.7, §11.12).
//!
//! A fence row carries no app id: `_aw_fence__<pipeline>` lives in the schema
//! the app's slug and environment name (`app_<writer>`, or its sibling), so
//! an app that takes the slug after the delete writes the same table. Which
//! rows may go therefore depends on who writes the schema now, and the host
//! answers that ([`OwnerCheck`]) from Postgres. [`decide`] is the rule:
//!
//! | who writes the schema now | what goes | why it is safe |
//! | --- | --- | --- |
//! | nobody | every row | no live app writes the table; the dead app's pages are past the grace period |
//! | apps that never reset or rewound the pipeline, every state epoch 0 | rows with `epoch > 0` | such an app only ever writes the fence at epoch 0, so a row above 0 is a dead app's. Its own rows, at 0, stay with their stage owners |
//! | an app that reset or rewound it, or whose epoch moved | nothing | its fence may be ahead of its Postgres epoch on purpose (a reset whose task died after the raise), and lowering that would let its pre-reset pages load |
//!
//! Before any of that, another deleted app that wrote the same schema and is
//! still inside its own grace period makes the sweep wait ([`Clear::Wait`]):
//! its fence may be guarding a page of its own that can still commit.
//!
//! **The order closes the race with a new app.** Per fence table, in one
//! Airhouse transaction: read the table (which pins the snapshot), then ask
//! the host, then delete, then commit. A fence write by another app that
//! committed before the read needed that app's row (and for a reset, its
//! request row) to exist first, so the host's check, which runs after the
//! read, sees it. A fence write that commits after the read conflicts with
//! the delete under DuckLake's rule (§5.7): if it commits first, this
//! transaction's delete meets its insert and is refused; if this one commits
//! first, its real delete refuses the overlapping write, which re-runs and
//! reads the table fresh. A refused sweep re-runs from the read, check
//! included.
//!
//! **Only rows.** The sweep never creates or drops a table or a schema: it
//! lists the fence tables from `information_schema` first, so a schema or
//! table that is not there is nothing to do. The app's data tables and its
//! ledger are not touched; what to keep of a deleted app's data is a separate
//! policy. A fence table left empty reads as epoch 0 for every resource,
//! exactly as a missing row does.
//!
//! **Why a bare delete is enough.** Every page and control write of the fence
//! is a delete and an insert in one transaction, so that of two overlapping
//! writers the later committer is refused. The sweep only deletes. Against a
//! page or a raise, its real delete conflicts in both orders, as above. A
//! sweep that matches no row writes nothing, commits nothing and refuses
//! nobody, which is also what makes a second sweep of the same table a
//! no-op.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio_postgres::Client;

use super::fence::{MAX_ATTEMPTS, connect, exec, is_conflict, lit, qid, rows};
use crate::destination_factory::CredentialProvider;

/// What starts every fence table's name (Airway's `fence_table_name`).
pub const FENCE_TABLE_PREFIX: &str = "_aw_fence__";

/// Which rows of one fence table may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    /// Every row: no live app writes the schema.
    All,
    /// The rows above epoch 0: the apps that write the schema never moved
    /// the pipeline's epoch.
    AboveEpochZero,
    /// None: an app that writes the schema moved the pipeline's epoch.
    Keep,
    /// None yet: another deleted app that wrote the schema is still inside
    /// its grace period, so a page of it may still commit and its fence must
    /// stay. The host asks again later.
    Wait,
}

/// What a live app that writes the schema has done with the pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OwnerFootprint {
    /// It has a reset or rewind run of the pipeline, in any status.
    pub controls: bool,
    /// The highest epoch of its state rows for the pipeline.
    pub max_epoch: i64,
}

/// The rule of the module docs, for the live apps that write the schema.
/// `deleted_in_grace`: another deleted app that wrote the schema is still
/// inside its grace period.
pub fn decide(owners: &[OwnerFootprint], deleted_in_grace: bool) -> Clear {
    if deleted_in_grace {
        Clear::Wait
    } else if owners.is_empty() {
        Clear::All
    } else if owners.iter().all(|o| !o.controls && o.max_epoch == 0) {
        Clear::AboveEpochZero
    } else {
        Clear::Keep
    }
}

/// The host's answer for one pipeline, asked inside the sweep's
/// transaction, after its read.
#[async_trait]
pub trait OwnerCheck: Send + Sync {
    async fn clear_for(&self, pipeline: &str) -> Result<Clear, String>;
}

/// What the sweep did to one fence table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSwept {
    pub pipeline: String,
    pub clear: Clear,
    /// The rows deleted.
    pub deleted: u64,
}

/// The fence tables of `dataset`, from the catalog: no DDL.
pub(crate) fn list_sql(dataset: &str) -> String {
    format!(
        "SELECT table_name FROM information_schema.tables \
         WHERE table_schema = {} AND starts_with(table_name, {}) ORDER BY table_name",
        lit(dataset),
        lit(FENCE_TABLE_PREFIX)
    )
}

fn fence(dataset: &str, pipeline: &str) -> String {
    format!(
        "{}.{}",
        qid(dataset),
        qid(&format!("{FENCE_TABLE_PREFIX}{pipeline}"))
    )
}

/// The read that pins the snapshot: every row, and the rows above epoch 0.
pub(crate) fn count_sql(dataset: &str, pipeline: &str) -> String {
    format!(
        "SELECT CAST(count(*) AS VARCHAR), \
         CAST(count(CASE WHEN \"epoch\" > 0 THEN 1 END) AS VARCHAR) FROM {}",
        fence(dataset, pipeline)
    )
}

/// The delete for `clear`; `None` for [`Clear::Keep`].
pub(crate) fn delete_sql(dataset: &str, pipeline: &str, clear: Clear) -> Option<String> {
    let table = fence(dataset, pipeline);
    match clear {
        Clear::All => Some(format!("DELETE FROM {table}")),
        Clear::AboveEpochZero => Some(format!("DELETE FROM {table} WHERE \"epoch\" > 0")),
        Clear::Keep | Clear::Wait => None,
    }
}

/// How many rows `clear` deletes, from the read's two counts.
pub(crate) fn matched(clear: Clear, all: u64, above_zero: u64) -> u64 {
    match clear {
        Clear::All => all,
        Clear::AboveEpochZero => above_zero,
        Clear::Keep | Clear::Wait => 0,
    }
}

/// The pipeline a fence table belongs to.
pub(crate) fn pipeline_of(table: &str) -> Option<&str> {
    table
        .strip_prefix(FENCE_TABLE_PREFIX)
        .filter(|p| !p.is_empty())
}

/// The sweep over one schema, on a credential that may write it (the
/// pipeline loader's, which the page and the raise use too).
pub struct AirhouseFenceSweep {
    dataset: String,
    provider: Arc<dyn CredentialProvider>,
}

impl AirhouseFenceSweep {
    pub fn new(dataset: &str, provider: Arc<dyn CredentialProvider>) -> Self {
        Self {
            dataset: dataset.to_string(),
            provider,
        }
    }

    /// Clear every fence table of the schema as `check` allows. A table
    /// whose transaction is refused more than [`MAX_ATTEMPTS`] times fails
    /// the sweep; the tables before it stay cleared, and a later sweep finds
    /// them empty.
    pub async fn sweep(&self, check: &dyn OwnerCheck) -> Result<Vec<TableSwept>, String> {
        let c = connect(self.provider.as_ref()).await?;
        let mut out = Vec::new();
        for row in rows(&c, &list_sql(&self.dataset)).await? {
            let Some(pipeline) = row.first().cloned().flatten() else {
                continue;
            };
            let Some(pipeline) = pipeline_of(&pipeline).map(str::to_string) else {
                continue;
            };
            out.push(self.sweep_table(&c, &pipeline, check).await?);
        }
        Ok(out)
    }

    async fn sweep_table(
        &self,
        c: &Client,
        pipeline: &str,
        check: &dyn OwnerCheck,
    ) -> Result<TableSwept, String> {
        let mut attempt = 1;
        loop {
            match self.sweep_once(c, pipeline, check).await {
                Err(e) if is_conflict(&e) && attempt < MAX_ATTEMPTS => {
                    tokio::time::sleep(Duration::from_millis(50 * u64::from(attempt))).await;
                    attempt += 1;
                }
                other => return other,
            }
        }
    }

    /// One attempt: read, ask, delete, commit (module docs).
    async fn sweep_once(
        &self,
        c: &Client,
        pipeline: &str,
        check: &dyn OwnerCheck,
    ) -> Result<TableSwept, String> {
        exec(c, "BEGIN TRANSACTION").await?;
        let body = async {
            let counts = rows(c, &count_sql(&self.dataset, pipeline)).await?;
            let count = |i: usize| -> u64 {
                counts
                    .first()
                    .and_then(|r| r.get(i).cloned().flatten())
                    .and_then(|n| n.trim().parse().ok())
                    .unwrap_or(0)
            };
            let (all, above_zero) = (count(0), count(1));
            // An empty table has nothing to clear: no need to ask.
            let clear = if all == 0 {
                Clear::All
            } else {
                check.clear_for(pipeline).await?
            };
            let deleted = matched(clear, all, above_zero);
            match delete_sql(&self.dataset, pipeline, clear).filter(|_| deleted > 0) {
                Some(delete) => {
                    exec(c, &delete).await?;
                    exec(c, "COMMIT").await?;
                }
                None => exec(c, "ROLLBACK").await?,
            }
            Ok::<_, String>(TableSwept {
                pipeline: pipeline.to_string(),
                clear,
                deleted,
            })
        }
        .await;
        if body.is_err() {
            let _ = exec(c, "ROLLBACK").await;
        }
        body
    }
}

#[cfg(test)]
#[path = "fence_sweep_tests.rs"]
mod tests;
