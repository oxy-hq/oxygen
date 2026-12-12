//! Platform glue: database connection pooling, the encrypted org secret store,
//! and the object-store client callers outside the custom-app domain share
//! ([`s3`]).
//!
//! Extracted from `oxy` core so leaf crates (`airhouse`, future integrations)
//! can use these primitives without depending on the full `oxy` crate.
//! Callers name them here: `oxy`'s re-export shims (`oxy::database::client`,
//! `oxy_config_loader::adapters::secrets`, `oxy::service::secret_manager`) went in domain
//! S7-6.

pub mod db;
/// The `users` query filters, now `entity::filters`; re-exported at their old
/// path so no caller changed.
pub mod filters {
    pub use entity::filters::*;
}
pub mod platform_db;
pub mod s3;
pub mod secrets;

pub use platform_db::ProcessPlatformDb;
