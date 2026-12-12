//! The workspace's default bucketing timezone: the file-level `timezone` of
//! `.monitor.yml`, read from the compiled row. `oxy-config`'s since domain S3 B2
//! (`oxy_config::monitor_timezone`, beside the `CompiledDefinitions` port it
//! reads); re-exported here at its old path.

pub use oxy_config::monitor_timezone::*;
