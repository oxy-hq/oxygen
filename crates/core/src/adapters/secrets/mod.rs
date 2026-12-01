// `SecretsManager` moved to `oxy_platform::secrets::store` in depth G0c (wave
// G, G-DESIGN F4); re-exported here at its old `oxy::adapters::secrets` path
// for the callers that still name it there.
pub use oxy_platform::secrets::store::SecretsManager;

// The envelope-crypto helpers, the boot check that the master key opens what
// this database was sealed with (`key_check`), and the loader for a master
// key kept in Postgres under KMS (`master_key`), all `oxy-platform`'s,
// re-exported at their old `oxy::adapters::secrets` paths for the callers
// that still name them there.
pub use oxy_platform::secrets::{envelope, key_check, master_key};
