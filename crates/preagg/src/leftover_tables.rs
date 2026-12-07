//! The sweep of rollup tables earlier builds left in an Airhouse warehouse.
//!
//! Until [`crate::built_table`], no build dropped its warehouse table, and each
//! build names a new one (`{view}__{hash}__{YYYYMMDDTHHMMSS}`), so every
//! rebuild leaked one: a staging tenant reached ~104,800 columns of them and
//! its warehouse went out of memory. A build now drops its own table, and a
//! drop that fails is retried in a later cycle ([`crate::failed_drops`]), but
//! a process that ends before the table is dropped still leaves one. This
//! sweep removes both kinds, once per untargeted cycle, for the workspace the
//! cycle is for.
//!
//! **Airhouse only.** An Airhouse tenant belongs to the workspace, so what is
//! in its rollup schema is that workspace's. Every other warehouse defaults to
//! one `AIRLAYER` schema that every workspace on it shares, with a `__manifest`
//! that has no workspace column, so a name there says nothing about whose
//! table it is. Those are not swept; their builds still drop their own table.
//!
//! A table is dropped only when ALL of these hold ([`select_leftovers`]):
//!
//! - its name is exactly `<view>__<hex hash>__<YYYYMMDD>T<HHMMSS>` for a view
//!   this workspace declares on that database (a legacy `YYYYMMDD` stamp, a
//!   view the workspace no longer declares, `__manifest` and any other name
//!   are left alone);
//! - no row of the warehouse `__manifest` names it;
//! - no build in this process holds it ([`crate::built_table::is_in_flight`]);
//! - its stamp is older than [`MIN_AGE`]. The stamp is when the build's CYCLE
//!   started, not when its CTAS ran, and the waits for a permit and the publish
//!   lock are unbounded, so the age is a day, far past any build still running
//!   in another process.
//!
//! **Off by default** ([`sweep_enabled`]): it runs only where the deployment
//! sets `OXY_PREAGG_LEFTOVER_SWEEP=1` (`PreaggWorkerConfig::leftover_sweep`).
//! On staging (2026-12-01) its `information_schema.tables` listing ran about
//! 350 s on a 20,000-table tenant, past [`SWEEP_TIMEOUT`], and the shared
//! Airhouse analytics data plane was OOM-killed twice during sweep activity.
//! It stays off until the listing reads the DuckLake catalog in small batches
//! under a time and memory budget. The per-build drop is not gated.
//!
//! Nothing here fails a cycle: an error is logged and the next cycle tries
//! again. It runs before the cycle's rebuilds, so it is kept short: at most
//! [`MAX_DROPS_PER_SWEEP`] tables per database per cycle (a large backlog
//! clears over several cycles), [`SWEEP_TIMEOUT`] per database, and the
//! cycle's cancel stops it between drops.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use agentic_core::connector::DatabaseConnector;
use agentic_core::result::{CellValue, QueryResult};
use chrono::NaiveDateTime;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::cycle::{CycleHost, PreaggCycleRequest};
use crate::worker_config::PreaggWorkerConfig;

/// How old a table's stamp must be before the sweep may drop it.
pub(crate) const MIN_AGE: chrono::TimeDelta = chrono::TimeDelta::hours(24);

/// How many tables one sweep drops per database.
pub(crate) const MAX_DROPS_PER_SWEEP: usize = 200;

/// How many rows the listing and the manifest read may return.
const LIST_LIMIT: u64 = 20_000;

/// How long one database's sweep may run.
const SWEEP_TIMEOUT: Duration = Duration::from_secs(2 * 60);

/// The build stamp of `name`, when `name` is `<view>__<hash>__<stamp>` for
/// one of `views`, `<hash>` is lowercase hex and `<stamp>` is
/// `YYYYMMDDTHHMMSS`. Any other name is `None`.
///
/// The hash cannot hold `_`, so a table of view `a__b` never reads as a table
/// of view `a`.
pub(crate) fn leftover_stamp(name: &str, views: &[&str]) -> Option<NaiveDateTime> {
    views.iter().find_map(|view| {
        let rest = name.strip_prefix(*view)?.strip_prefix("__")?;
        let (hash, stamp) = rest.split_once("__")?;
        let hex = !hash.is_empty()
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        let shaped = stamp.len() == 15 && stamp.as_bytes()[8] == b'T';
        if !hex || !shaped {
            return None;
        }
        NaiveDateTime::parse_from_str(stamp, "%Y%m%dT%H%M%S").ok()
    })
}

/// The tables to drop out of `tables`: see the module doc for the rule.
/// `cutoff` is the newest stamp that may go, `in_flight` says whether a build
/// in this process still holds a name.
pub(crate) fn select_leftovers(
    tables: &[String],
    views: &[&str],
    protected: &HashSet<String>,
    cutoff: NaiveDateTime,
    in_flight: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    tables
        .iter()
        .filter(|name| !protected.contains(name.as_str()))
        .filter(|name| leftover_stamp(name.as_str(), views).is_some_and(|stamp| stamp < cutoff))
        .filter(|name| !in_flight(name.as_str()))
        .take(MAX_DROPS_PER_SWEEP)
        .cloned()
        .collect()
}

/// Whether this cycle sweeps: only when the deployment opted in, and never for
/// a targeted cycle (a person's Rebuild of one rollup).
pub(crate) fn sweep_enabled(config: &PreaggWorkerConfig, request: &PreaggCycleRequest) -> bool {
    config.leftover_sweep && request.target.is_none()
}

/// Sweep each Airhouse database the cycle's views run on, when
/// [`sweep_enabled`] says so.
pub(crate) async fn sweep_workspace(
    host: &CycleHost,
    config: &PreaggWorkerConfig,
    views: &[(oxy_airlayer_compat::View, String)],
    request: &PreaggCycleRequest,
    cancel: &CancellationToken,
) {
    if !sweep_enabled(config, request) {
        return;
    }
    let mut by_database: HashMap<&str, Vec<&str>> = HashMap::new();
    for (view, database) in views {
        by_database
            .entry(database.as_str())
            .or_default()
            .push(view.name.as_str());
    }
    for (database, view_names) in by_database {
        if cancel.is_cancelled() {
            return;
        }
        if !host.views.is_database_configured(database)
            || !host.views.is_airhouse_database(database)
        {
            continue;
        }
        let connector = match host.ctx.get_connector(database).await {
            Ok(connector) => connector,
            Err(e) => {
                tracing::warn!(database, error = %e, "preagg: leftover-table sweep skipped");
                continue;
            }
        };
        let scope = SweepScope {
            schema: &config.schema,
            database,
            workspace_id: config.workspace_id,
            views: &view_names,
            cancel,
        };
        tokio::select! {
            () = cancel.cancelled() => return,
            swept = tokio::time::timeout(SWEEP_TIMEOUT, sweep_database(&connector, &scope)) => {
                if swept.is_err() {
                    tracing::warn!(database, "preagg: leftover-table sweep timed out");
                }
            }
        }
    }
}

/// One database's sweep: where, and for which views.
pub(crate) struct SweepScope<'a> {
    pub(crate) schema: &'a str,
    pub(crate) database: &'a str,
    pub(crate) workspace_id: Uuid,
    pub(crate) views: &'a [&'a str],
    /// The cycle's cancel: no drop starts once it fires.
    pub(crate) cancel: &'a CancellationToken,
}

/// Drop the leftovers in one database's rollup schema. Returns how many were
/// dropped.
pub(crate) async fn sweep_database(
    connector: &Arc<dyn DatabaseConnector>,
    scope: &SweepScope<'_>,
) -> usize {
    let protected = match manifest_tables(connector, scope.schema).await {
        Ok(protected) => protected,
        Err(e) => {
            // Without the manifest the protected set is unknown: drop nothing.
            tracing::info!(
                database = scope.database,
                error = %e,
                "preagg: leftover-table sweep skipped; the rollup manifest is unreadable"
            );
            return 0;
        }
    };
    let tables = match list_tables(connector, scope.schema).await {
        Ok(tables) => tables,
        Err(e) => {
            tracing::warn!(
                database = scope.database,
                error = %e,
                "preagg: leftover-table sweep could not list the rollup schema"
            );
            return 0;
        }
    };
    let cutoff = chrono::Utc::now().naive_utc() - MIN_AGE;
    let in_flight =
        |name: &str| crate::built_table::is_in_flight(scope.database, scope.schema, name);
    let leftovers = select_leftovers(&tables, scope.views, &protected, cutoff, &in_flight);
    let dialect = crate::rebuild::connector_to_airlayer_dialect(connector.dialect());
    let mut dropped = 0;
    for table in &leftovers {
        if scope.cancel.is_cancelled() {
            break;
        }
        let fq_table = dialect.qualify_table(scope.schema, table);
        if crate::built_table::drop_table(connector, &fq_table).await {
            dropped += 1;
            tracing::info!(
                table = %fq_table,
                workspace_id = %scope.workspace_id,
                database = scope.database,
                "preagg: dropped a leftover rollup table"
            );
        }
    }
    dropped
}

/// The bare table names the warehouse `__manifest` points at. An error when it
/// cannot be read, or not in full.
async fn manifest_tables(
    connector: &Arc<dyn DatabaseConnector>,
    schema: &str,
) -> Result<HashSet<String>, String> {
    let dialect = crate::rebuild::connector_to_airlayer_dialect(connector.dialect());
    let sql = oxy_airlayer_compat::preagg::manifest_query_sql(schema, &dialect);
    let result = connector
        .execute_query(&sql, LIST_LIMIT)
        .await
        .map_err(|e| e.to_string())?
        .result;
    if result.truncated {
        return Err(format!("the manifest has more than {LIST_LIMIT} rows"));
    }
    let entries = oxy_airlayer_compat::preagg::parse_manifest_rows(&json_rows(&result));
    Ok(entries
        .into_iter()
        .map(|entry| match entry.table_name.split_once('.') {
            Some((_, table)) => table.to_string(),
            None => entry.table_name,
        })
        .collect())
}

/// The names in `schema`, through the catalog only: no column is described.
async fn list_tables(
    connector: &Arc<dyn DatabaseConnector>,
    schema: &str,
) -> Result<Vec<String>, String> {
    let sql = format!(
        "SELECT table_name FROM information_schema.tables WHERE table_schema = {} \
         ORDER BY table_name",
        connector.string_literal().quote(schema)
    );
    let result = connector
        .execute_query(&sql, LIST_LIMIT)
        .await
        .map_err(|e| e.to_string())?
        .result;
    Ok(result
        .rows
        .iter()
        .filter_map(|row| match row.0.first() {
            Some(CellValue::Text(name)) => Some(name.clone()),
            _ => None,
        })
        .collect())
}

/// `result`'s rows as name → value maps, the shape `parse_manifest_rows` reads.
fn json_rows(result: &QueryResult) -> Vec<serde_json::Map<String, serde_json::Value>> {
    result
        .rows
        .iter()
        .map(|row| {
            result
                .columns
                .iter()
                .zip(&row.0)
                .map(|(column, cell)| {
                    let value = match cell {
                        CellValue::Text(s) => serde_json::Value::String(s.clone()),
                        CellValue::Number(n) => serde_json::json!(n),
                        CellValue::Null => serde_json::Value::Null,
                    };
                    (column.clone(), value)
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests;
