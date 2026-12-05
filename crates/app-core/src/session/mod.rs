//! The session plumbing every sign-in path shares: the session JWT and the
//! `oxy_session` cookie that carries it, the login payload, and `return_to`
//! validation. (The link bases left
//! for `oxy_host_dispatch::link_base` in domain S2-c.)
//!
//! A `Request` module of the app-core charter (`charter_tests.rs`), not a
//! context: the sign-in routes themselves (magic link, OAuth, dev sign-in, the
//! mobile app's sign-in, `/user` and `/logout`) are `oxy-api-identity`'s, and
//! import this directly (the prelude's `session` until decompose R1), beside frontline's PIN
//! sign-in and a token's browser sign-in, which mint the same session. Down from
//! `oxy-app`'s `server::api::auth` on 2026-11-21 (its re-export there went in decompose SHM).
//!
//! - [`dto`]: the session's own shapes (`AuthResponse`, `UserInfo`, `OrgInfo`).
//! - [`ops`]: minting the token, the cookie and its attributes, the login
//!   response and `return_to` validation.
//!
//! The JWT is signed and verified through the kernel port
//! `oxy_shared::session_cookie::SessionAuthn` (its payload, `Claims`, beside
//! it), which `oxy-authn` implements and each surface hands in, so this crate
//! names no `oxy-authn` session mechanics (Q1 P3).
//!
//! A token session's response and hydration (`token_session`) left for
//! `oxy-api-identity`, its one consumer, in Q1 P3.

mod cookie_session;
mod dto;
mod ops;

pub use dto::{AuthResponse, OrgInfo, UserInfo};
// The request's link base (`extract_base_url_from_headers`,
// `extract_link_base_for_authenticated_request`, `origin_named_by_request`,
// `pin_org_subdomain_to_app_host`, `LOCAL_DEFAULT_BASE`) is
// `oxy_host_dispatch::link_base`'s since domain S2-c: the pin reads the hosts.
pub use ops::{
    SESSION_TTL_SECS, SessionCookieAttributes, build_session_cookie,
    build_session_cookie_with_max_age, clear_session_cookie, create_auth_token,
    create_auth_token_with_ttl, finalize_login, is_request_secure, login_response,
    render_session_cookie, session_cookie_attributes, session_payload, validate_return_to_url,
};

// The kiosk probe (`frontline_devices::device_status`) reports whose session
// a request's cookie carries, decoded without re-minting it.
pub use cookie_session::session_cookie_user_id;
