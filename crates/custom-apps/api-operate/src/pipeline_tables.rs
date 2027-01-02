//! What an app environment's pipelines landed in Airhouse, read back for
//! staff: per resource table, the row count, the number of distinct keys and
//! of duplicated keys, a sample of the duplicated keys and, when asked, one
//! page of the key values (pipelines design §13, phase 5: the pilot's
//! per-key comparison and duplicate check in a sandbox).
//!
//! | Route | Query | What it answers |
//! | --- | --- | --- |
//! | `GET …/{id}/environments/{name}/pipelines/{pipeline}/tables` | `resources`, `keys`, `offset`, `limit` | [`PipelineTables`] |
//!
//! - `resources=a,b`: only those declared resources (default every one).
//! - `keys=true`: also one page of each root table's distinct key values,
//!   in key order, at most `limit` (default and cap [`KEY_PAGE_CAP`]) from
//!   `offset`; `truncated` says there are more.
//!
//! **Why a fixed shape and not free SQL.** The Airhouse credential that reads
//! is read-only but not schema-scoped: Airhouse confines only a Writer to
//! named schemas, so a Reader reads the whole tenant. With free SQL the only
//! fence would be the host parsing the caller's statement. Here no caller SQL
//! exists: the root builds every statement from the environment's own schema
//! name (`app_<writer>[__<env>]`, `<schema>_raw`) and the table and key
//! names the resource's state row recorded, quoted, and checks each statement
//! is one read of those schemas before it is sent. The answer holds counts and
//! key columns only, never other columns of a row.
//!
//! **Who.** The console's guard stack (staff: a platform App Operator grant),
//! then the app-data browser's admission ([`crate::data`]): no publish token,
//! no sandbox agent token, not while the org has locked Oxy staff out, the
//! caller administers the app, and outside production may open its
//! non-production environments (a sandbox must exist).
//!
//! **Audited before the answer leaves**, as every console read of an app's
//! data is (`admin.app.data_read`, `read: "pipeline_tables"`): who, the app
//! and environment, the pipeline, the resources, whether keys were asked, the
//! page, and how many key values were returned. Never a value: nothing read
//! is written to Postgres.
//!
//! The statements, the credential and the read are the root's
//! ([`crate::pipelines::PipelineControls::tables`]); this module keeps the
//! HTTP shape, the doors and the audit row.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_surface_core::audit::RequestActor;
use serde::{Deserialize, Serialize};

use crate::data::admission::{Admitted, admit};
use crate::data::audit;
use crate::environment_scope::ScopeError;
use crate::pipelines::{ControlRefusal, PipelineControls, PipelinePath, PipelineRouteError};

/// The most key values one page returns, and the default page.
pub const KEY_PAGE_CAP: u32 = 10_000;
/// The most duplicated keys a table's sample lists.
pub const DUPLICATE_SAMPLE_CAP: u32 = 100;

/// `?resources=&keys=&offset=&limit=`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TablesQuery {
    /// Comma-separated resource names; every declared one when absent.
    #[serde(default)]
    pub resources: Option<String>,
    #[serde(default)]
    pub keys: Option<bool>,
    #[serde(default)]
    pub offset: Option<u64>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// What the route asks of the root, validated for shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TablesAsk {
    /// Empty: every declared resource.
    pub resources: Vec<String>,
    /// Also one page of each root table's key values.
    pub keys: bool,
    pub offset: u64,
    /// `1..=KEY_PAGE_CAP`.
    pub limit: u32,
}

impl TablesQuery {
    /// The ask, or `400 invalid_page` for a limit outside `1..=KEY_PAGE_CAP`.
    pub fn ask(&self) -> Result<TablesAsk, ControlRefusal> {
        let limit = self.limit.unwrap_or(KEY_PAGE_CAP);
        if limit == 0 || limit > KEY_PAGE_CAP {
            return Err(ControlRefusal::new(
                StatusCode::BAD_REQUEST,
                "invalid_page",
                format!("limit must be between 1 and {KEY_PAGE_CAP}"),
            ));
        }
        let mut resources: Vec<String> = self
            .resources
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        resources.sort();
        resources.dedup();
        Ok(TablesAsk {
            resources,
            keys: self.keys.unwrap_or(false),
            offset: self.offset.unwrap_or(0),
            limit,
        })
    }
}

/// One pipeline's tables in one environment.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PipelineTables {
    pub pipeline: String,
    pub environment: String,
    /// The environment's pipeline schema: `app_<writer>` in production,
    /// `app_<writer>__<env>` elsewhere.
    pub schema: String,
    pub resources: Vec<ResourceTables>,
}

impl PipelineTables {
    /// How many key values the answer carries (key pages and duplicate
    /// samples), for the audit row.
    pub fn values_returned(&self) -> u64 {
        self.resources
            .iter()
            .flat_map(|r| &r.tables)
            .map(|t| {
                t.duplicates.len() as u64 + t.keys.as_ref().map_or(0, |k| k.values.len() as u64)
            })
            .sum()
    }
}

/// One declared resource and the tables it has landed.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTables {
    pub name: String,
    /// As the manifest writes it.
    pub disposition: String,
    /// Empty: nothing landed yet (no state row, or a reset's tombstone).
    pub tables: Vec<TableRead>,
}

/// What a table is to its resource.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TableKind {
    /// The resource's own table.
    Root,
    /// A nested list the normalizer split out.
    Child,
    /// A `replacing` table's append buffer in `<schema>_raw`: it holds every
    /// version of a key until the fold, so a key seen there more than once is
    /// not a duplicate, and only its rows are counted.
    RawBuffer,
}

/// One table's counts, and its keys when asked.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableRead {
    pub schema: String,
    pub table: String,
    pub kind: TableKind,
    /// The key the duplicate check groups by, in order. Empty: the table has
    /// none (an `append` table, a child), so only rows are counted.
    pub key: Vec<String>,
    /// The state row names the table, and Airhouse has no such table.
    pub missing: bool,
    pub rows: Option<u64>,
    pub distinct_keys: Option<u64>,
    /// How many key values occur on more than one row.
    pub duplicate_keys: Option<u64>,
    /// The most duplicated keys, most rows first, at most
    /// [`DUPLICATE_SAMPLE_CAP`].
    pub duplicates: Vec<DuplicateKey>,
    pub duplicates_truncated: bool,
    /// One page of distinct key values: a root table with a key, with
    /// `keys=true`.
    pub keys: Option<KeyPage>,
}

/// A key value on more than one row. Values are Airhouse's text form; a SQL
/// `NULL` is `null`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DuplicateKey {
    pub key: Vec<Option<String>>,
    pub rows: u64,
}

/// One page of distinct key values, in key order.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyPage {
    pub offset: u64,
    pub limit: u32,
    /// One array per key, one value per key column.
    pub values: Vec<Vec<Option<String>>>,
    /// More keys follow: ask again with `offset + limit`.
    pub truncated: bool,
}

fn refusal_to_scope(e: ControlRefusal) -> ScopeError {
    ScopeError::new(e.status, e.code, e.message)
}

/// `GET /customer-apps/{id}/environments/{name}/pipelines/{pipeline}/tables`
/// (module docs).
pub async fn get_pipeline_tables(
    (actor, State(controls)): (RequestActor, State<Arc<dyn PipelineControls>>),
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path((id, env, pipeline)): PipelinePath,
    Query(query): Query<TablesQuery>,
) -> Result<Json<PipelineTables>, PipelineRouteError> {
    let ask = query.ask()?;
    let admitted = admit(&actor.user, marker.is_some(), id, Some(env.as_str())).await?;
    let Admitted {
        db,
        app,
        environment,
    } = &admitted;
    let outcome = controls
        .tables(db, app, environment, &pipeline, ask.clone())
        .await
        .map_err(refusal_to_scope);
    let read = audit::PipelineRead {
        pipeline: &pipeline,
        schema: outcome.as_ref().ok().map(|t| t.schema.as_str()),
        resources: &ask.resources,
        keys: ask.keys,
        offset: ask.offset,
        limit: ask.limit,
        values: outcome.as_ref().map_or(0, PipelineTables::values_returned),
    };
    let entry = audit::pipeline_entry(&actor, app, environment, &read);
    let tables = audit::settle(db, entry, outcome).await?;
    Ok(Json(tables))
}

#[cfg(test)]
#[path = "pipeline_tables_tests.rs"]
mod tests;
