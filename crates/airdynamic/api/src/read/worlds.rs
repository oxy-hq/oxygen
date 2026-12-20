//! `GET …/worlds` and `…/worlds/{world}`: the worlds compiled at the workspace's promoted
//! revision, each with its last score run and live watermark.
//!
//! - The definitions are Postgres' `airdynamic_definitions` rows at the promoted revision; no
//!   promoted revision is `NotCompiled` (503, retryable). A row is listed whether or not this
//!   binary still computes its `schema_hash`: the list shows what the revision holds.
//! - `module` is whether the world declares `module:` (else it is `observe: exact`).
//! - `last_run` is the newest committed score run of the world in Airhouse' `run_commits`,
//!   `committed_at` in UTC micros: the ledger row clears its `run_id` when a run advances, so
//!   the marker is the record of a finished run. An ingest run (an HTTP record) is not one.
//! - `live_watermark` is the ledger's (`airdynamic_watermarks`), the real world kind.

use super::RouteReader;
use crate::control::db_error;
use crate::record::UNKNOWN_WORLD;
use crate::store::sql::{run_kind_name, str_lit};
use crate::store::{Row, in_list, parse_all, txt, us};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::RunKind;
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic_wire::codes::WorldKind;
use oxy_airdynamic_wire::world::parse_world;
use sea_orm::{DatabaseConnection, DbBackend, FromQueryResult, Statement, Value};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastRun {
    pub run_id: String,
    pub committed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorldRow {
    pub world: String,
    pub revision_id: String,
    pub schema_hash: String,
    pub module: bool,
    pub last_run: Option<LastRun>,
    pub live_watermark: Option<i64>,
    /// The world file's YAML: on `GET …/worlds/{world}` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition: Option<String>,
}

#[derive(FromQueryResult)]
struct DefinitionRow {
    world: String,
    schema_hash: String,
    source: String,
}

#[derive(FromQueryResult)]
struct WatermarkRow {
    world: String,
    live_watermark: Option<i64>,
}

/// Whether `source` declares `module:`. A source that no longer parses has none to report.
fn declares_module(world: &str, source: &str) -> bool {
    match parse_world(source) {
        Ok(def) => def.module.is_some(),
        Err(e) => {
            tracing::warn!(world, error = %e, "airdynamic definition no longer parses");
            false
        }
    }
}

async fn promoted(db: &DatabaseConnection, ws: Uuid) -> Result<Uuid, RunError> {
    oxy_compile::served_revision::promoted_revision(db, ws)
        .await
        .map_err(|e| db_error("read the promoted revision", e))?
        .ok_or_else(|| RunError::NotCompiled {
            revision: Arc::from("(none promoted)"),
        })
}

/// The definitions at `rev`, one world when `only` names it, sorted by world.
async fn definitions(
    db: &DatabaseConnection,
    (ws, rev): (Uuid, Uuid),
    only: Option<&str>,
) -> Result<Vec<DefinitionRow>, PortError> {
    let mut values: Vec<Value> = vec![ws.into(), rev.into()];
    let mut sql = "SELECT world, schema_hash, source FROM airdynamic_definitions \
                   WHERE workspace_id = $1 AND revision_id = $2"
        .to_string();
    if let Some(w) = only {
        sql.push_str(" AND world = $3");
        values.push(w.into());
    }
    sql.push_str(" ORDER BY world");
    DefinitionRow::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await
    .map_err(|e| db_error("read the world definitions", e))
}

async fn watermarks(
    db: &DatabaseConnection,
    ws: Uuid,
) -> Result<BTreeMap<String, Option<i64>>, PortError> {
    let rows = WatermarkRow::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT world, live_watermark FROM airdynamic_watermarks \
         WHERE workspace_id = $1 AND world_kind = $2 ORDER BY world",
        [ws.into(), WorldKind::Real.as_str().into()],
    ))
    .all(db)
    .await
    .map_err(|e| db_error("read the watermarks", e))?;
    Ok(rows
        .into_iter()
        .map(|r| (r.world, r.live_watermark))
        .collect())
}

/// Per world of `worlds`, its newest committed score run: newest `committed_at`, then
/// `written_at`, then `run_id`. A repeated marker is the same run.
fn last_runs_select(worlds: &[&str]) -> String {
    let filter = format!(
        "world_kind = {} AND kind = {} AND {}",
        str_lit(WorldKind::Real.as_str()),
        str_lit(run_kind_name(RunKind::Score)),
        in_list("world", worlds.iter().copied())
    );
    format!(
        "SELECT {}, {}, {} FROM (SELECT *, row_number() OVER (PARTITION BY world \
         ORDER BY committed_at DESC, written_at DESC, run_id DESC) AS rank_ \
         FROM oxy_airdynamic.run_commits WHERE {filter}) AS c WHERE rank_ = 1 ORDER BY world",
        txt("world"),
        txt("run_id"),
        us("committed_at"),
    )
}

async fn last_runs(
    r: &RouteReader<'_>,
    worlds: &[&str],
) -> Result<BTreeMap<String, LastRun>, PortError> {
    if worlds.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows = r.rows(&last_runs_select(worlds)).await?;
    let parsed = parse_all("run_commits", &rows, |row: &Row<'_>| {
        let run = LastRun {
            run_id: row.text(1)?.to_string(),
            committed_at: row.num(2)?,
        };
        Ok((row.text(0)?.to_string(), run))
    })?;
    Ok(parsed.into_iter().collect())
}

/// The worlds at the promoted revision (one, when `only` names it), with their definition when
/// `only` is set. `only` naming a world the revision lacks is [`UNKNOWN_WORLD`].
pub async fn read(
    db: &DatabaseConnection,
    r: &RouteReader<'_>,
    only: Option<&str>,
) -> Result<Vec<WorldRow>, RunError> {
    let rev = promoted(db, r.ws).await?;
    let defs = definitions(db, (r.ws, rev), only).await?;
    if only.is_some() && defs.is_empty() {
        return Err(PortError::Refused(UNKNOWN_WORLD.to_string()).into());
    }
    let names: Vec<&str> = defs.iter().map(|d| d.world.as_str()).collect();
    let mut runs = last_runs(r, &names).await?;
    let marks = watermarks(db, r.ws).await?;
    Ok(defs
        .into_iter()
        .map(|d| WorldRow {
            module: declares_module(&d.world, &d.source),
            revision_id: rev.to_string(),
            last_run: runs.remove(&d.world),
            live_watermark: marks.get(&d.world).copied().flatten(),
            definition: only.map(|_| d.source),
            schema_hash: d.schema_hash,
            world: d.world,
        })
        .collect())
}
