//! Moved to `oxy_compile::servability` in depth G0b (wave G, G-DESIGN F12),
//! beside the compiled rows it reads, so the crates that apply the pin rule
//! (custom apps, workspace previews, the app-core resolver) need not depend on
//! `oxy` for it. The check there is generic over the config type; these
//! wrappers name this binary's [`Config`] and keep the old non-generic API at
//! the old path for one release. They share the one validity cache, which is
//! keyed by the config type.

use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::config::model::Config;

pub use oxy_compile::servability::{PinRefusal, check_revision, load_config_value};

/// [`oxy_compile::servability::check_pinnable`] over [`Config`].
pub async fn check_pinnable(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    revision_id: Uuid,
) -> Result<entity::revisions::Model, PinRefusal> {
    oxy_compile::servability::check_pinnable::<Config>(db, workspace_id, revision_id).await
}

/// [`oxy_compile::servability::revision_is_servable`] over [`Config`].
pub async fn revision_is_servable(db: &DatabaseConnection, revision_id: Uuid) -> bool {
    oxy_compile::servability::revision_is_servable::<Config>(db, revision_id).await
}

/// [`oxy_compile::servability::revision_config_loads`] over [`Config`].
pub async fn revision_config_loads(db: &DatabaseConnection, revision_id: Uuid) -> bool {
    oxy_compile::servability::revision_config_loads::<Config>(db, revision_id).await
}
