//! The browser session cookie: its name and the one parser of it.
//!
//! Moved down from `oxy-auth` (`constants::SESSION_COOKIE_NAME`,
//! `built_in::extract_session_cookie`, which re-export it) so the custom-app
//! and org host dispatch can tell a signed-in browser without depending on
//! `oxy-auth` (internal-docs/crate-tiers.md, D5). It reads a header and
//! nothing else: whether the token is valid is still `oxy-auth`'s question.

use ::http::HeaderMap;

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
