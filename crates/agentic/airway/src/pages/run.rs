//! One page of an app pipeline, step by step (pipelines design §5.2): the
//! `pipeline_page` executor's logic, behind three ports the host implements.
//!
//! | Port | What | Host (phase 2c) |
//! | --- | --- | --- |
//! | [`PageSource`] | step 3, the pull | the app's source function, `persist_result = false` |
//! | [`PageLoader`] | steps 2, 6 and 8 in Airhouse | Airway's `load_page`, `read_page_ledger`, `swap_replace_stage` as the app's loader |
//! | [`RunRecord`] | the run record and the next page | `agentic_runtime::pipeline_run_store` |
//!
//! The state rows are this crate's own ([`super::state`]), and the Postgres
//! transaction of step 7 is opened here, so the state save, the run's
//! progress and the next page's enqueue commit together.
//!
//! **Incremental runs only.** A backfill page (chunk above 0) is refused: the
//! backfill route and its `resume_cursor` are phase 2d.
//!
//! **Resources run in name order** (`PipelineSpec::resource_order`), not the
//! manifest's: the stored manifest is `jsonb`, which keeps no key order.

use std::collections::BTreeMap;

use agentic_core::pipeline_manifest::{
    Disposition, MAX_PAGES_PER_RUN, MAX_RUN_WALL_SECS, PipelineSpec, ResourceSpec,
};
use agentic_core::pipeline_task::PipelinePageTask;
use airway::Schema;
use airway::connector::destinations::airhouse::{
    LedgerEntry, LedgerRow, PageKey, PageLoad, PageOutcome, ResourceLoad, ResourcePage, StageSwap,
    SwapOutcome, page_load_id,
};
use airway::types::Record;
use async_trait::async_trait;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use uuid::Uuid;

use super::key::PipelineRef;
use super::limits::{PageRefused, PageSize, check_page, check_tables};
use super::normalize::normalize;
use super::state::{ResourceRow, load_resource, owned_tables};

/// What a source returned for one page.
#[derive(Debug, Clone)]
pub struct Pulled {
    pub records: Vec<serde_json::Value>,
    pub cursor: serde_json::Value,
    pub has_more: bool,
}

/// Why a page did not commit, in words the run record keeps (§10: no org
/// data, so a source's message is cut to the record's 300 characters).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageFailure {
    pub code: &'static str,
    pub message: String,
    /// Retried by the page task's policy. A page the source or the limits
    /// refused, or whose state CAS conflicted, is not (§5.5, §11.2).
    pub retryable: bool,
}

/// The longest failure message a page hands on. It reaches Oxy's Postgres
/// (the run record's `error_text`, the task's outcome), and a destination's
/// error can quote a row value: 300 characters, as the run record keeps (§10).
pub const MAX_FAILURE_CHARS: usize = 300;

impl PageFailure {
    pub fn retry(code: &'static str, message: impl std::fmt::Display) -> Self {
        Self {
            code,
            message: capped(message),
            retryable: true,
        }
    }

    pub fn refuse(code: &'static str, message: impl std::fmt::Display) -> Self {
        Self {
            code,
            message: capped(message),
            retryable: false,
        }
    }
}

/// The message with its credentials redacted (`oxy_config::redact`), then
/// cut to [`MAX_FAILURE_CHARS`]. Redacted first: a cut inside a DSN would leave
/// a password the redactor no longer recognises as one. A destination's error
/// can carry the connection string it failed on, and this text reaches the
/// run record, the status route and the queue's failure list.
fn capped(message: impl std::fmt::Display) -> String {
    oxy_config::redact::redact_credentials(&message.to_string())
        .chars()
        .take(MAX_FAILURE_CHARS)
        .collect()
}

impl From<PageRefused> for PageFailure {
    fn from(r: PageRefused) -> Self {
        Self::refuse(r.code, r.message)
    }
}

/// Step 3: the pull.
#[async_trait]
pub trait PageSource: Send + Sync {
    async fn pull(
        &self,
        resource: &str,
        cursor: Option<&serde_json::Value>,
    ) -> Result<Pulled, PageFailure>;
}

/// Steps 2, 6 and 8, in Airhouse. `Err` is the destination's message.
#[async_trait]
pub trait PageLoader: Send + Sync {
    async fn read_ledger(
        &self,
        pipeline: &str,
        resource: &str,
        load_id: &str,
    ) -> Result<Option<LedgerEntry>, String>;
    async fn load(&self, page: &PageLoad, schema: &Schema) -> Result<PageOutcome, String>;
    async fn swap(&self, swap: &StageSwap, schema: &Schema) -> Result<SwapOutcome, String>;
}

/// The run record, as a page reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunView {
    pub live: bool,
    pub run_seq: i64,
    pub epochs_at_start: BTreeMap<String, i64>,
    /// `None`: every resource is done.
    pub current_resource: Option<String>,
    /// The last page of `current_resource` saved; 0 for none.
    pub current_page_seq: i32,
    pub pages_done: i32,
    pub age_secs: i64,
}

/// Where a committed page leaves its run, and the page that comes next.
#[derive(Debug, Clone, PartialEq)]
pub struct Commit<'a> {
    pub run_id: Uuid,
    pub resource: &'a str,
    pub page_seq: i32,
    pub load_id: &'a str,
    pub rows: &'a BTreeMap<String, i64>,
    pub current_resource: Option<String>,
    pub current_page_seq: i32,
    pub next: Option<PipelinePageTask>,
}

/// How a run ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEnding {
    Succeeded,
    Failed { code: String, text: String },
    Superseded { code: String, text: String },
}

/// The run record and the queue.
#[async_trait]
pub trait RunRecord: Send + Sync {
    async fn read(&self, run_id: Uuid) -> Result<Option<RunView>, String>;
    /// The run's side of step 7, on its transaction. `false`: the run is no
    /// longer live, and the caller rolls back.
    async fn commit_in(
        &self,
        txn: &DatabaseTransaction,
        commit: Commit<'_>,
    ) -> Result<bool, String>;
    /// End the run if it is still live.
    async fn end(&self, run_id: Uuid, ending: RunEnding) -> Result<(), String>;
}

/// What one page did.
#[derive(Debug, Clone, PartialEq)]
pub enum PageEnd {
    /// The page committed; the next is queued when `has_more`, or the next
    /// resource's first.
    Committed {
        has_more: bool,
        replayed: bool,
    },
    /// The page committed and was its run's last: the run succeeded.
    RunSucceeded {
        replayed: bool,
    },
    /// The run record had already passed the page: nothing moved (the
    /// sequence guard, §5.2 step 1).
    AlreadyPassed,
    /// A reset, a rewind, a newer run's stage or a run no longer live: nothing
    /// moved, nothing queued.
    Superseded {
        code: &'static str,
    },
    Failed(PageFailure),
}

/// Everything a page reads beyond its task.
pub struct PageJob<'a> {
    pub workspace_id: Uuid,
    pub task: &'a PipelinePageTask,
    /// The pipeline as the build the environment serves declares it.
    pub spec: &'a PipelineSpec,
}

/// The host's ports and the Postgres the state rows are in.
pub struct PageDeps<'a> {
    pub db: &'a DatabaseConnection,
    pub source: &'a dyn PageSource,
    pub loader: &'a dyn PageLoader,
    pub runs: &'a dyn RunRecord,
}

/// Run one page (module docs). A failure that ends the run marks the run
/// before it returns; a retryable one leaves it to the next attempt.
pub async fn run_page(deps: &PageDeps<'_>, job: &PageJob<'_>) -> PageEnd {
    match Page::new(deps, job).and_then_run().await {
        Ok(end) => end,
        Err(failure) => {
            if !failure.retryable {
                let ending = RunEnding::Failed {
                    code: failure.code.to_string(),
                    text: failure.message.clone(),
                };
                let _ = deps.runs.end(job.task.run_id, ending).await;
            }
            PageEnd::Failed(failure)
        }
    }
}

/// Where the sequence guard puts a page against its run's saved position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Guard {
    /// Not yet saved: run it.
    Ahead,
    /// Saved already: a replay of a committed page.
    Passed,
    /// Every resource is done but the run is live: the last page committed
    /// and its end-of-run step did not finish. Run that step again.
    Finishing,
}

/// The sequence guard (§5.2 step 1): `(resource index, page_seq)` against the
/// run's `(current_resource, current_page_seq)`, in name order.
fn guard(run: &RunView, order: &[&str], idx: usize, page_seq: u32) -> Guard {
    let Some(current) = run.current_resource.as_deref() else {
        return Guard::Finishing;
    };
    let cur_idx = order.iter().position(|r| *r == current).unwrap_or(0);
    let saved = i64::from(run.current_page_seq);
    if idx < cur_idx || (idx == cur_idx && i64::from(page_seq) <= saved) {
        Guard::Passed
    } else {
        Guard::Ahead
    }
}

/// What step 6 left for step 7.
struct Landed {
    cursor: serde_json::Value,
    has_more: bool,
    rows: BTreeMap<String, i64>,
    /// The resource's schema after the page: `None` keeps the row's.
    schema: Option<Schema>,
    /// The state row's version the commit expects: the row's as read, or one
    /// more when the page saved its schema first.
    version: i64,
    replayed: bool,
}

fn rows_of(rows: &BTreeMap<String, usize>) -> BTreeMap<String, i64> {
    rows.iter()
        .map(|(t, n)| (t.clone(), i64::try_from(*n).unwrap_or(i64::MAX)))
        .collect()
}

fn landed_from_ledger(entry: LedgerEntry, schema: Option<Schema>, version: i64) -> Landed {
    Landed {
        cursor: entry.cursor_out,
        has_more: entry.has_more,
        rows: BTreeMap::new(),
        schema,
        version,
        replayed: true,
    }
}

/// One page in flight.
struct Page<'a> {
    deps: &'a PageDeps<'a>,
    job: &'a PageJob<'a>,
    pipeline: PipelineRef,
    order: Vec<&'a str>,
}

impl<'a> Page<'a> {
    fn new(deps: &'a PageDeps<'a>, job: &'a PageJob<'a>) -> Self {
        let t = job.task;
        Self {
            deps,
            job,
            pipeline: PipelineRef::new(t.app_id, &t.env, &t.pipeline),
            order: job.spec.resource_order(),
        }
    }

    fn task(&self) -> &PipelinePageTask {
        self.job.task
    }

    async fn and_then_run(self) -> Result<PageEnd, PageFailure> {
        let t = self.task();
        if t.chunk != 0 {
            return Err(PageFailure::refuse(
                "backfill_not_supported",
                "a backfill page reached a release that runs incremental pages only",
            ));
        }
        let (idx, spec) = self.resource()?;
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
        match guard(&run, &self.order, idx, t.page_seq) {
            Guard::Passed => return Ok(PageEnd::AlreadyPassed),
            Guard::Finishing => return self.finish(&run, true).await,
            Guard::Ahead => {}
        }
        check_run_limits(&run)?;
        let row = load_resource(
            self.deps.db,
            self.job.workspace_id,
            &self.pipeline,
            &t.resource,
        )
        .await
        .map_err(|e| PageFailure::retry("state_read", e))?;
        if row.epoch != t.epoch {
            return self
                .supersede(
                    "epoch_moved",
                    "a reset or rewind ran after the page was queued",
                )
                .await;
        }
        let load_id = self.load_id(spec, &row);
        let ledger = self
            .deps
            .loader
            .read_ledger(&t.pipeline, &t.resource, &load_id)
            .await
            .map_err(|e| PageFailure::retry("ledger_read", e))?;
        let landed = match ledger {
            // The page saved its schema before it loaded, so the row holds it.
            Some(entry) => landed_from_ledger(entry, None, row.version),
            None => match self.pull_and_load(&run, spec, &row, &load_id).await? {
                Ok(landed) => landed,
                Err(end) => return Ok(end),
            },
        };
        self.commit(&run, idx, &row, &load_id, landed).await
    }

    fn resource(&self) -> Result<(usize, &'a ResourceSpec), PageFailure> {
        let t = self.task();
        let idx = self.order.iter().position(|r| *r == t.resource);
        match (idx, self.job.spec.resources.get(&t.resource)) {
            (Some(idx), Some(spec)) => Ok((idx, spec)),
            _ => Err(PageFailure::refuse(
                "resource_not_in_build",
                format!(
                    "resource {:?} is not in the pipeline the environment's build declares",
                    t.resource
                ),
            )),
        }
    }

    async fn read_run(&self) -> Result<Option<RunView>, PageFailure> {
        self.deps
            .runs
            .read(self.task().run_id)
            .await
            .map_err(|e| PageFailure::retry("run_read", e))
    }

    /// End the run superseded (the backstop of the control task, §5.2 step 1)
    /// and the page with it.
    async fn supersede(&self, code: &'static str, text: &str) -> Result<PageEnd, PageFailure> {
        let ending = RunEnding::Superseded {
            code: code.to_string(),
            text: text.to_string(),
        };
        self.deps
            .runs
            .end(self.task().run_id, ending)
            .await
            .map_err(|e| PageFailure::retry("run_end", e))?;
        Ok(PageEnd::Superseded { code })
    }

    /// Step 2's key: the epoch and `cursor_version` the page starts from; a
    /// `replace` resource adds its run (§5.2 step 2).
    fn load_id(&self, spec: &ResourceSpec, row: &ResourceRow) -> String {
        let t = self.task();
        let run = t.run_id.to_string();
        let replace = (spec.disposition == Disposition::Replace).then_some(run.as_str());
        page_load_id(
            &self.pipeline.pipeline_key(),
            &t.resource,
            t.epoch,
            &PageKey::Incremental {
                cursor_version: row.cursor_version,
            },
            replace,
        )
    }

    /// Steps 3 to 6. `Err(end)` inside `Ok` is a page the fence or the stage
    /// owner turned away.
    async fn pull_and_load(
        &self,
        run: &RunView,
        spec: &ResourceSpec,
        row: &ResourceRow,
        load_id: &str,
    ) -> Result<Result<Landed, PageEnd>, PageFailure> {
        let t = self.task();
        let cursor = row.cursor(&t.resource);
        let pulled = self.deps.source.pull(&t.resource, cursor.as_ref()).await?;
        check_page(
            &t.resource,
            PageSize::of(&pulled.records, &pulled.cursor),
            self.job.spec.limits(),
        )?;
        let records = objects(pulled.records)?;
        let normalized = normalize(&t.resource, spec, records, load_id, row.schema.clone())?;
        check_tables(&t.resource, normalized.tables.tables.len())?;
        self.check_owners(&normalized.schema).await?;
        let version = match self.save_schema_first(row, &normalized.schema).await? {
            Ok(version) => version,
            Err(end) => return Ok(Err(end)),
        };
        let page = PageLoad {
            pipeline: t.pipeline.clone(),
            resources: vec![ResourcePage {
                resource: t.resource.clone(),
                epoch: t.epoch,
                ledger: LedgerRow {
                    load_id: load_id.to_string(),
                    run_id: t.run_id.to_string(),
                    chunk: i64::from(t.chunk),
                    page_seq: i64::from(t.page_seq),
                    key_version: PageKey::Incremental {
                        cursor_version: row.cursor_version,
                    }
                    .key_version(),
                    cursor_out: pulled.cursor.clone(),
                    has_more: pulled.has_more,
                },
                tables: normalized.tables,
                starts_replace_stage: spec.disposition == Disposition::Replace && t.page_seq == 1,
                run_seq: run.run_seq,
            }],
        };
        let outcome = self
            .deps
            .loader
            .load(&page, &normalized.schema)
            .await
            .map_err(|e| PageFailure::retry("load_failed", e))?;
        let pulled = (pulled.cursor, pulled.has_more);
        self.landed(outcome, pulled, normalized.schema, version)
            .await
    }

    /// What step 6's outcome leaves for step 7. `Err(end)` inside `Ok` is a
    /// page the fence or the stage owner turned away.
    async fn landed(
        &self,
        outcome: PageOutcome,
        (cursor, has_more): (serde_json::Value, bool),
        schema: Schema,
        version: i64,
    ) -> Result<Result<Landed, PageEnd>, PageFailure> {
        let schema = Some(schema);
        match outcome {
            PageOutcome::Committed(outcomes) => {
                let t = self.task();
                let load = outcomes.into_iter().find(|o| o.resource == t.resource);
                Ok(Ok(match load.map(|o| o.load) {
                    Some(ResourceLoad::AlreadyLoaded(entry)) => {
                        landed_from_ledger(entry, schema, version)
                    }
                    Some(ResourceLoad::Loaded { rows }) => Landed {
                        cursor,
                        has_more,
                        rows: rows_of(&rows),
                        schema,
                        version,
                        replayed: false,
                    },
                    None => {
                        return Err(PageFailure::retry(
                            "load_incomplete",
                            "the load committed without an outcome for the page's resource",
                        ));
                    }
                }))
            }
            PageOutcome::Superseded { .. } => self
                .supersede(
                    "fence_raised",
                    "the resource's fence is above the page's epoch",
                )
                .await
                .map(Err),
            PageOutcome::StageNotOwned { .. } => self
                .supersede(
                    "stage_not_owned",
                    "a newer run owns the resource's replace stage",
                )
                .await
                .map(Err),
        }
    }

    /// §5.5: no table may belong to two resources.
    async fn check_owners(&self, schema: &Schema) -> Result<(), PageFailure> {
        let t = self.task();
        let owners = owned_tables(self.deps.db, self.job.workspace_id, &self.pipeline)
            .await
            .map_err(|e| PageFailure::retry("state_read", e))?;
        for table in schema.tables.keys() {
            if let Some(owner) = owners.get(table).filter(|o| **o != t.resource) {
                return Err(PageFailure::refuse(
                    "table_owned_by_other_resource",
                    format!("table {table:?} belongs to resource {owner:?}; a move needs a reset"),
                ));
            }
        }
        Ok(())
    }
}

fn page_seq_i32(page_seq: u32) -> i32 {
    i32::try_from(page_seq).unwrap_or(i32::MAX)
}

/// A run past its page or wall-clock limit (§5.3) fails, not this page alone.
fn check_run_limits(run: &RunView) -> Result<(), PageFailure> {
    if u32::try_from(run.pages_done).unwrap_or(0) >= MAX_PAGES_PER_RUN {
        return Err(PageFailure::refuse(
            "run_too_many_pages",
            format!("the run reached {MAX_PAGES_PER_RUN} pages"),
        ));
    }
    if run.age_secs > MAX_RUN_WALL_SECS {
        return Err(PageFailure::refuse(
            "run_too_long",
            format!("the run passed {} hours", MAX_RUN_WALL_SECS / 3600),
        ));
    }
    Ok(())
}

/// The page's records as rows: each must be a JSON object.
fn objects(records: Vec<serde_json::Value>) -> Result<Vec<Record>, PageFailure> {
    records
        .into_iter()
        .enumerate()
        .map(|(i, v)| match v {
            serde_json::Value::Object(map) => Ok(map),
            _ => Err(PageFailure::refuse(
                "record_not_object",
                format!("record {i} of the page is not a JSON object"),
            )),
        })
        .collect()
}

// Step 7 and step 8: the commit, a lost CAS, and the end of a run.
mod commit;

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
