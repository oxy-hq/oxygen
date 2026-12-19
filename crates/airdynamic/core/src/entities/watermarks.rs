//! `airdynamic_watermarks`: the run ledger and lease of one world in one world kind.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "airdynamic_watermarks")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub workspace_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub world: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub world_kind: String,
    pub live_watermark: Option<i64>,
    pub replay_watermark: Option<i64>,
    pub run_id: Option<String>,
    pub lease_owner: Option<String>,
    pub lease_until: Option<DateTimeWithTimeZone>,
    pub last_written_at: Option<i64>,
    pub updated_at: DateTimeWithTimeZone,
}

impl ActiveModelBehavior for ActiveModel {}
