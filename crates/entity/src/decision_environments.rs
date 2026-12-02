//! `decision_environments` — which build each of a decision's environments serves:
//! `production` or `staging`, as `app_environments` does for an app. A publish points
//! staging at the new build; a promote moves production to staging's.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::compact_model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "decision_environments")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub workspace_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub decision_name: String,
    /// `production` | `staging` (DB CHECK).
    #[sea_orm(primary_key, auto_increment = false)]
    pub name: String,
    /// `decision_builds.id`.
    pub build_id: Uuid,
    pub updated_by: Option<Uuid>,
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
