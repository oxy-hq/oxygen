//! `GET …/{world}/checks?run=`: what the data checks found in one run (design §5).
//!
//! The summary is Postgres' `airdynamic_check_summaries` (counts per check, target and
//! producer; no entity key). `&detail=true` reads the Airhouse `checks` rows behind it instead,
//! one per logical key (check, target, producer, series, `t`) however often the run appended
//! them, sorted by that key and capped at [`DETAIL_CAP`]: `{ rows, truncated }`, `truncated`
//! saying the cap cut rows off (one row past it is read to know).

use super::{RouteReader, real};
use crate::control::db_error;
use crate::store::sql::str_lit;
use crate::store::{Keyed, Row, parse_all};
use oxy_airdynamic::ports::PortError;
use sea_orm::{DatabaseConnection, DbBackend, FromQueryResult, Statement};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The most detail rows one read returns.
pub const DETAIL_CAP: usize = 1000;

/// The query string.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChecksQuery {
    pub run: String,
    #[serde(default)]
    pub detail: bool,
}

/// One summary row. An absent target or producer is stored `''` and reads back `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckCount {
    pub check_code: String,
    pub target: Option<String>,
    pub producer: Option<String>,
    pub count: i64,
}

#[derive(FromQueryResult)]
struct SummaryRow {
    check_code: String,
    target: String,
    producer: String,
    count: i64,
}

fn named(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// The run's summary in the real world kind, sorted by check, target and producer.
pub async fn summary(
    db: &DatabaseConnection,
    ws: Uuid,
    world: &str,
    run: &str,
) -> Result<Vec<CheckCount>, PortError> {
    let rows = SummaryRow::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT check_code, target, producer, count FROM airdynamic_check_summaries \
         WHERE workspace_id = $1 AND world = $2 AND world_kind = 'real' AND run_id = $3 \
         ORDER BY check_code, target, producer",
        [ws.into(), world.into(), run.into()],
    ))
    .all(db)
    .await
    .map_err(|e| db_error("read the check summaries", e))?;
    Ok(rows
        .into_iter()
        .map(|r| CheckCount {
            check_code: r.check_code,
            target: named(r.target),
            producer: named(r.producer),
            count: r.count,
        })
        .collect())
}

/// One `checks` row.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckDetail {
    pub check_code: String,
    pub target: Option<String>,
    pub producer: Option<String>,
    pub series_key: Option<String>,
    pub t: Option<i64>,
    pub count: i64,
    pub value: Option<f64>,
}

/// The detail answer: at most [`DETAIL_CAP`] rows, and whether more were left out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckDetailPage {
    pub rows: Vec<CheckDetail>,
    pub truncated: bool,
}

const KEY: &str = "check_code, target, producer, series_key, t";

fn select(world: &str, run: &str) -> String {
    let rows = Keyed {
        table: "checks",
        key: KEY,
        filter: format!("{} AND run_id = {}", real(world).visible(), str_lit(run)),
    }
    .deduped();
    let cols: Vec<String> = KEY
        .split(", ")
        .chain(["count", "value"])
        .map(|c| format!("CAST({c} AS VARCHAR)"))
        .collect();
    format!(
        "SELECT {} FROM {rows} AS c ORDER BY {KEY} LIMIT {}",
        cols.join(", "),
        DETAIL_CAP + 1
    )
}

fn parse(r: &Row<'_>) -> Result<CheckDetail, PortError> {
    let opt = |i| Ok::<_, PortError>(r.opt(i)?.map(str::to_string));
    Ok(CheckDetail {
        check_code: r.text(0)?.to_string(),
        target: opt(1)?,
        producer: opt(2)?,
        series_key: opt(3)?,
        t: r.opt_num(4)?,
        count: r.num(5)?,
        value: r.opt_num(6)?,
    })
}

/// The run's `checks` rows in the real world kind, at most [`DETAIL_CAP`].
pub async fn detail(
    r: &RouteReader<'_>,
    world: &str,
    run: &str,
) -> Result<CheckDetailPage, PortError> {
    let mut rows = parse_all("checks", &r.rows(&select(world, run)).await?, parse)?;
    let truncated = rows.len() > DETAIL_CAP;
    rows.truncate(DETAIL_CAP);
    Ok(CheckDetailPage { rows, truncated })
}
