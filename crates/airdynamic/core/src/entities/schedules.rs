//! `airdynamic_schedules`: when each scheduled world next scores.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "airdynamic_schedules")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub workspace_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub world: String,
    pub revision_id: Uuid,
    pub cron: String,
    pub timezone: String,
    pub next_run_at: DateTimeWithTimeZone,
    pub last_error: Option<String>,
    pub updated_at: DateTimeWithTimeZone,
}

impl ActiveModelBehavior for ActiveModel {}
