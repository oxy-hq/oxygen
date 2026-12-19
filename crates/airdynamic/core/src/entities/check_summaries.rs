//! `airdynamic_check_summaries`: how many times a check fired in a run. Counts only;
//! the detail, with entity keys, stays in Airhouse.
//!
//! `target` and `producer` are `''` when absent, never NULL, so the key is total.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "airdynamic_check_summaries")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub workspace_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub world: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub world_kind: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub run_id: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub check_code: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub target: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub producer: String,
    pub count: i64,
    pub written_at: DateTimeWithTimeZone,
}

impl ActiveModelBehavior for ActiveModel {}
