//! Auth-related string constants.
//!
//! Header names and JWT secret keys lifted out of `oxy_config_loader::config::constants` so
//! that `oxy-authn` no longer needs to import from `oxy`. The `oxy` crate
//! re-exports these from `oxy_config_loader::config::constants` for source compatibility.

/// The API-key header and the bearer header. Defined in
/// `oxy_shared::token_shape` with the prefix tests that read them; re-exported
/// here for source compatibility.
pub use oxy_shared::token_shape::{AUTHENTICATION_HEADER_KEY, DEFAULT_API_KEY_HEADER};

/// Cookie name carrying the JWT for browser sessions. Defined in
/// `oxy_shared::session_cookie` (moved down so the host dispatch can read it
/// without `oxy-authn`); re-exported here for source compatibility.
pub use oxy_shared::session_cookie::SESSION_COOKIE_NAME;
