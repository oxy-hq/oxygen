//! Moved to `oxy_host_dispatch::custom_app_env_request` (depth D5), so that a crate below this
//! one (`oxy-custom-apps`) can name it without depending on `oxy-app-core`.
//! Re-exported here at the path every caller already names, for one release;
//! new code names the `oxy_host_dispatch` path.

pub use oxy_host_dispatch::custom_app_env_request::*;
