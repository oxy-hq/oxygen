//! `SeaORM` Entity for a catalog install's store state
//! (`internal-docs/catalog-apps.md` §2.6).
//!
//! One row per install: whether its store holds the catalog app's production
//! files. `store` is `needs_store`, `ready` or `failed`; a `failed` install
//! keeps serving `pinned_build_id`, the last build whose files it holds.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "catalog_install_state")]
pub struct Model {
    /// The install. `ON DELETE CASCADE`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub install_id: Uuid,
    /// The catalog app it installs. `ON DELETE CASCADE`.
    pub catalog_app_id: Uuid,
    pub org_id: Uuid,
    /// `needs_store`, `ready` or `failed`.
    pub store: String,
    /// The build a `failed` install keeps serving. `ON DELETE SET NULL`.
    pub pinned_build_id: Option<Uuid>,
    /// Why the last apply failed, for the operator.
    pub last_error: Option<String>,
    pub updated_at: DateTimeWithTimeZone,
}

impl ActiveModelBehavior for ActiveModel {}
