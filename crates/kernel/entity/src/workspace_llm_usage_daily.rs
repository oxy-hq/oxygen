use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// What a platform surface asked of a workspace's model on one UTC day,
/// outside an agent run and outside a custom app, per source and model:
/// counts and names, never a prompt or an answer. One additive upsert per
/// call, by the call gate's one implementation (`oxy-server`'s
/// `PgLlmCallGate`). A custom app's calls are in `app_llm_usage_daily`, an
/// agent run's in its run events.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "workspace_llm_usage_daily")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub workspace_id: Uuid,
    /// The surface's fixed name (`world_model_proxy`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub source: String,
    /// The model the call was made to.
    #[sea_orm(primary_key, auto_increment = false)]
    pub model: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub day: Date,
    pub calls: i64,
    pub failed_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub last_called_at: DateTimeWithTimeZone,
}

impl ActiveModelBehavior for ActiveModel {}
