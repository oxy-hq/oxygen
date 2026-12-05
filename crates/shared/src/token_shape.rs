//! **The shape of a presented credential**: which header carries it, and
//! which new-format token family a value claims by its prefix.
//!
//! Pure tests of headers and strings, with no database read, no checksum and
//! no trust: a value that *claims* a prefix may still be refused. Moved down
//! from `oxy-authn` (`token::{format, dispatch}`, domain CA5) so that a domain
//! fencing a route before authentication runs (the custom-app serve tree)
//! and a path counting token use names no authentication crate. `oxy-authn`
//! re-exports every item at its old path.

use http::HeaderMap;

/// The header an API key or token may be sent in, beside `Authorization`.
pub const DEFAULT_API_KEY_HEADER: &str = "X-API-Key";

/// HTTP header carrying the bearer JWT.
pub const AUTHENTICATION_HEADER_KEY: &str = "authorization";

/// Personal access token prefix.
pub const PAT_PREFIX: &str = "oxy_pat_";
/// Service-account token prefix.
pub const SAT_PREFIX: &str = "oxy_sat_";
/// Trusted-access (OIDC-exchanged) token prefix (Phase 4; recognised only).
pub const CI_PREFIX: &str = "oxy_ci_";
/// Sandbox agent token prefix (sandbox agent credential design §2).
pub const SBX_PREFIX: &str = "oxy_sbx_";

/// What a presented credential claims to be, judged by its shape alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenFormat {
    /// `oxy_pat_…`
    Personal,
    /// `oxy_sat_…`
    ServiceAccount,
    /// `oxy_ci_…`
    Ci,
    /// `oxy_sbx_…`
    SandboxAgent,
    /// `oxypublish_<64 hex>`
    LegacyPublish,
}

impl TokenFormat {
    /// True for the four checksummed prefixes — every format that can still
    /// authenticate a request, now that `oxy_<32 hex>` is gone. They carry the
    /// no-fallthrough rule (design §4.1).
    pub fn is_new(self) -> bool {
        matches!(
            self,
            Self::Personal | Self::ServiceAccount | Self::Ci | Self::SandboxAgent
        )
    }

    /// The literal prefix for a new format; `None` for the legacy ones.
    pub fn new_prefix(self) -> Option<&'static str> {
        match self {
            Self::Personal => Some(PAT_PREFIX),
            Self::ServiceAccount => Some(SAT_PREFIX),
            Self::Ci => Some(CI_PREFIX),
            Self::SandboxAgent => Some(SBX_PREFIX),
            Self::LegacyPublish => None,
        }
    }
}

/// The new-format family a value claims by prefix, malformed or not.
///
/// Deliberately a prefix test only: a value that *claims* `oxy_pat_` and fails
/// any later check must still be answered 401 rather than retried as a cookie,
/// so this must not reject a malformed body.
pub fn new_prefix_format(candidate: &str) -> Option<TokenFormat> {
    [
        TokenFormat::Personal,
        TokenFormat::ServiceAccount,
        TokenFormat::Ci,
        TokenFormat::SandboxAgent,
    ]
    .into_iter()
    .find(|f| f.new_prefix().is_some_and(|p| candidate.starts_with(p)))
}

/// The bearer value with an optional (case-insensitive) `Bearer ` scheme
/// stripped, as `BuiltInAuthenticator` has always read it.
pub fn bearer(headers: &HeaderMap) -> Option<String> {
    let raw = headers
        .get(AUTHENTICATION_HEADER_KEY)
        .and_then(|v| v.to_str().ok())?;
    let token = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))
        .unwrap_or(raw)
        .trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// The trimmed, non-empty value of the [`DEFAULT_API_KEY_HEADER`].
pub fn api_key_header(headers: &HeaderMap) -> Option<String> {
    headers
        .get(DEFAULT_API_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// A new-prefix token from `Authorization: Bearer`, else from `X-API-Key`.
pub fn new_prefix_token(headers: &HeaderMap) -> Option<(String, TokenFormat)> {
    [bearer(headers), api_key_header(headers)]
        .into_iter()
        .flatten()
        .find_map(|value| new_prefix_format(&value).map(|format| (value, format)))
}

/// Whether the request presents a sandbox agent token (`oxy_sbx_`), judged by
/// its prefix alone. For a route fence that must decide before authentication
/// runs (the custom-app serve tree); it reads no database and trusts nothing.
pub fn presents_sandbox_agent(headers: &HeaderMap) -> bool {
    matches!(
        new_prefix_token(headers),
        Some((_, TokenFormat::SandboxAgent))
    )
}

/// Whether the request presents a **new-format API token** — `oxy_pat_`,
/// `oxy_sat_`, `oxy_ci_` or `oxy_sbx_` — judged by its prefix alone, exactly
/// where authentication looks for one. False for a session, an anonymous
/// request, a removed legacy key and an `oxypublish_` bearer.
///
/// For a path that authenticates inside its handler and wants to know, before
/// it does and with no database read, whether there will be a token to count
/// the request against. It says nothing about whether the token is valid.
pub fn presents_api_token(headers: &HeaderMap) -> bool {
    new_prefix_token(headers).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    fn with(name: &'static str, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn a_prefix_is_found_in_either_header_and_judged_by_shape_alone() {
        let sbx = with(AUTHENTICATION_HEADER_KEY, "Bearer oxy_sbx_anything");
        assert!(presents_sandbox_agent(&sbx) && presents_api_token(&sbx));
        let pat = with(DEFAULT_API_KEY_HEADER, " oxy_pat_x ");
        assert!(presents_api_token(&pat) && !presents_sandbox_agent(&pat));
        let session = with(AUTHENTICATION_HEADER_KEY, "Bearer eyJhbGciOi");
        assert!(!presents_api_token(&session));
        let publish = with(AUTHENTICATION_HEADER_KEY, "oxypublish_00");
        assert!(!presents_api_token(&publish));
        assert!(!presents_api_token(&HeaderMap::new()));
    }
}
