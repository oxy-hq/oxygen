//! The inputs a run pins on its first start (ruling R-a4), on the run row.

use entity::decision_runs;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, QueryFilter};
use serde_json::Value;
use uuid::Uuid;

use super::guarded;

/// What a run read before its first batch, pinned so a resume can prove it reads the same
/// (ruling R-a4) and anyone can see what the answer was computed from.
#[derive(Debug, Clone)]
pub struct PinnedInputs {
    /// A `u64` bit-cast to `i64`.
    pub seed: i64,
    pub spec_hash: String,
    pub control_schema_revision: Option<String>,
    pub module_hash: String,
    pub initial_state_hash: String,
    pub current_parameters_hash: String,
    pub inputs_as_of: Value,
    pub parameter_space: Value,
}

/// Write the pinned inputs on a run's first start. Guarded like progress: a closed run's
/// evidence is not rewritten.
pub async fn pin_inputs(
    db: &DatabaseConnection,
    run_id: Uuid,
    pinned: PinnedInputs,
) -> Result<(), DbErr> {
    use decision_runs::Column as C;
    guarded()
        .col_expr(C::Seed, Expr::value(pinned.seed))
        .col_expr(C::SpecHash, Expr::value(pinned.spec_hash))
        .col_expr(
            C::ControlSchemaRevision,
            Expr::value(pinned.control_schema_revision),
        )
        .col_expr(C::ModuleHash, Expr::value(pinned.module_hash))
        .col_expr(C::InitialStateHash, Expr::value(pinned.initial_state_hash))
        .col_expr(
            C::CurrentParametersHash,
            Expr::value(pinned.current_parameters_hash),
        )
        .col_expr(C::InputsAsOf, Expr::value(pinned.inputs_as_of))
        .col_expr(C::ParameterSpace, Expr::value(pinned.parameter_space))
        .filter(C::RunId.eq(run_id))
        .exec(db)
        .await
        .map(|_| ())
}

/// The entity keys `run` pinned on its first start (`decision_runs.entities`): `None`
/// before then, `Err` when the column holds something other than a list of keys.
pub fn pinned_entities(run: &decision_runs::Model) -> Result<Option<Vec<String>>, String> {
    run.entities
        .as_ref()
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|e| format!("the run's pinned entities are unreadable: {e}"))
}

/// Pin the entity keys a run simulates, once: a row that already holds them keeps them, and
/// a closed run's evidence is not rewritten.
pub async fn pin_entities(
    db: &DatabaseConnection,
    run_id: Uuid,
    entities: &[String],
) -> Result<(), DbErr> {
    use decision_runs::Column as C;
    guarded()
        .col_expr(C::Entities, Expr::value(Value::from(entities.to_vec())))
        .filter(C::RunId.eq(run_id))
        .filter(C::Entities.is_null())
        .exec(db)
        .await
        .map(|_| ())
}
