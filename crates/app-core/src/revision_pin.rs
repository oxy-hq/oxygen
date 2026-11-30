//! Moved to `oxy::config::servability` (2026-11-27, crate depth stage C, PR D),
//! beside `Config` and compiled storage, so `oxy-previews` can apply the pin
//! rule without depending on `oxy-app-core`. Re-exported here at its old path
//! for one release.

//!
//! Since depth G4c (wave G) this names `oxy_compile::servability` directly,
//! over `oxy_config`'s [`Config`], so `oxy-app-core` does not depend on `oxy`.
//! The validity cache is the one in `oxy_compile::servability`, keyed by the
//! config type, which `oxy`'s wrappers share.

use oxy_config::model::Config;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

pub use oxy_compile::servability::{PinRefusal, check_revision};

/// [`oxy_compile::servability::check_pinnable`] over [`Config`].
pub async fn check_pinnable(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    revision_id: Uuid,
) -> Result<entity::revisions::Model, PinRefusal> {
    oxy_compile::servability::check_pinnable::<Config>(db, workspace_id, revision_id).await
}
