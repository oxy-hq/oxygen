//! The browser session cookie: its name and the one parser of it.
//!
//! Moved down from `oxy-authn` (`constants::SESSION_COOKIE_NAME`,
//! `built_in::extract_session_cookie`, which re-export it) so the custom-app
//! and org host dispatch can tell a signed-in browser without depending on
//! `oxy-authn` (internal-docs/crate-tiers.md, D5). It reads a header and
//! nothing else: whether the token is valid is still `oxy-authn`'s question.
//!
//! That question is asked through [`SessionAuthn`], the driven port the
//! session JWT is signed and verified through, with its payload [`Claims`]
//! (Q1 P3): a kernel port with one shape, so `oxy-authn` (T1) implements it
//! directly (`oxy_authn::session_authn::SessionKeyAuthn`) and `oxy-surface-core`
//! (T2) mints and reads sessions without naming `oxy-authn`'s session key.

use ::http::HeaderMap;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::errors::OxyError;

/// Cookie name carrying the JWT for browser sessions. Set by every login
/// finalize path (Google/GitHub/Okta/magic-link) so that `*.oxygen-hq.com`
/// subdomains can be gated by the external auth proxy at
/// `/api/auth/check`. Read by `BuiltInAuthenticator::extract_token` as a
/// fallback when the `Authorization` header is absent.
pub const SESSION_COOKIE_NAME: &str = "oxy_session";

/// Look up the `oxy_session` cookie value in the request's `Cookie` header.
/// Returns `None` if the header is absent or the cookie is missing/empty.
/// Cookie headers are formatted as `name1=value1; name2=value2; ...` per
/// RFC 6265.
///
/// The canonical `oxy_session` parser — reuse this rather than re-implementing
/// the RFC 6265 split (callers drifted on the empty-value guard before).
pub fn extract_session_cookie(header: &HeaderMap) -> Option<String> {
    let prefix = format!("{SESSION_COOKIE_NAME}=");
    for value in header.get_all("cookie").iter() {
        let raw = match value.to_str() {
            Ok(v) => v,
            Err(_) => continue,
        };
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some(token) = trimmed.strip_prefix(prefix.as_str())
                && !token.is_empty()
            {
                return Some(token.to_string());
            }
        }
    }
    None
}

/// The payload of a browser session's JWT. Moved down from `oxy-surface-core`'s
/// `session` with the port (Q1 P3); its wire shape is unchanged.
#[derive(Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub email: String,
    pub exp: usize,
    pub iat: usize,
}

/// Signs and verifies a browser session's JWT with this deployment's session
/// key. The key never leaves the implementation.
#[async_trait]
pub trait SessionAuthn: Send + Sync {
    /// `claims` as a JWT under the default header, signed with the session
    /// key. An error when the key cannot be read or the token not encoded;
    /// the implementation logs the encode failure, the caller answers 500.
    async fn sign_session(&self, claims: &Claims) -> Result<String, OxyError>;

    /// The claims of `jwt` when it is signed with the session key and not
    /// expired (the default validation). `None` for anything else, including
    /// when the key itself cannot be read.
    async fn verify_session(&self, jwt: &str) -> Option<Claims>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_headers(cookie: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("cookie", cookie.parse().unwrap());
        h
    }

    #[test]
    fn extract_session_cookie_returns_value_when_alone() {
        let h = make_headers("oxy_session=jwt-token");
        assert_eq!(extract_session_cookie(&h).as_deref(), Some("jwt-token"));
    }

    #[test]
    fn extract_session_cookie_returns_value_when_with_others() {
        let h = make_headers("foo=bar; oxy_session=jwt-token; baz=qux");
        assert_eq!(extract_session_cookie(&h).as_deref(), Some("jwt-token"));
    }

    #[test]
    fn extract_session_cookie_returns_none_when_missing() {
        let h = make_headers("foo=bar; baz=qux");
        assert!(extract_session_cookie(&h).is_none());
    }

    #[test]
    fn extract_session_cookie_returns_none_when_empty_value() {
        let h = make_headers("oxy_session=; foo=bar");
        assert!(extract_session_cookie(&h).is_none());
    }
}
