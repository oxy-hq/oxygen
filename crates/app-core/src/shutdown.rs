//! Graceful-shutdown timings that more than one crate has to agree on.
//!
//! It lives in the kernel (`oxy_shared::shutdown`) so that a crate below this one
//! can name it without depending on `oxy-surface-core`; it is re-exported here at
//! the path every caller already names, for one release.

pub use oxy_shared::shutdown::*;
