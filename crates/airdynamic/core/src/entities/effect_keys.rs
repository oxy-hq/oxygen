//! `airdynamic_effect_keys`: idempotency keys of effects already attempted.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "airdynamic_effect_keys")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub effect_key: String,
    pub run_id: String,
    pub status: String,
    pub executed_at: Option<DateTimeWithTimeZone>,
}

impl ActiveModelBehavior for ActiveModel {}
