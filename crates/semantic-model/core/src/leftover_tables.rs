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
//! Turn it on per deployment, dev first. The per-build drop is not gated.
//!
//! On staging (2026-12-01) the first version's `information_schema.tables`
//! listing ran about 350 s on a 20,000-table tenant and the shared Airhouse
//! analytics data plane was OOM-killed twice. Measured later on a 20,000-table
//! tenant (a dev engine build, so read the times as ratios):
//!
//! | Step | Time | Server memory |
//! |---|---|---|
//! | one `information_schema.tables` query, any `LIMIT` | ~22 s | flat |
//! | one keyset page of 200 from the DuckLake metadata catalog | 0.024 s | flat |
//! | 200 `DROP TABLE`, one transaction each | 87.6 s | 0.63 GB to 16.8 GB |
//! | 200 drops in one `BEGIN; …; COMMIT` message | 0.08 s | peak near 1.4 GB |
//!
//! So the listing was slow, and the memory went on the drops: each DDL commit
//! makes the engine keep another copy of the catalog. Now:
//!
//! - names are read from the metadata catalog ([`listing_sql`]) of the
//!   configured DuckLake catalog (`PreaggWorkerConfig::ducklake_catalog`) a keyset page
//!   of [`PAGE_SIZE`] at a time, stopping at a short page, at
//!   [`MAX_DROPS_PER_SWEEP`] candidates, on cancel or after [`LIST_BUDGET`].
//!   A session refused the metadata catalog (a read-only credential is) drops
//!   nothing. No position is kept between cycles: what a sweep drops leaves
//!   the listing, so the next one starts again at the first name;
//! - the candidates of one database go in ONE transaction
//!   (`DatabaseConnector::drop_tables_in_one_transaction`). A failed batch
//!   drops nothing. Its tables are NOT handed to [`crate::failed_drops`],
//!   whose retry drops one table per transaction; the next sweep selects them
//!   again.
//!
//! Nothing here fails a cycle: an error is logged and the next cycle tries
//! again. It runs before the cycle's rebuilds, so it is kept short: at most
//! [`MAX_DROPS_PER_SWEEP`] tables per database per cycle (a large backlog
//! clears over several cycles), [`SWEEP_TIMEOUT`] per database, and the
//! cycle's cancel stops it between steps. A batch already sent finishes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use agentic_core::connector::{DatabaseConnector, StringLiteral};
use agentic_core::result::{CellValue, QueryResult};
use chrono::NaiveDateTime;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::cycle::{CycleHost, PreaggCycleRequest};
use crate::worker_config::PreaggWorkerConfig;

/// How old a table's stamp must be before the sweep may drop it.
pub(crate) const MIN_AGE: chrono::TimeDelta = chrono::TimeDelta::hours(24);

/// How many tables one sweep drops per database.
pub(crate) const MAX_DROPS_PER_SWEEP: usize = 200;

/// How many names one page of the listing holds.
pub(crate) const PAGE_SIZE: u64 = 1_000;

/// No page of the listing starts after this long; what was found by then is
/// dropped. Less than [`SWEEP_TIMEOUT`], so the drop has time left.
const LIST_BUDGET: Duration = Duration::from_secs(90);

/// How many rows the manifest read may return.
const MANIFEST_LIMIT: u64 = 20_000;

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
            catalog: &config.ducklake_catalog,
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
    pub(crate) catalog: &'a str,
    pub(crate) schema: &'a str,
    pub(crate) database: &'a str,
    pub(crate) workspace_id: Uuid,
    pub(crate) views: &'a [&'a str],
    /// The cycle's cancel: no page and no drop starts once it fires.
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
    let leftovers = match find_leftovers(connector, scope, &protected).await {
        Ok(leftovers) => leftovers,
        Err(e) => {
            tracing::warn!(
                database = scope.database,
                error = %e,
                "preagg: leftover-table sweep skipped; could not list the rollup schema from the \
                 DuckLake metadata catalog"
            );
            return 0;
        }
    };
    drop_leftovers(connector, scope, &leftovers).await
}

/// The leftovers of one database's rollup schema, at most
/// [`MAX_DROPS_PER_SWEEP`], read a page at a time.
async fn find_leftovers(
    connector: &Arc<dyn DatabaseConnector>,
    scope: &SweepScope<'_>,
    protected: &HashSet<String>,
) -> Result<Vec<String>, String> {
    let cutoff = chrono::Utc::now().naive_utc() - MIN_AGE;
    let in_flight =
        |name: &str| crate::built_table::is_in_flight(scope.database, scope.schema, name);
    let select =
        |page: &[String]| select_leftovers(page, scope.views, protected, cutoff, &in_flight);
    let stop = Stop {
        cancel: scope.cancel,
        deadline: Instant::now() + LIST_BUDGET,
    };
    let page = |after: String| list_page(connector, scope.catalog, scope.schema, after, PAGE_SIZE);
    collect_candidates(page, PAGE_SIZE, select, &stop).await
}

/// When the listing starts no further page.
pub(crate) struct Stop<'a> {
    pub(crate) cancel: &'a CancellationToken,
    pub(crate) deadline: Instant,
}

/// Read pages of names after the last one seen, keeping what `select` picks,
/// until a page is short of `page_size`, [`MAX_DROPS_PER_SWEEP`] are picked,
/// or `stop` says so. A page that fails fails the whole read.
pub(crate) async fn collect_candidates<F, Fut>(
    mut page: F,
    page_size: u64,
    select: impl Fn(&[String]) -> Vec<String>,
    stop: &Stop<'_>,
) -> Result<Vec<String>, String>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<Vec<String>, String>>,
{
    let mut picked = Vec::new();
    let mut after = String::new();
    while picked.len() < MAX_DROPS_PER_SWEEP
        && !stop.cancel.is_cancelled()
        && Instant::now() < stop.deadline
    {
        let names = page(after.clone()).await?;
        picked.extend(select(&names));
        if (names.len() as u64) < page_size {
            break;
        }
        match names.into_iter().max() {
            Some(last) => after = last,
            None => break,
        }
    }
    picked.truncate(MAX_DROPS_PER_SWEEP);
    Ok(picked)
}

/// Drop `leftovers` in one transaction. Returns how many went: all or none.
async fn drop_leftovers(
    connector: &Arc<dyn DatabaseConnector>,
    scope: &SweepScope<'_>,
    leftovers: &[String],
) -> usize {
    if leftovers.is_empty() || scope.cancel.is_cancelled() {
        return 0;
    }
    if let Err(e) = connector
        .drop_tables_in_one_transaction(scope.schema, leftovers)
        .await
    {
        // Not `failed_drops`: its retry is one transaction per table.
        tracing::warn!(
            workspace_id = %scope.workspace_id,
            database = scope.database,
            tables = leftovers.len(),
            error = %e,
            "preagg: could not drop a batch of leftover rollup tables; none were dropped"
        );
        return 0;
    }
    for table in leftovers {
        tracing::info!(
            table = %table,
            schema = scope.schema,
            workspace_id = %scope.workspace_id,
            database = scope.database,
            "preagg: dropped a leftover rollup table"
        );
    }
    leftovers.len()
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
        .execute_query(&sql, MANIFEST_LIMIT)
        .await
        .map_err(|e| e.to_string())?
        .result;
    if result.truncated {
        return Err(format!("the manifest has more than {MANIFEST_LIMIT} rows"));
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

/// One page of the live table names of `schema` after `after`, from the
/// DuckLake metadata catalog of `catalog`. `None` when `catalog` is not a
/// plain identifier: it is written into the statement as part of one.
pub(crate) fn listing_sql(
    catalog: &str,
    schema: &str,
    after: &str,
    limit: u64,
    literal: StringLiteral,
) -> Option<String> {
    let plain = !catalog.is_empty()
        && catalog
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !plain {
        return None;
    }
    let metadata = format!("\"__ducklake_metadata_{catalog}\"");
    Some(format!(
        "SELECT t.table_name FROM {metadata}.ducklake_table t \
         JOIN {metadata}.ducklake_schema s ON s.schema_id = t.schema_id \
         WHERE t.end_snapshot IS NULL AND s.end_snapshot IS NULL \
         AND s.schema_name = {} AND t.table_name > {} \
         ORDER BY t.table_name LIMIT {limit}",
        literal.quote(schema),
        literal.quote(after),
    ))
}

/// Run [`listing_sql`].
async fn list_page(
    connector: &Arc<dyn DatabaseConnector>,
    catalog: &str,
    schema: &str,
    after: String,
    limit: u64,
) -> Result<Vec<String>, String> {
    let sql = listing_sql(catalog, schema, &after, limit, connector.string_literal())
        .ok_or_else(|| format!("the catalog name {catalog:?} is not a plain identifier"))?;
    first_column(connector, &sql, limit).await
}

/// The text values of the first column of `sql`'s first `limit` rows.
async fn first_column(
    connector: &Arc<dyn DatabaseConnector>,
    sql: &str,
    limit: u64,
) -> Result<Vec<String>, String> {
    let result = connector
        .execute_query(sql, limit)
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
