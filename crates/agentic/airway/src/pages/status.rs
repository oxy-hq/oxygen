//! What an operator reads of a manifest pipeline's state rows (pipelines
//! design §8.1, `GET …/pipelines/{p}`): per resource, whether a cursor is
//! kept and how large it is, the counters, and the tables its schema names.
//!
//! **Never the cursor.** A cursor is the source's and may hold anything
//! (§10), so only its presence and its size in bytes leave this module. The
//! size is the one a rewind's cursor is checked against: its JSON encoding.

use std::collections::BTreeMap;

use airway::Schema;
use airway::state::PipelineState;
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};
use uuid::Uuid;

use super::key::PipelineRef;
use super::state::CONNECTOR_STATE_KEY;

/// One resource's state row, without its cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceSummary {
    /// The cursor's JSON size in bytes; `None` when no cursor is kept.
    pub cursor_bytes: Option<u64>,
    pub version: i64,
    pub epoch: i64,
    pub cursor_version: i64,
    /// The tables the row's schema names, in name order; empty with no
    /// schema yet or after a reset.
    pub tables: Vec<String>,
    /// When the row was last written: a page's save, a reset or a rewind.
    pub updated_at: DateTime<Utc>,
}

/// The size of `resource`'s cursor in `state`, if it keeps one.
pub fn cursor_bytes(state: &PipelineState, resource: &str) -> Option<u64> {
    state
        .resource_states
        .get(resource)
        .and_then(|r| r.custom.get(CONNECTOR_STATE_KEY))
        .filter(|v| !v.is_null())
        .map(|v| serde_json::to_vec(v).map_or(0, |b| b.len() as u64))
}

/// Every state row of `pipeline` in `workspace_id`, by resource. A resource
/// with no row yet is absent. A row whose state or schema does not parse
/// reads as no cursor and no tables: this is a status read, and one bad row
/// must not hide the others.
pub async fn resource_summaries<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    pipeline: &PipelineRef,
) -> Result<BTreeMap<String, ResourceSummary>, DbErr> {
    let prefix = pipeline.resource_state_name("");
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT pipeline_name, state, schema_json, version, epoch, cursor_version, \
                    updated_at \
               FROM airway_workspace_pipeline_state \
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
        let state: serde_json::Value = row.try_get("", "state")?;
        let schema: Option<serde_json::Value> = row.try_get("", "schema_json")?;
        let cursor = serde_json::from_value::<PipelineState>(state)
            .ok()
            .and_then(|s| cursor_bytes(&s, resource));
        let tables = schema
            .and_then(|s| serde_json::from_value::<Schema>(s).ok())
            .map(|s| {
                let mut names: Vec<String> = s.tables.keys().cloned().collect();
                names.sort();
                names
            })
            .unwrap_or_default();
        out.insert(
            resource.to_string(),
            ResourceSummary {
                cursor_bytes: cursor,
                version: row.try_get("", "version")?,
                epoch: row.try_get("", "epoch")?,
                cursor_version: row.try_get("", "cursor_version")?,
                tables,
                updated_at: row.try_get("", "updated_at")?,
            },
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::state::with_cursor;

    #[test]
    fn a_cursor_is_measured_never_read_back() {
        let empty = PipelineState::default();
        assert_eq!(cursor_bytes(&empty, "issues"), None);
        let kept = with_cursor(
            &empty,
            "issues",
            serde_json::json!({ "since": "2026-12-01" }),
        );
        assert_eq!(
            cursor_bytes(&kept, "issues"),
            Some(r#"{"since":"2026-12-01"}"#.len() as u64)
        );
        assert_eq!(cursor_bytes(&kept, "pulls"), None);
        let cleared = with_cursor(&empty, "issues", serde_json::Value::Null);
        assert_eq!(cursor_bytes(&cleared, "issues"), None);
    }
}
