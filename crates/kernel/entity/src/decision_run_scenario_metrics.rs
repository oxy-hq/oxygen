//! `decision_run_scenario_metrics` — candidate × scenario metric totals; the run's resume
//! checkpoint. `total` is double precision so a resumed run reproduces bit-for-bit.
//!
//! A `candidate_id` of 2^30 or more is a level of a per-entity search (DE-24), kept while
//! the run is open.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "decision_run_scenario_metrics")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub run_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub candidate_id: i32,
    #[sea_orm(primary_key, auto_increment = false)]
    pub scenario: i32,
    #[sea_orm(primary_key, auto_increment = false)]
    pub metric: String,
    pub total: f64,
    /// A level's rows only: each entity's total, little-endian doubles in the order the run
    /// pinned its entities.
    #[sea_orm(column_type = "VarBinary(StringLen::None)", nullable)]
    pub entity_totals: Option<Vec<u8>>,
    #[sea_orm(belongs_to, from = "run_id", to = "run_id", on_delete = "Cascade")]
    #[serde(skip)]
    pub decision_runs: BelongsTo<super::decision_runs::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
