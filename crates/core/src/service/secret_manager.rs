//! The database-backed store moved to `oxy-platform` in depth G0c, and
//! [`ManagedSecret`] to `oxy-config` in depth G1 (wave G); both are re-exported
//! here at their old paths for one release.

pub use oxy_config::managed_secret::ManagedSecret;
pub use oxy_platform::secrets::secret_manager::{
    CreateSecretParams, SecretInfo, SecretManagerService, SecretWrite, UpdateSecretParams,
};
