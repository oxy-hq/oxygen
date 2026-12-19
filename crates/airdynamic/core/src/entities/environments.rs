//! `airdynamic_environments`: which build each environment of a world serves.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "airdynamic_environments")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub workspace_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub world: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub environment: String,
    pub build_id: Uuid,
    pub served_at: Option<DateTimeWithTimeZone>,
    #[sea_orm(belongs_to, from = "build_id", to = "id")]
    pub build: BelongsTo<super::builds::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
