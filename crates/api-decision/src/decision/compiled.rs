//! The compiled decision rows: one decision model by name at a revision, with
//! the control schema its `parameters.schema:` names. Moved here from
//! `oxy_config_loader::config::compiled` in domain S7, as this crate is its only reader.

use oxy_config::artifacts::ArtifactError;
use sea_orm::EntityTrait;
use serde_json::Value;
use uuid::Uuid;

/// A compiled decision and the control schema it names, if any.
pub type CompiledRows = (
    entity::decision_definitions::Model,
    Option<entity::decision_control_schemas::Model>,
);

/// One decision model by `name`, with the control schema its
/// `parameters.schema:` names (resolved against the decision file's directory,
/// same revision). The schema is `None` for an inline-parameters decision or a
/// file compile did not keep.
pub async fn resolve_decision_at(
    revision_id: Uuid,
    name: &str,
) -> Result<Option<CompiledRows>, ArtifactError> {
    let db = oxy_platform::db::establish_connection()
        .await
        .map_err(|e| ArtifactError::Backend(e.to_string()))?;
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
