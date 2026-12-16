//! Re-sealing the values already stored, so each is bound to its row (review
//! gap G16, step three; `internal-docs/2026-12-13-reference-architecture-review.md`).
//!
//! Writing bound values (`super::binding::WRITE_BOUND` and
//! `entity::platform_db::binding::WRITE_BOUND`) binds a value only when it is
//! next written. A value stored before stays unbound, and unbound values can
//! only be refused (step four) once none is left. This walks every sealed
//! column ([`columns::COLUMNS`]) and seals each unbound value again, bound to
//! its row: the same plaintext, under the same key.
//!
//! ## How a row is handled
//!
//! Each column is read in pages of [`Options::batch_size`] rows, in primary-key
//! order (keyset pagination), so a pass holds no long transaction and no lock.
//! For each row ([`decide::decide`]):
//!
//! - **unbound and opens**: sealed bound, and written back only if the row
//!   still holds the value that was read, and the ids and name it is bound to
//!   (compare-and-swap). A concurrent rotation or rename wins; the row is
//!   counted as `changed` and left to the writer, which seals bound itself.
//! - **already bound and opens as this row**: left alone.
//! - **opens neither way**: left alone, counted, and logged by row id (never
//!   by value). Sealed under another key, or copied in from another row.
//!
//! Idempotent and resumable: a second pass finds every value it re-sealed
//! already bound, so an interrupted pass is finished by running it again.
//!
//! ## Off by default: it narrows the revert floor
//!
//! Nothing runs this on its own. It is `oxy reseal-secrets`, run by an
//! operator. A bound value cannot be opened by an image older than the release
//! that first read the bound framing (step one), exactly as for a value written
//! with `WRITE_BOUND` on. So once it has run, the image must not be reverted
//! past step one for any of these columns (`internal-docs/backup-recovery.md`).

mod columns;
mod decide;
mod store;

use std::fmt;

use oxy_shared::errors::OxyError;
use sea_orm::ConnectionTrait;
use uuid::Uuid;

use columns::{COLUMNS, Column};
use decide::{Decision, Resealed, Stored, decide};

/// Rows read per page.
pub const DEFAULT_BATCH_SIZE: u32 = 200;
/// How many ids of values that do not open the report keeps per column. Every
/// one is logged.
const FAILED_IDS_KEPT: usize = 20;

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Rows read per page; at least 1.
    pub batch_size: u32,
    /// Count what would be re-sealed, and write nothing.
    pub dry_run: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            batch_size: DEFAULT_BATCH_SIZE,
            dry_run: false,
        }
    }
}

/// What one pass did to one column.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnReport {
    /// `table.column`.
    pub column: String,
    /// Unbound values now bound (in a dry run: that would be).
    pub resealed: u64,
    pub already_bound: u64,
    /// Values that open neither unbound nor bound to their row.
    pub failed: u64,
    /// Unbound values whose row changed between the read and the write: the
    /// concurrent writer's value was kept.
    pub changed: u64,
    /// Ids of the rows in `failed`, up to [`FAILED_IDS_KEPT`].
    pub failed_ids: Vec<Uuid>,
}

/// What one pass did, per column. A column whose table does not exist in this
/// database is left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub dry_run: bool,
    pub columns: Vec<ColumnReport>,
}

impl Report {
    /// Whether any value failed to open.
    pub fn has_failures(&self) -> bool {
        self.columns.iter().any(|c| c.failed > 0)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let resealed = if self.dry_run {
            "would re-seal"
        } else {
            "re-sealed"
        };
        for c in &self.columns {
            write!(
                f,
                "{}: {resealed} {}, already bound {}, failed {}, changed meanwhile {}",
                c.column, c.resealed, c.already_bound, c.failed, c.changed
            )?;
            if !c.failed_ids.is_empty() {
                let ids: Vec<String> = c.failed_ids.iter().map(Uuid::to_string).collect();
                write!(f, " (failed rows: {})", ids.join(", "))?;
            }
            writeln!(f)?;
        }
        Ok(())
    }
}

/// Where the rows are: Postgres in production ([`store::Postgres`]), a map in
/// the tests.
trait Store {
    async fn table_exists(&self, table: &str) -> Result<bool, OxyError>;
    /// Up to `limit` rows with a value, after `after` in key order.
    async fn page(
        &self,
        column: &Column,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<Stored>, OxyError>;
    /// Store `new` in `row`'s place if the row still holds `row` as read.
    /// Whether it did.
    async fn swap(&self, column: &Column, row: &Stored, new: &Resealed) -> Result<bool, OxyError>;
}

/// Re-seal every unbound value in `db` under `key`, bound to its row. `Err`
/// is a database error or a seal that failed; what was written before it
/// stays, and running again finishes the job.
pub async fn reseal<C: ConnectionTrait>(
    db: &C,
    key: &[u8; 32],
    options: Options,
) -> Result<Report, OxyError> {
    run(&store::Postgres(db), key, options).await
}

async fn run<S: Store>(store: &S, key: &[u8; 32], options: Options) -> Result<Report, OxyError> {
    let mut report = Report {
        dry_run: options.dry_run,
        columns: Vec::new(),
    };
    for column in COLUMNS {
        if !store.table_exists(column.table).await? {
            continue;
        }
        let done = reseal_column(store, key, column, options).await?;
        tracing::info!(
            column = %done.column,
            resealed = done.resealed,
            already_bound = done.already_bound,
            failed = done.failed,
            changed = done.changed,
            dry_run = options.dry_run,
            "re-seal: column done"
        );
        report.columns.push(done);
    }
    Ok(report)
}

async fn reseal_column<S: Store>(
    store: &S,
    key: &[u8; 32],
    column: &Column,
    options: Options,
) -> Result<ColumnReport, OxyError> {
    let batch = options.batch_size.max(1);
    let mut tally = ColumnReport {
        column: column.name(),
        ..ColumnReport::default()
    };
    let pass = Pass {
        store,
        key,
        column,
        options,
    };
    let mut after = None;
    loop {
        let rows = store.page(column, after, batch).await?;
        for row in &rows {
            reseal_row(&pass, row, &mut tally).await?;
        }
        match rows.last() {
            Some(last) if rows.len() >= batch as usize => after = Some(last.id),
            _ => return Ok(tally),
        }
    }
}

/// What every row of one column's pass shares.
struct Pass<'a, S> {
    store: &'a S,
    key: &'a [u8; 32],
    column: &'a Column,
    options: Options,
}

/// Decide for one row and act on it, counting the outcome in `tally`.
async fn reseal_row<S: Store>(
    pass: &Pass<'_, S>,
    row: &Stored,
    tally: &mut ColumnReport,
) -> Result<(), OxyError> {
    let Pass {
        store,
        key,
        column,
        options,
    } = pass;
    match decide(key, column.framing, row)? {
        Decision::AlreadyBound => tally.already_bound += 1,
        Decision::DoesNotOpen => tally.record_failure(row.id),
        Decision::Reseal(_) if options.dry_run => tally.resealed += 1,
        Decision::Reseal(new) => {
            if store.swap(column, row, &new).await? {
                tally.resealed += 1;
            } else {
                tally.changed += 1;
            }
        }
    }
    Ok(())
}

impl ColumnReport {
    /// A value that opens neither way: logged by row id, never by value.
    fn record_failure(&mut self, id: Uuid) {
        tracing::warn!(
            column = %self.column,
            row_id = %id,
            "re-seal: a sealed value opens neither unbound nor bound to its row; left as it is"
        );
        self.failed += 1;
        if self.failed_ids.len() < FAILED_IDS_KEPT {
            self.failed_ids.push(id);
        }
    }
}

#[cfg(test)]
mod tests;
