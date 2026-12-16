//! A nonce a frontline device has already used to mint a device token — one
//! row per (device, nonce). A second insert of the same pair conflicts, and
//! that conflict is the replay refusal. Rows older than the replay window are
//! deleted as the device mints. See the migration and
//! `oxy_authn::frontline_device_key`.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "org_kiosk_device_nonces")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub device_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub nonce: String,
    pub seen_at: DateTimeWithTimeZone,
}

impl ActiveModelBehavior for ActiveModel {}
