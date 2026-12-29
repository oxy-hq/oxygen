//! One state row per resource (pipelines design §5.5, D2), and the state save
//! that joins the page's Postgres transaction (§5.2 step 7).
//!
//! A manifest pipeline keeps Airway's types and its table,
//! `airway_workspace_pipeline_state`, and changes only the key: one row per
//! resource, `app:<app_id>/<env>/<pipeline>/<resource>` ([`super::key`]).
//!
//! - Its `state` is a `PipelineState` whose `resource_states` holds that one
//!   resource. The source's cursor is under
//!   `resource_states.<resource>.custom.__connector_state`, the key Airway's
//!   connectors use, so reset and rewind treat both kinds of source alike.
//! - Its `schema_json` is a `Schema` with only that resource's tables: the
//!   root, and every child whose `root_table` is that root (airway's
//!   `resource_tables`).
//! - Three counters: `version` moves on every save; `cursor_version` moves
//!   when the incremental cursor is written; `epoch` moves only on a reset or
//!   a rewind (phase 2d).
//!
//! **Why raw statements and not the entity.** `epoch` and `cursor_version`
//! are read and written only here, so the entity and every query the old
//! runner makes stay as they were. These reads never adopt the legacy
//! name-keyed row (`AirwayPgStateStore::current_row`): no legacy row was ever
//! keyed `app:…`.
//!
//! **The save** ([`save_resource_in`]) is generic over `ConnectionTrait`, so
//! it commits with the run record and the next page's enqueue in one
//! transaction. It is a CAS on `version` **and** `epoch`: a stale claim whose
//! run a reset overtook writes nothing, even when its version still matches.

use std::collections::BTreeMap;

use airway::Schema;
use airway::connector::destinations::airhouse::resource_tables;
use airway::state::{PipelineState, ResourceState};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement, Value};
use uuid::Uuid;

use super::key::PipelineRef;

/// Where Airway's connectors keep their cursor in a resource's custom state.
pub const CONNECTOR_STATE_KEY: &str = "__connector_state";

/// One resource's state row, as the page read it (§5.2 step 1). A resource
/// with no row yet reads as all zeros and no cursor.
#[derive(Debug, Clone, Default)]
pub struct ResourceRow {
    pub state: PipelineState,
    /// `None`: no schema yet, or a reset's tombstone.
    pub schema: Option<Schema>,
    pub version: i64,
    pub epoch: i64,
    pub cursor_version: i64,
}

impl ResourceRow {
    /// The source's cursor for `resource`: what it returned last time, or
    /// `None`.
    pub fn cursor(&self, resource: &str) -> Option<serde_json::Value> {
        self.state
            .resource_states
            .get(resource)
            .and_then(|r| r.custom.get(CONNECTOR_STATE_KEY))
            .filter(|v| !v.is_null())
            .cloned()
    }
}

/// `state` with `resource`'s cursor set to `cursor`, and no other resource.
pub fn with_cursor(
    state: &PipelineState,
    resource: &str,
    cursor: serde_json::Value,
) -> PipelineState {
    let mut out = state.clone();
    out.resource_states.retain(|name, _| name == resource);
    let entry = out
        .resource_states
        .entry(resource.to_string())
        .or_insert_with(ResourceState::default);
    entry.custom.insert(CONNECTOR_STATE_KEY.to_string(), cursor);
    out
}

/// `schema` cut down to `resource`'s tables: what its row stores.
pub fn slice_schema(schema: &Schema, resource: &str) -> Schema {
    let mut out = schema.clone();
    let keep = resource_tables(schema, resource);
    out.tables.retain(|name, _| keep.contains(name));
    out.update_hash();
    out
}

fn db_err(what: &str, e: impl std::fmt::Display) -> DbErr {
    DbErr::Custom(format!("{what}: {e}"))
}

/// Read `resource`'s row of `pipeline` in `workspace_id`.
pub async fn load_resource<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    pipeline: &PipelineRef,
    resource: &str,
) -> Result<ResourceRow, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT state, schema_json, version, epoch, cursor_version \
               FROM airway_workspace_pipeline_state \
              WHERE workspace_id = $1 AND pipeline_name = $2",
            [
                workspace_id.into(),
                pipeline.resource_state_name(resource).into(),
            ],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(ResourceRow::default());
    };
    let state: serde_json::Value = row.try_get("", "state")?;
    let schema: Option<serde_json::Value> = row.try_get("", "schema_json")?;
    Ok(ResourceRow {
        state: serde_json::from_value(state).map_err(|e| db_err("state does not parse", e))?,
        schema: schema
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| db_err("schema_json does not parse", e))?,
        version: row.try_get("", "version")?,
        epoch: row.try_get("", "epoch")?,
        cursor_version: row.try_get("", "cursor_version")?,
    })
}

/// Every named resource's epoch, 0 for a resource with no row: a run's
/// `epochs_at_start` (§5.6), read in the run's own transaction.
pub async fn epochs<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    pipeline: &PipelineRef,
    resources: &[&str],
) -> Result<BTreeMap<String, i64>, DbErr> {
    let names: Vec<String> = resources
        .iter()
        .map(|r| pipeline.resource_state_name(r))
        .collect();
    // Every row of the pipeline, by prefix: `starts_with`, not `LIKE`, so a
    // `_` in a name is not a wildcard.
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT pipeline_name, epoch FROM airway_workspace_pipeline_state \
              WHERE workspace_id = $1 AND starts_with(pipeline_name, $2)",
            [workspace_id.into(), pipeline.resource_state_name("").into()],
        ))
        .await?;
    let mut by_name = BTreeMap::new();
    for row in rows {
        let name: String = row.try_get("", "pipeline_name")?;
        let epoch: i64 = row.try_get("", "epoch")?;
        by_name.insert(name, epoch);
    }
    Ok(resources
        .iter()
        .zip(names)
        .map(|(r, name)| (r.to_string(), by_name.get(&name).copied().unwrap_or(0)))
        .collect())
}

/// Which resource of `pipeline` owns each table its rows' schemas name
/// (§5.5, "Tables have one owner"). A resource's own tables are in the map
/// too; the caller skips them.
pub async fn owned_tables<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    pipeline: &PipelineRef,
) -> Result<BTreeMap<String, String>, DbErr> {
    let prefix = pipeline.resource_state_name("");
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT pipeline_name, schema_json FROM airway_workspace_pipeline_state \
              WHERE workspace_id = $1 AND starts_with(pipeline_name, $2)",
            [workspace_id.into(), prefix.clone().into()],
        ))
        .await?;
    let mut owners = BTreeMap::new();
    for row in rows {
        let name: String = row.try_get("", "pipeline_name")?;
        let schema: Option<serde_json::Value> = row.try_get("", "schema_json")?;
        let (Some(resource), Some(schema)) = (name.strip_prefix(&prefix), schema) else {
            continue;
        };
        let Ok(schema) = serde_json::from_value::<Schema>(schema) else {
            continue;
        };
        for table in schema.tables.keys() {
            owners.insert(table.clone(), resource.to_string());
        }
    }
    Ok(owners)
}

/// One page's state save (§5.2 step 7).
#[derive(Debug)]
pub struct ResourceSave<'a> {
    pub state: &'a PipelineState,
    /// The resource's slice ([`slice_schema`]).
    pub schema: &'a Schema,
    /// The version step 1 read: the CAS.
    pub expected_version: i64,
    /// The page's epoch: the CAS too.
    pub epoch: i64,
    /// An incremental page moves the cursor, and `cursor_version` with it. A
    /// backfill page saves only its schema change and leaves it.
    pub moves_cursor: bool,
}

/// Why a save wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// The row's version or epoch is not the one the page read: a reclaimed
    /// duplicate claim saved first, or a reset or rewind ran (`state_conflict`).
    #[error(
        "state_conflict: the state row of `{resource}` is no longer at version {expected_version} \
         and epoch {epoch}"
    )]
    Conflict {
        resource: String,
        expected_version: i64,
        epoch: i64,
    },
    #[error("state save failed: {0}")]
    Db(#[from] DbErr),
}

/// Save `resource`'s row on `db`, which may be the page's transaction.
///
/// From version 0 (no row yet) it inserts, and a row a racing claim inserted
/// first is updated only if it is still at version 0 and the page's epoch.
/// From any other version it is a plain `UPDATE … WHERE version AND epoch`:
/// the insert arm of an upsert ignores its `WHERE`, so it is not used where a
/// row must already exist.
pub async fn save_resource_in<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    pipeline: &PipelineRef,
    resource: &str,
    save: ResourceSave<'_>,
) -> Result<(), SaveError> {
    let state = serde_json::to_value(save.state).map_err(|e| db_err("serialize state", e))?;
    let schema = serde_json::to_value(save.schema).map_err(|e| db_err("serialize schema", e))?;
    let cursor_step: i64 = i64::from(save.moves_cursor);
    let values: Vec<Value> = vec![
        workspace_id.into(),
        pipeline.resource_state_name(resource).into(),
        state.into(),
        schema.into(),
        save.expected_version.into(),
        save.epoch.into(),
        cursor_step.into(),
    ];
    let sql = if save.expected_version == 0 {
        "INSERT INTO airway_workspace_pipeline_state AS s \
           (workspace_id, pipeline_name, state, schema_json, version, epoch, cursor_version, updated_at) \
         VALUES ($1, $2, $3, $4, $5 + 1, $6, $7, now()) \
         ON CONFLICT (workspace_id, pipeline_name) DO UPDATE SET \
           state = EXCLUDED.state, schema_json = EXCLUDED.schema_json, \
           version = EXCLUDED.version, cursor_version = s.cursor_version + $7, \
           updated_at = EXCLUDED.updated_at \
         WHERE s.version = $5 AND s.epoch = $6"
    } else {
        "UPDATE airway_workspace_pipeline_state SET \
           state = $3, schema_json = $4, version = $5 + 1, \
           cursor_version = cursor_version + $7, updated_at = now() \
         WHERE workspace_id = $1 AND pipeline_name = $2 AND version = $5 AND epoch = $6"
    };
    let written = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            values,
        ))
        .await?
        .rows_affected();
    if written == 0 {
        return Err(SaveError::Conflict {
            resource: resource.to_string(),
            expected_version: save.expected_version,
            epoch: save.epoch,
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
