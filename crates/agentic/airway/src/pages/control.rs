//! A reset or a rewind of an app pipeline: what it touches, and its Postgres
//! side (pipelines design §8.1, §5.7).
//!
//! The control task runs in three steps, and the host drives them:
//!
//! 1. [`plan`] reads nothing: from the manifest's resources and the state rows
//!    ([`read_rows`]) it decides which resources are touched, the epoch each is
//!    raised to (its row's epoch + 1, or 1 for a resource that never ran) and,
//!    for a reset, the tables to drop.
//! 2. The host raises the fence ([`super::fence::PipelineFence::raise`]) and,
//!    for a reset, drops the tables, in Airhouse.
//! 3. [`apply_in`], on the host's Postgres transaction, writes each touched row
//!    at **the epoch the raise returned**, not at `epoch + 1`: the fence never
//!    goes down, so when an earlier attempt raised it and crashed before its
//!    Postgres commit, the two still end equal.
//!
//! **What each action writes on a row.**
//!
//! - Reset: a tombstone, as `crate::reset::clear_pipeline_state_in` writes it
//!   (default state, no schema, `version + 1`), at the raised epoch. A
//!   resource with no row gets one, so a page queued before the reset meets
//!   the new epoch in Postgres too.
//! - Rewind: the resource's cursor set to the request's (or cleared, when the
//!   request names none), `version + 1`, `cursor_version + 1`, at the raised
//!   epoch. The schema stays: the tables stay. A CAS on the version read: a
//!   save that slipped in between fails the task, which is retried and reads
//!   again.
//!
//! **Every touched resource's epoch moves**, even one whose cursor is already
//! where the rewind asks: the epoch is what fences a page queued before the
//! rewind, and a page queued before it would otherwise still load.

use std::collections::{BTreeMap, BTreeSet};

use airway::Schema;
use airway::connector::destinations::airhouse::REPLACE_STAGE_SUFFIX;
use airway::state::PipelineState;
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};
use uuid::Uuid;

use super::fence::FenceRaise;
use super::key::PipelineRef;
use super::state::{CONNECTOR_STATE_KEY, load_resource};

/// What a control task does.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlAction {
    /// Drop every table and clear every resource's state.
    Reset,
    /// Move the named resources' cursors (every resource when `resources` is
    /// empty) to `cursor`, or clear them when it is `None`.
    Rewind {
        resources: Vec<String>,
        cursor: Option<serde_json::Value>,
    },
}

/// One state row, as a control task reads it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowRead {
    pub epoch: i64,
    /// The tables its stored schema names; empty with no schema.
    pub tables: Vec<String>,
}

/// Every state row of `pipeline`, by resource.
pub async fn read_rows<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    pipeline: &PipelineRef,
) -> Result<BTreeMap<String, RowRead>, DbErr> {
    let prefix = pipeline.resource_state_name("");
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT pipeline_name, epoch, schema_json FROM airway_workspace_pipeline_state \
              WHERE workspace_id = $1 AND starts_with(pipeline_name, $2)",
            [workspace_id.into(), prefix.clone().into()],
        ))
        .await?;
    let mut out = BTreeMap::new();
    for row in rows {
        let name: String = row.try_get("", "pipeline_name")?;
        let Some(resource) = name.strip_prefix(&prefix) else {
            continue;
        };
        let schema: Option<serde_json::Value> = row.try_get("", "schema_json")?;
        let tables = schema
            .and_then(|s| serde_json::from_value::<Schema>(s).ok())
            .map(|s| s.tables.keys().cloned().collect())
            .unwrap_or_default();
        out.insert(
            resource.to_string(),
            RowRead {
                epoch: row.try_get("", "epoch")?,
                tables,
            },
        );
    }
    Ok(out)
}

/// What a control task does in Airhouse, decided before it does anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPlan {
    /// Each touched resource's fence, at its row's epoch + 1.
    pub raises: Vec<FenceRaise>,
    /// A reset deletes the pipeline's ledger rows with the raise.
    pub clear_ledger: bool,
    /// A reset's tables: every table a row's schema names, and each one's
    /// `replace` stage (`<table>__aw_next`). Airway's drop takes the `_raw`
    /// buffers and metadata rows with each.
    pub drop_tables: Vec<String>,
}

/// Why a control request cannot be planned.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    #[error("the pipeline declares no resource named {0:?}")]
    UnknownResource(String),
}

/// The plan for `action` over the manifest's `resources` and the stored
/// `rows` (module docs).
pub fn plan(
    action: &ControlAction,
    resources: &[String],
    rows: &BTreeMap<String, RowRead>,
) -> Result<ControlPlan, PlanError> {
    let touched: BTreeSet<String> = match action {
        // Every row too, not only the manifest's: a resource the manifest
        // dropped still has tables and a cursor, and a reset clears them.
        ControlAction::Reset => resources.iter().chain(rows.keys()).cloned().collect(),
        ControlAction::Rewind {
            resources: named, ..
        } if named.is_empty() => resources.iter().cloned().collect(),
        ControlAction::Rewind {
            resources: named, ..
        } => {
            if let Some(unknown) = named.iter().find(|r| !resources.contains(r)) {
                return Err(PlanError::UnknownResource(unknown.clone()));
            }
            named.iter().cloned().collect()
        }
    };
    let raises = touched
        .iter()
        .map(|r| FenceRaise {
            resource: r.clone(),
            epoch: rows.get(r).map_or(0, |row| row.epoch) + 1,
        })
        .collect();
    let reset = matches!(action, ControlAction::Reset);
    let drop_tables = if reset {
        let mut tables = BTreeSet::new();
        for row in rows.values() {
            for t in &row.tables {
                tables.insert(t.clone());
                tables.insert(format!("{t}{REPLACE_STAGE_SUFFIX}"));
            }
        }
        tables.into_iter().collect()
    } else {
        Vec::new()
    };
    Ok(ControlPlan {
        raises,
        clear_ledger: reset,
        drop_tables,
    })
}

/// Why [`apply_in`] wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    /// A page saved the row between the read and the write. The caller rolls
    /// back and the task is tried again.
    #[error("state_moved: the state row of `{0}` changed while the rewind ran; it is tried again")]
    Moved(String),
    #[error("{0}")]
    Db(#[from] DbErr),
}

/// Write each resource of `epochs` (what the fence raise returned) at its
/// epoch, as `action` asks (module docs), on `db`, which is the host's
/// transaction.
pub async fn apply_in<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    pipeline: &PipelineRef,
    action: &ControlAction,
    epochs: &BTreeMap<String, i64>,
) -> Result<(), ApplyError> {
    for (resource, epoch) in epochs {
        let name = pipeline.resource_state_name(resource);
        match action {
            ControlAction::Reset => {
                crate::reset::clear_pipeline_state_in(db, workspace_id, &name, Some(*epoch))
                    .await?;
            }
            ControlAction::Rewind { cursor, .. } => {
                rewind_in(
                    db,
                    workspace_id,
                    pipeline,
                    resource,
                    (cursor.as_ref(), *epoch),
                )
                .await?;
            }
        }
    }
    Ok(())
}

/// `state` with `resource`'s cursor set to `cursor`, or removed.
pub fn rewound_state(
    state: &PipelineState,
    resource: &str,
    cursor: Option<&serde_json::Value>,
) -> PipelineState {
    let mut out = state.clone();
    out.resource_states.retain(|name, _| name == resource);
    match cursor {
        Some(c) => {
            out.resource_states
                .entry(resource.to_string())
                .or_default()
                .custom
                .insert(CONNECTOR_STATE_KEY.to_string(), c.clone());
        }
        None => {
            if let Some(r) = out.resource_states.get_mut(resource) {
                r.custom.remove(CONNECTOR_STATE_KEY);
            }
        }
    }
    out
}

async fn rewind_in<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    pipeline: &PipelineRef,
    resource: &str,
    (cursor, epoch): (Option<&serde_json::Value>, i64),
) -> Result<(), ApplyError> {
    let row = load_resource(db, workspace_id, pipeline, resource).await?;
    let state = rewound_state(&row.state, resource, cursor);
    let state =
        serde_json::to_value(&state).map_err(|e| DbErr::Custom(format!("serialize state: {e}")))?;
    let name = pipeline.resource_state_name(resource);
    // From version 0 (no row) it inserts, and a row a racing page inserted
    // first is not touched: the CAS fails and the task reads again.
    let sql = if row.version == 0 {
        "INSERT INTO airway_workspace_pipeline_state \
           (workspace_id, pipeline_name, state, schema_json, version, epoch, cursor_version, \
            updated_at) \
         VALUES ($1, $2, $3, NULL, $4 + 1, $5, 1, now()) \
         ON CONFLICT (workspace_id, pipeline_name) DO NOTHING"
    } else {
        "UPDATE airway_workspace_pipeline_state SET \
           state = $3, version = $4 + 1, epoch = $5, cursor_version = cursor_version + 1, \
           updated_at = now() \
         WHERE workspace_id = $1 AND pipeline_name = $2 AND version = $4"
    };
    let written = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [
                workspace_id.into(),
                name.into(),
                state.into(),
                row.version.into(),
                epoch.into(),
            ],
        ))
        .await?
        .rows_affected();
    if written == 0 {
        return Err(ApplyError::Moved(resource.to_string()));
    }
    Ok(())
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
