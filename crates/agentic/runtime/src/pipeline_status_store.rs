//! What an operator reads of an app pipeline's run record and schedule
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §8.1,
//! `GET …/pipelines/{p}`): its live runs, its last ended run and its cron
//! row. Reads only.
//!
//! Nothing here is org data (§10): ids, counts, table names, timestamps and
//! the run's capped error, as `pipeline_run_store` writes them.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryResult, Value};
use uuid::Uuid;

use crate::entity::schedule;
use crate::migration::LIVE_CONTROL_PREDICATE;
use crate::pipeline_run_store::{LIVE, db_err, stmt};
use crate::pipeline_schedule::{PIPELINE_TARGET_KIND, PipelineScheduleRef};

/// One `pipeline_runs` row, as a status read shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSummary {
    pub id: Uuid,
    /// `incremental`, `backfill`, `reset` or `rewind`.
    pub kind: String,
    /// `scheduled`, `manual`, …
    pub trigger: String,
    /// `queued`, `running`, `succeeded`, `failed` or `superseded`.
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub pages_done: i32,
    pub current_resource: Option<String>,
    /// Fires and run requests a live run absorbed.
    pub coalesced_fires: i32,
    pub rows_by_table: BTreeMap<String, i64>,
    pub error_code: Option<String>,
    pub error_text: Option<String>,
    /// The latest failed attempt of one of the run's pages, retried or not.
    pub last_page_error: Option<PageErrorSummary>,
}

/// A run's latest failed page attempt (`pipeline_run_store::record_page_error`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageErrorSummary {
    pub code: String,
    /// At most 300 characters, credentials redacted.
    pub text: Option<String>,
    pub resource: Option<String>,
    /// From 1; `None` when the page could not read its queue row.
    pub attempt: Option<i32>,
    pub at: DateTime<Utc>,
}

const SUMMARY_COLUMNS: &str = "id, kind, trigger, status, created_at, started_at, finished_at, \
     pages_done, current_resource, coalesced_fires, rows_by_table, error_code, error_text, \
     last_page_error_code, last_page_error_text, last_page_error_resource, \
     last_page_error_attempt, last_page_error_at";

fn page_error(row: &QueryResult) -> Result<Option<PageErrorSummary>, DbErr> {
    let code: Option<String> = row.try_get("", "last_page_error_code")?;
    let at: Option<DateTime<Utc>> = row.try_get("", "last_page_error_at")?;
    let (Some(code), Some(at)) = (code, at) else {
        return Ok(None);
    };
    Ok(Some(PageErrorSummary {
        code,
        text: row.try_get("", "last_page_error_text")?,
        resource: row.try_get("", "last_page_error_resource")?,
        attempt: row.try_get("", "last_page_error_attempt")?,
        at,
    }))
}

fn summary(row: &QueryResult) -> Result<RunSummary, DbErr> {
    let rows: serde_json::Value = row.try_get("", "rows_by_table")?;
    Ok(RunSummary {
        id: row.try_get("", "id")?,
        kind: row.try_get("", "kind")?,
        trigger: row.try_get("", "trigger")?,
        status: row.try_get("", "status")?,
        created_at: row.try_get("", "created_at")?,
        started_at: row.try_get("", "started_at")?,
        finished_at: row.try_get("", "finished_at")?,
        pages_done: row.try_get("", "pages_done")?,
        current_resource: row.try_get("", "current_resource")?,
        coalesced_fires: row.try_get("", "coalesced_fires")?,
        rows_by_table: if rows.is_null() {
            BTreeMap::new()
        } else {
            serde_json::from_value(rows).map_err(db_err)?
        },
        error_code: row.try_get("", "error_code")?,
        error_text: row.try_get("", "error_text")?,
        last_page_error: page_error(row)?,
    })
}

/// A pipeline's runs, as a status read shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PipelineRuns {
    /// Every queued or running run of any kind, oldest first: at most one
    /// incremental, one backfill and one reset or rewind.
    pub live: Vec<RunSummary>,
    /// The run of any kind that was created last among those that ended.
    pub last: Option<RunSummary>,
}

fn pipeline_values((app_id, env, pipeline): (Uuid, &str, &str)) -> Vec<Value> {
    vec![app_id.into(), env.into(), pipeline.into()]
}

/// The live runs and the last ended run of `pipeline` of `app_id` in `env`.
/// Both read the `(app_id, environment, pipeline, created_at)` index.
pub async fn pipeline_runs<C: ConnectionTrait>(
    db: &C,
    target: (Uuid, &str, &str),
) -> Result<PipelineRuns, DbErr> {
    let live_statuses = format!("'{}', '{}'", LIVE[0], LIVE[1]);
    let live_sql = format!(
        "SELECT {SUMMARY_COLUMNS} FROM pipeline_runs \
          WHERE app_id = $1 AND environment = $2 AND pipeline = $3 \
            AND status IN ({live_statuses}) \
          ORDER BY created_at"
    );
    let last_sql = format!(
        "SELECT {SUMMARY_COLUMNS} FROM pipeline_runs \
          WHERE app_id = $1 AND environment = $2 AND pipeline = $3 \
            AND status NOT IN ({live_statuses}) \
          ORDER BY created_at DESC LIMIT 1"
    );
    let live = db
        .query_all_raw(stmt(&live_sql, pipeline_values(target)))
        .await?
        .iter()
        .map(summary)
        .collect::<Result<Vec<_>, _>>()?;
    let last = db
        .query_one_raw(stmt(&last_sql, pipeline_values(target)))
        .await?
        .map(|r| summary(&r))
        .transpose()?;
    Ok(PipelineRuns { live, last })
}

/// The id of `pipeline`'s live reset or rewind, if one is queued or running.
pub async fn live_control_id<C: ConnectionTrait>(
    db: &C,
    target: (Uuid, &str, &str),
) -> Result<Option<Uuid>, DbErr> {
    let sql = format!(
        "SELECT id FROM pipeline_runs \
          WHERE app_id = $1 AND environment = $2 AND pipeline = $3 \
            AND {LIVE_CONTROL_PREDICATE} \
          LIMIT 1"
    );
    db.query_one_raw(stmt(&sql, pipeline_values(target)))
        .await?
        .map(|r| r.try_get("", "id"))
        .transpose()
}

/// The cron row of `target` in `workspace_id`, if the pipeline declares a
/// schedule (`custom_apps_env_schedules::reconcile` writes one only then).
pub async fn schedule_row<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    target: PipelineScheduleRef<'_>,
) -> Result<Option<schedule::Model>, DbErr> {
    schedule::Entity::find()
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .filter(schedule::Column::TargetKind.eq(PIPELINE_TARGET_KIND))
        .filter(schedule::Column::TargetRef.eq(target.target_ref()))
        .one(db)
        .await
}
