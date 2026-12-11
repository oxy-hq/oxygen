//! Shared infrastructure and types for Oxy
//!
//! This crate provides common functionality used across all Oxy slices:
//! - Database operations and connection management  
//! - Storage abstractions (local, S3, etc.)
//! - Error types and handling
//! - Common domain types
//!
//! Note: Some modules (checkpoint) have been temporarily disabled due to
//! circular dependencies with core. They will be refactored in a future update.

pub mod airhouse_pool;
pub mod anomaly_severity;
pub mod app_secret_name;
pub mod burn_rate;
pub mod claude_pricing;
pub mod cli_workspace;
pub mod custom_app_environment;
pub mod custom_apps_planes;
pub mod db_pool_metrics;
pub mod domain;
pub mod ducklake_sql;
pub mod duration_opt;
pub mod email;
pub mod errors;
pub mod feature_flags;
pub mod file_duckdb_limits;
pub mod fleet_role;
pub mod forwarded;
pub mod gated_caller;
pub mod hosts;
pub mod infrastructure;
pub mod jinja;
pub mod key_validation;
/// Per-model token rates and a call's cost (moved from `agentic_llm::pricing`, domain R7).
pub mod llm_pricing;
pub mod llm_usage;
pub mod log_noise;
pub mod metric_usage;
pub mod oltp_branch_limits;
pub mod oltp_writer;
pub mod org_secrets;
pub mod origin;
pub mod pin_scope;
pub mod read_plane;
pub mod request_path;
pub mod semantic_error;
pub mod semantic_pin_seam;
pub mod session_cookie;
pub mod shutdown;
pub mod slack_env;
pub mod sql_literal;
pub mod state_dir;
pub mod theme;
pub mod token_shape;
pub mod ttl_lru;
/// The usage report's week (moved from `oxy_usage_report::period`, domain backlog).
pub mod usage_period;
pub mod utils;
pub mod workspace_actions;
pub mod workspace_fs_probe;
pub mod workspace_request_facts;

// Re-export commonly used items
pub use errors::OxyError;
pub use key_validation::{KeyValidationError, KeyValidationErrorKind};
