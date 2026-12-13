use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// What a custom app's functions asked of the workspace's model on one UTC
/// day, per function, environment and model: counts and names, never a prompt
/// or an answer. One additive upsert per `ctx.llm.complete` call
/// (`host/llm_usage.rs`); read by the app console's Model calls panel.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "app_llm_usage_daily")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub app_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub function_name: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub environment: String,
    /// The model that answered; for a failed call, the name the function
    /// asked for, or `default`.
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
