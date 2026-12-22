//! The inputs a run pins on its first start (ruling R-a4), on the run row.

use entity::decision_runs;
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{DatabaseConnection, DbErr};
use serde_json::Value;

use super::{Claimant, held};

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
    /// When the inputs were read (`decision_runs.issued_at`): what a recorded forecast's
    /// steps count from (`airdynamic_record::issued_at`).
    pub issued_at: chrono::DateTime<chrono::Utc>,
}

/// Write the pinned inputs on a run's first start. Fenced like progress: a closed run's
/// evidence is not rewritten, and an attempt whose claim was taken over cannot replace the
/// holder's pin with what it read (DE-07). `false` when refused.
pub async fn pin_inputs(
    db: &DatabaseConnection,
    who: Claimant,
    pinned: PinnedInputs,
) -> Result<bool, DbErr> {
    use decision_runs::Column as C;
    let moved = held(who)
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
        .col_expr(C::IssuedAt, Expr::value(pinned.issued_at.fixed_offset()))
        .exec(db)
        .await?;
    Ok(moved.rows_affected > 0)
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
/// a closed run's evidence is not rewritten. Fenced on `who`'s claim (DE-07): `false` when
/// refused, which a row already pinned is not.
pub async fn pin_entities(
    db: &DatabaseConnection,
    who: Claimant,
    entities: &[String],
) -> Result<bool, DbErr> {
    use decision_runs::Column as C;
    let keys = Expr::value(Value::from(entities.to_vec()));
    let moved = held(who)
        .col_expr(
            C::Entities,
            Func::coalesce([Expr::col(C::Entities), keys]).into(),
        )
        .exec(db)
        .await?;
    Ok(moved.rows_affected > 0)
}
