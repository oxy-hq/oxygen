//! The named environments of a custom app (`production`, `staging`, `dev-<handle>`).
//!
//! It lives in the kernel (`oxy_shared::custom_app_environment`) so that a crate below this one
//! can name it without depending on `oxy-surface-core`; it is re-exported here at
//! the path every caller already names, for one release.

pub use oxy_shared::custom_app_environment::*;
