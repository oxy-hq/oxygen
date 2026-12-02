#![recursion_limit = "256"]

pub mod adapters;
pub mod config;
pub mod connector;
pub mod constants;
pub mod database;
pub mod github;
pub mod semantic;
pub mod service;
/// `StyledText`, the CLI output styling, lives in `oxy-shared` so a crate can
/// style output without depending on `oxy`; re-exported here for its callers.
pub use oxy_shared::theme;
pub mod utils;
/// Moved to the kernel in depth G0a; re-exported for one release.
pub use oxy_shared::workspace_fs_probe;
