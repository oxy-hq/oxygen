//! `oxy-config`: the workspace configuration language — the `config.yml`
//! model and the file types it names (automations, tests, health checks,
//! pre-aggregation, auth), their parsing and validation, and the LLM model
//! config schema.
//!
//! A kernel (T0) contract since domain T0, naming no internal crate since
//! domain V3-d6 (`oxy-airlayer-compat` went in V3-c, which gave `ScanDir`
//! plain parts and the load to compat, and `oxy-shared` in V3-d6), so every
//! domain can name the config types without depending on `oxy`, which keeps
//! the loading (the `ConfigManager`, the workspace manager, secrets) and is
//! re-tiered above the domains in depth G6. Moved out of `oxy_config_loader::config` (and `oxy-llm`, now deleted)
//! in depth G1 (wave G, `G-DESIGN.md` §3).
//!
//! Secrets are named, not held: a field that reads one takes the kernel
//! [`SecretResolver`](secret_resolver::SecretResolver), which the
//! platform's stores implement. `model` imports it as `Secrets`, which keeps
//! the signatures as short as the `&SecretsManager` they replaced.

/// The `.airway.yml` pipeline spec (`agentic_airway::config`'s until the domain backlog).
pub mod airway_spec;
pub mod artifacts;
pub mod auth;
mod config_impl;
pub mod connection_string;
pub mod constants;
/// The one recipe for teaching DuckDB to read `s3://` URLs (oxy-shared's until
/// domain V3-d1).
pub mod duckdb_s3;
pub mod error;
pub mod header_value;
pub mod health_check;
pub mod llm;
pub mod local_workspace;
pub mod managed_secret;
pub mod model;
pub mod monitor_timezone;
pub mod oxy;
pub mod preagg_check;
/// The credential scrubber for connector errors (oxy-shared's until domain V3-d1).
pub mod redact;
pub mod revision_reads;
pub mod scan_dir;
pub mod schema_type_converter;
pub mod secret_resolver;
pub mod semantic_files;
mod semantic_impls;
pub mod semantic_query;
pub mod session_filters;
pub mod sql_quoting;
pub mod test_config;
mod test_expect;
pub mod tool_params;
pub mod validate;
pub mod workspace_origin;
pub mod workspace_request_values;
pub mod workspace_source;

pub use error::ConfigError;

#[cfg(test)]
mod test_support;
