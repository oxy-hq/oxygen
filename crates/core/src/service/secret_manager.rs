//! The database-backed store moved to `oxy-platform` in depth G0c; the two
//! names its remaining callers use are re-exported here at their old paths.

pub use oxy_platform::secrets::secret_manager::{CreateSecretParams, SecretManagerService};
