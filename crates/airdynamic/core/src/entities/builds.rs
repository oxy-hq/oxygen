//! `airdynamic_builds`: one compiled module a workspace published.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "airdynamic_builds")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub world: String,
    pub store_key: String,
    pub schema_hash: String,
    pub artifact: Option<Json>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTimeWithTimeZone,
    /// The replay gate's report (`oxy_airdynamic::gate::GateReport`); `None` until it ran.
    pub gate: Option<Json>,
    #[sea_orm(has_many)]
    pub environments: HasMany<super::environments::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
