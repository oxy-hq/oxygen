//! Reads served from the compile boundary, keyed by a revision the caller
//! already holds.
//!
//! These are pure queries: no process role, no branch gate, no ambient pin.
//! Deciding *which* revision a request reads happens once in the app's request
//! middleware and arrives here as `Origin::Compiled { revision_id }` on the
//! manager, so nothing in this module needs to know which pod it runs on.

use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Select,
};
use serde_json::Value;
use uuid::Uuid;

use super::artifacts::{
    AgentEntry, AgentRef, ArtifactError, AutomationEntry, CompiledArtifact, EvalTestEntry,
    PipelineEntry, SimulationEntry, VerifiedQueryEntry,
};

pub(super) async fn conn() -> Result<DatabaseConnection, ArtifactError> {
    crate::database::client::establish_connection()
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))
}

/// The workspace's `config.yml` at a revision, reassembled from its columns.
///
/// `Ok(None)` means the revision has no config row — a workspace mid-compile,
/// or one whose compile failed before the config landed. That is a miss, not a
/// fault, and the caller falls through to the working copy.
pub(super) async fn load_config_at(revision_id: Uuid) -> Result<Option<Value>, ArtifactError> {
    Ok(
        entity::workspace_compiled_configs::Entity::find_by_id(revision_id)
            .one(&conn().await?)
            .await
            .map_err(|e| ArtifactError::Backend(e.to_string()))?
            .map(|row| row.merged_config()),
    )
}

/// One airway pipeline's compiled `definition`, by workspace-relative path.
pub(super) async fn resolve_pipeline_at(
    revision_id: Uuid,
    file_path: &str,
) -> Result<Option<serde_json::Value>, ArtifactError> {
    Ok(entity::airway_pipelines::Entity::find()
        .filter(entity::airway_pipelines::Column::RevisionId.eq(revision_id))
        .filter(entity::airway_pipelines::Column::FilePath.eq(file_path))
        .one(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .map(|m| m.definition))
}

pub(super) async fn list_pipelines_at(
    revision_id: Uuid,
) -> Result<Vec<PipelineEntry>, ArtifactError> {
    Ok(entity::airway_pipelines::Entity::find()
        .filter(entity::airway_pipelines::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .into_iter()
        .map(|m| PipelineEntry {
            source_kind: crate::config::artifacts::pipeline_source_kind(&m.definition),
            quickbooks: crate::config::artifacts::pipeline_quickbooks_source(&m.definition),
            name: m.name,
            file_path: m.file_path,
        })
        .collect())
}

pub(super) async fn list_agents_at(revision_id: Uuid) -> Result<Vec<AgentEntry>, ArtifactError> {
    Ok(entity::agent_definitions::Entity::find()
        .filter(entity::agent_definitions::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .into_iter()
        .map(|m| AgentEntry {
            model_ref: extract_model_ref(&m.definition),
            timezone: extract_str(&m.definition, "timezone"),
            file_path: m.file_path,
            name: m.name,
        })
        .collect())
}

fn extract_model_ref(definition: &Value) -> Option<String> {
    definition
        .as_object()?
        .get("llm")?
        .as_object()?
        .get("ref")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn extract_str(definition: &Value, key: &str) -> Option<String> {
    definition
        .as_object()?
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

pub(super) async fn list_automations_at(
    revision_id: Uuid,
) -> Result<Vec<AutomationEntry>, ArtifactError> {
    Ok(entity::automation_definitions::Entity::find()
        .filter(entity::automation_definitions::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .into_iter()
        .map(|m| AutomationEntry {
            name: m.name,
            file_path: m.file_path,
            extension: m.extension,
        })
        .collect())
}

/// One automation's compiled `definition`, keyed by workspace-relative path.
pub(super) async fn resolve_automation_at(
    revision_id: Uuid,
    file_path: &str,
) -> Result<Option<Value>, ArtifactError> {
    Ok(
        entity::automation_definitions::Entity::find_by_id((revision_id, file_path.to_string()))
            .one(&conn().await?)
            .await
            .map_err(|e| ArtifactError::Backend(e.to_string()))?
            .map(|m| m.definition),
    )
}

/// One verified query's compiled SQL body, keyed by `file_path`.
///
/// Returns the `content` column rather than a `definition`: a `.sql` file has
/// no JSONB shape, its body *is* the artifact. Otherwise identical to
/// [`resolve_automation_at`].
///
/// Exists because `execute_sql`'s `sql_file` used to read the workspace
/// filesystem directly, which is fine on the `ide` singleton and fails on any
/// node without the working copy. That became reachable when
/// `oxy-hq/oxygen-internal#3056` moved airway pipelines onto the worker fleet:
/// an `airway ingest -> execute_sql rollup` chain — the standard medallion
/// gold-layer shape — failed with ENOENT on a pod that has no `/workspace`.
/// `list_verified_queries_at` below already served the whole set to the
/// analytics scan; this is the by-path lookup that read path needed.
pub(super) async fn resolve_verified_query_at(
    revision_id: Uuid,
    file_path: &str,
) -> Result<Option<String>, ArtifactError> {
    Ok(
        entity::verified_queries::Entity::find_by_id((revision_id, file_path.to_string()))
            .one(&conn().await?)
            .await
            .map_err(|e| ArtifactError::Backend(e.to_string()))?
            .map(|m| m.content),
    )
}

/// One analytics agent's compiled row, keyed by `name` (the compile key:
/// `name:`, else the path minus `.agentic.yml`). The last step of
/// `agent_ref::compiled`, after the by-path lookups.
pub(super) async fn resolve_agent_at(
    revision_id: Uuid,
    name: &str,
) -> Result<Option<AgentRef>, ArtifactError> {
    find_agent(
        revision_id,
        entity::agent_definitions::Column::Name.eq(name),
    )
    .await
}

/// One analytics agent's compiled row, keyed by workspace-relative
/// `file_path`. Same table and filter as [`resolve_agent_at`].
pub(super) async fn resolve_agent_by_path_at(
    revision_id: Uuid,
    file_path: &str,
) -> Result<Option<AgentRef>, ArtifactError> {
    find_agent(
        revision_id,
        entity::agent_definitions::Column::FilePath.eq(file_path),
    )
    .await
}

async fn find_agent(
    revision_id: Uuid,
    key: sea_orm::sea_query::SimpleExpr,
) -> Result<Option<AgentRef>, ArtifactError> {
    Ok(entity::agent_definitions::Entity::find()
        .filter(entity::agent_definitions::Column::RevisionId.eq(revision_id))
        .filter(key)
        .one(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .map(|m| AgentRef {
            name: m.name,
            file_path: m.file_path,
            definition: m.definition,
        }))
}

/// The three root singletons: one row per revision, keyed by revision alone,
/// whose `definition` is the whole file ready to round-trip back into its
/// strict type.
pub(super) async fn resolve_monitor_config_at(
    revision_id: Uuid,
) -> Result<Option<Value>, ArtifactError> {
    Ok(entity::monitor_configs::Entity::find_by_id(revision_id)
        .one(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .map(|m| m.definition))
}

pub(super) async fn resolve_reconcile_config_at(
    revision_id: Uuid,
) -> Result<Option<Value>, ArtifactError> {
    Ok(entity::reconcile_configs::Entity::find_by_id(revision_id)
        .one(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .map(|m| m.definition))
}

pub(super) async fn resolve_world_model_config_at(
    revision_id: Uuid,
) -> Result<Option<Value>, ArtifactError> {
    Ok(entity::world_model_configs::Entity::find_by_id(revision_id)
        .one(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .map(|m| m.definition))
}

/// The pushed text of each semantic view and topic in a revision, by
/// workspace-relative path, from its manifest (`revision_manifest` →
/// `compiled_sources`). Empty for a revision compiled before the manifest
/// existed, or for a file whose text the compile could not keep; the scan then
/// reads that file the way it always has.
pub(super) async fn semantic_sources_at(
    revision_id: Uuid,
) -> Result<std::collections::HashMap<String, String>, ArtifactError> {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    const SQL: &str = "SELECT m.file_path, s.content \
                       FROM revision_manifest m \
                       JOIN compiled_sources s \
                         ON s.workspace_id = m.workspace_id \
                        AND s.content_sha256 = m.content_sha256 \
                       WHERE m.revision_id = $1 AND m.kind IN ('view', 'topic')";
    let rows = conn()
        .await?
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            SQL,
            [revision_id.into()],
        ))
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?;
    rows.into_iter()
        .map(|row| {
            let path = row.try_get::<String>("", "file_path");
            let content = row.try_get::<String>("", "content");
            path.and_then(|p| content.map(|c| (p, c)))
                .map_err(|e| ArtifactError::Backend(e.to_string()))
        })
        .collect()
}

pub(super) async fn list_semantic_views_at(
    revision_id: Uuid,
) -> Result<Vec<CompiledArtifact>, ArtifactError> {
    Ok(entity::semantic_views::Entity::find()
        .filter(entity::semantic_views::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .into_iter()
        .map(|m| CompiledArtifact {
            name: m.name,
            file_path: m.file_path,
            definition: m.definition,
            blob_key: m.compiled_sql_blob_key,
        })
        .collect())
}

pub(super) async fn list_semantic_topics_at(
    revision_id: Uuid,
) -> Result<Vec<CompiledArtifact>, ArtifactError> {
    Ok(entity::semantic_topics::Entity::find()
        .filter(entity::semantic_topics::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .into_iter()
        .map(|m| CompiledArtifact {
            name: m.name,
            file_path: m.file_path,
            definition: m.definition,
            blob_key: m.compiled_sql_blob_key,
        })
        .collect())
}

pub(super) async fn list_automation_artifacts_at(
    revision_id: Uuid,
) -> Result<Vec<CompiledArtifact>, ArtifactError> {
    Ok(entity::automation_definitions::Entity::find()
        .filter(entity::automation_definitions::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .into_iter()
        .map(|m| CompiledArtifact {
            name: m.name,
            file_path: m.file_path,
            definition: m.definition,
            blob_key: None,
        })
        .collect())
}

/// Every declared world (`simulation_definitions`) at a revision.
///
/// A workspace carries a *grid* of these, so listing is the primary access
/// pattern — the runs surface enumerates what can be run before anything is.
pub(super) async fn list_simulations_at(
    revision_id: Uuid,
) -> Result<Vec<SimulationEntry>, ArtifactError> {
    Ok(entity::simulation_definitions::Entity::find()
        .filter(entity::simulation_definitions::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .into_iter()
        .map(|m| SimulationEntry {
            name: m.name,
            file_path: m.file_path,
            definition: m.definition,
        })
        .collect())
}

/// One declared world's compiled `definition`, keyed by `name`.
///
/// Name rather than path — a run references the world it is running, and that
/// reference has to survive the file being moved.
pub(super) async fn resolve_simulation_at(
    revision_id: Uuid,
    name: &str,
) -> Result<Option<Value>, ArtifactError> {
    Ok(
        entity::simulation_definitions::Entity::find_by_id((revision_id, name.to_string()))
            .one(&conn().await?)
            .await
            .map_err(|e| ArtifactError::Backend(e.to_string()))?
            .map(|m| m.definition),
    )
}

/// Every decision model (`decision_definitions`) at a revision.
pub async fn list_decisions_at(
    revision_id: Uuid,
) -> Result<Vec<entity::decision_definitions::Model>, ArtifactError> {
    entity::decision_definitions::Entity::find()
        .filter(entity::decision_definitions::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))
}

/// One decision model by `name`, with the control schema its
/// `parameters.schema:` names (resolved against the decision file's directory,
/// same revision). The schema is `None` for an inline-parameters decision or a
/// file compile did not keep.
pub async fn resolve_decision_at(
    revision_id: Uuid,
    name: &str,
) -> Result<
    Option<(
        entity::decision_definitions::Model,
        Option<entity::decision_control_schemas::Model>,
    )>,
    ArtifactError,
> {
    let db = conn().await?;
    let backend = |e: sea_orm::DbErr| ArtifactError::Backend(e.to_string());
    let Some(decision) =
        entity::decision_definitions::Entity::find_by_id((revision_id, name.to_string()))
            .one(&db)
            .await
            .map_err(backend)?
    else {
        return Ok(None);
    };
    let schema = decision
        .definition
        .pointer("/parameters/schema")
        .and_then(Value::as_str)
        .map(|s| {
            let dir = decision.file_path.rsplit_once('/').map_or("", |(d, _)| d);
            oxy_compile::decision_check::resolve_relative(dir, s)
        });
    let control = match schema {
        Some(path) => entity::decision_control_schemas::Entity::find_by_id((revision_id, path))
            .one(&db)
            .await
            .map_err(backend)?,
        None => None,
    };
    Ok(Some((decision, control)))
}

/// Every eval suite (`eval_test_definitions`) at a revision, by path, or
/// `None` when the revision was compiled before suites were a compiled kind
/// (`oxy_compile::eval_tests::SINCE_SCHEMA_VERSION`): its empty table means
/// nobody looked, not "no test files". A revision that is gone is an error.
pub(super) async fn list_eval_tests_at(
    revision_id: Uuid,
) -> Result<Option<Vec<EvalTestEntry>>, ArtifactError> {
    let db = conn().await?;
    let revision = entity::revisions::Entity::find_by_id(revision_id)
        .one(&db)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .ok_or_else(|| {
            ArtifactError::Backend(format!(
                "revision {revision_id} is no longer in the compile boundary"
            ))
        })?;
    if revision.schema_version < oxy_compile::eval_tests::SINCE_SCHEMA_VERSION {
        return Ok(None);
    }
    Ok(Some(
        entity::eval_test_definitions::Entity::find()
            .filter(entity::eval_test_definitions::Column::RevisionId.eq(revision_id))
            .order_by_asc(entity::eval_test_definitions::Column::FilePath)
            .all(&db)
            .await
            .map_err(|e| ArtifactError::Backend(e.to_string()))?
            .into_iter()
            .map(|m| EvalTestEntry {
                file_path: m.file_path,
                definition: m.definition,
            })
            .collect(),
    ))
}

pub(super) async fn list_verified_queries_at(
    revision_id: Uuid,
) -> Result<Vec<VerifiedQueryEntry>, ArtifactError> {
    Ok(entity::verified_queries::Entity::find()
        .filter(entity::verified_queries::Column::RevisionId.eq(revision_id))
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?
        .into_iter()
        .map(|m| VerifiedQueryEntry {
            file_path: m.file_path,
            content_sha256: m.content_sha256,
            content: m.content,
        })
        .collect())
}

/// The paths of every verified query at a revision, sorted, without their SQL.
/// For a caller that only names them (the Context Graph); the body stays in
/// Postgres rather than crossing the wire to be dropped.
pub(super) async fn list_verified_query_paths_at(
    revision_id: Uuid,
) -> Result<Vec<String>, ArtifactError> {
    verified_query_paths_select(revision_id)
        .into_tuple::<String>()
        .all(&conn().await?)
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))
}

/// The query behind [`list_verified_query_paths_at`]: `file_path` only.
fn verified_query_paths_select(revision_id: Uuid) -> Select<entity::verified_queries::Entity> {
    entity::verified_queries::Entity::find()
        .select_only()
        .column(entity::verified_queries::Column::FilePath)
        .filter(entity::verified_queries::Column::RevisionId.eq(revision_id))
        .order_by_asc(entity::verified_queries::Column::FilePath)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Context Graph names verified queries; it must not pull every SQL
    /// body to do it.
    #[test]
    fn verified_query_paths_select_only_the_path_in_order() {
        use sea_orm::{DbBackend, QueryTrait};
        let sql = verified_query_paths_select(Uuid::nil())
            .build(DbBackend::Postgres)
            .to_string();
        assert!(
            sql.starts_with(r#"SELECT "verified_queries"."file_path" FROM"#),
            "{sql}"
        );
        assert!(!sql.contains("content"), "{sql}");
        assert!(
            sql.contains(r#"ORDER BY "verified_queries"."file_path" ASC"#),
            "{sql}"
        );
    }

    /// `llm.ref` is nested, so a caller reaching for it must not trip over an
    /// agent that declares no `llm:` block at all — the listing still has to
    /// render, with no model rather than no agent.
    #[test]
    fn model_ref_is_read_from_the_nested_llm_block() {
        let with_llm = serde_json::json!({ "llm": { "ref": "gpt-4o" } });
        assert_eq!(extract_model_ref(&with_llm).as_deref(), Some("gpt-4o"));

        for absent in [
            serde_json::json!({}),
            serde_json::json!({ "llm": {} }),
            serde_json::json!({ "llm": "not-an-object" }),
            serde_json::json!("not-an-object"),
        ] {
            assert_eq!(extract_model_ref(&absent), None, "{absent}");
        }
    }
}
