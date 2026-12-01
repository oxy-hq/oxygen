//! `SeaORM` Entity for catalog apps: an app its publisher offers for other
//! orgs to install.
//!
//! The app is an ordinary `apps` row in the publisher's org and holds the
//! builds. An install is an `apps` row in the installing org with
//! `source_type = 'catalog'`, serving this app's builds. See
//! `internal-docs/catalog-apps.md`.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "catalog_apps")]
pub struct Model {
    /// The offered app. `ON DELETE RESTRICT`: it cannot be deleted while
    /// listed.
    #[sea_orm(primary_key, auto_increment = false)]
    pub app_id: Uuid,
    /// Who listed it. `ON DELETE SET NULL`.
    pub listed_by: Option<Uuid>,
    pub listed_at: DateTimeWithTimeZone,
    /// Installed into every org, not only the ones staff pick
    /// (`internal-docs/catalog-apps.md` §2.6).
    pub is_default: bool,
    #[sea_orm(
        belongs_to,
        from = "app_id",
        to = "id",
        on_update = "NoAction",
        on_delete = "Restrict"
    )]
    #[serde(skip)]
    pub apps: BelongsTo<super::apps::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
