//! How a workspace resolves a secret by name: [`SecretsManager`] over the
//! environment, the database store ([`SecretsDatabaseStorage`] over
//! `SecretManagerService`), or the database with an environment fallback.
//!
//! Moved here from `oxy_config_loader::adapters::secrets` in depth G0c (wave G, G-DESIGN F4)
//! so the crates below `oxy` that resolve a workspace's secrets can name it;
//! `oxy` re-exports it at the old path for one release.

mod database;
mod environment;
mod manager;
mod storage;

pub use database::SecretsDatabaseStorage;
pub use manager::SecretsManager;
pub use storage::SecretsStorage;
