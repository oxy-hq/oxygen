//! Auth-related string constants.
//!
//! Header names and JWT secret keys lifted out of `oxy::config::constants` so
//! that `oxy-auth` no longer needs to import from `oxy`. The `oxy` crate
//! re-exports these from `oxy::config::constants` for source compatibility.

pub const DEFAULT_API_KEY_HEADER: &str = "X-API-Key";

/// HTTP header carrying the bearer JWT.
pub const AUTHENTICATION_HEADER_KEY: &str = "authorization";

/// Cookie name carrying the JWT for browser sessions. Defined in
/// `oxy_shared::session_cookie` (moved down so the host dispatch can read it
/// without `oxy-auth`); re-exported here for source compatibility.
pub use oxy_shared::session_cookie::SESSION_COOKIE_NAME;
