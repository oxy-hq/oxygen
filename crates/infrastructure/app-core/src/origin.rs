//! Which request origins a server-side gate admits, and the CORS predicate.
//!
//! It lives in the kernel (`oxy_shared::origin`) so that a crate below this one
//! can name it without depending on `oxy-surface-core`; it is re-exported here at
//! the path every caller already names, for one release.

pub use oxy_shared::origin::*;
