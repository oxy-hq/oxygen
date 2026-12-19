//! `airdynamic_models`: the model registry. Identity and provenance only, never weights.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "airdynamic_models")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub model_id: Uuid,
    pub workspace_id: Uuid,
    pub world: String,
    pub producer: String,
    pub model_version: String,
    pub config_hash: String,
    pub model_kind: String,
    pub architecture: Option<String>,
    pub trained_world: Option<String>,
    pub trained_world_kind: Option<String>,
    pub fit_from: Option<DateTimeWithTimeZone>,
    pub fit_to: Option<DateTimeWithTimeZone>,
    pub created_at: DateTimeWithTimeZone,
}

impl ActiveModelBehavior for ActiveModel {}
