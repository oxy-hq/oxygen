//! The bounded, TTL'd in-process cache for the custom-app hot paths.
//!
//! It lives in the kernel (`oxy_shared::ttl_lru`) so that a crate below this one
//! can name it without depending on `oxy-surface-core`; it is re-exported here at
//! the path every caller already names, for one release.

pub use oxy_shared::ttl_lru::*;
