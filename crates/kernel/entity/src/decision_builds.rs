//! `decision_builds` — one row per published decision module (`oxyc decision publish`): a
//! decision's module is built and stored on its own, not inside an app's bundle.
//!
//! `build_id` is the build-store key (under the decision's own store namespace,
//! `oxy_api_decision::decision::builds::store_key`); `file_sha256` is the sha256 of
//! the `.decision.yml` it was built against, compared with the compiled file's
//! (`decision_definitions.file_sha256`) before a run opens it.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::compact_model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "decision_builds")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub decision_name: String,
    pub build_id: String,
    pub module_sha256: String,
    pub file_sha256: String,
    pub commit_sha: Option<String>,
    pub published_by: Option<Uuid>,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
