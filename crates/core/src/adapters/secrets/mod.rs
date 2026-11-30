// `SecretsManager` and its storages moved to `oxy_platform::secrets::store` in
// depth G0c (wave G, G-DESIGN F4); re-exported here at the old
// `oxy::adapters::secrets` paths for one release.
pub use oxy_platform::secrets::store::{SecretsDatabaseStorage, SecretsManager, SecretsStorage};

// Re-export `OrgSecretsService` from `oxy-platform` under its legacy
// `oxy::adapters::secrets::OrgSecretsService` path. The implementation moved
// to platform so leaf integrations (airhouse, future ones) can use it without
// depending on the full `oxy` crate. The envelope-crypto helpers ride along
// for callers that need to seal small values under the master key without
// going through the org_secrets table, and so does the boot check that the
// master key opens what this database was sealed with (`key_check`), and the
// loader for a master key kept in Postgres under KMS (`master_key`).
pub use oxy_platform::secrets::{OrgSecretsService, envelope, key_check, master_key};
