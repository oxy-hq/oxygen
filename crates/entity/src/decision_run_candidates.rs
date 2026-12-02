//! `decision_run_candidates` — the candidates a decision run reported.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "decision_run_candidates")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub run_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub ordinal: i32,
    /// `baseline` | `top` | `infeasible` | `evaluated`.
    pub role: String,
    pub parameters: Json,
    pub scenarios_scored: i32,
    pub score: Json,
    pub metrics: Json,
    pub vs_baseline: Option<Json>,
    #[sea_orm(belongs_to, from = "run_id", to = "run_id", on_delete = "Cascade")]
    #[serde(skip)]
    pub decision_runs: BelongsTo<super::decision_runs::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
