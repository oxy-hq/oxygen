//! A custom app a frontline device may call with its own device token — one
//! row per (device, app), written by an org admin. See the migration and
//! `oxy_authn::frontline_device_token`.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "org_kiosk_device_apps")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(indexed)]
    pub device_id: Uuid,
    pub app_id: Uuid,
    /// The admin who granted it; NULL once their user row is gone.
    pub granted_by: Option<Uuid>,
    pub created_at: DateTimeWithTimeZone,
}

impl ActiveModelBehavior for ActiveModel {}
