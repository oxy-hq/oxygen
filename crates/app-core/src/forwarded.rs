//! The client address the load balancer saw (`X-Forwarded-For`).
//!
//! It lives in the kernel (`oxy_shared::forwarded`) so that a crate below this one
//! can name it without depending on `oxy-surface-core`; it is re-exported here at
//! the path every caller already names, for one release.

pub use oxy_shared::forwarded::*;
