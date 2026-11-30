#![recursion_limit = "256"]

pub mod adapters;
pub mod api_types;
pub mod config;
pub mod connector;
pub mod constants;
pub mod database;
pub mod exec_runtime;
pub mod exec_types;
/// Moved to the kernel in depth G0a; re-exported for one release.
pub use oxy_shared::file_duckdb_limits;
pub mod github;
pub mod metrics;
pub mod observability;
pub mod render;
pub mod semantic;
pub mod service;
pub mod state_dir;
/// `StyledText`, the CLI output styling, lives in `oxy-shared` so a crate can
/// style output without depending on `oxy`; re-exported here for its callers.
pub use oxy_shared::theme;
pub mod types;
pub mod utils;
pub use oxy_shared as shared;
/// Moved to the kernel in depth G0a; re-exported for one release.
pub use oxy_shared::workspace_fs_probe;
pub use render::{ClientRenderer, render_stream};
