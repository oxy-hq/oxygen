//! Which app environment a request addresses, read from its headers, and the
//! two refusals that follow (`internal-docs/2026-09-10-custom-app-environments-design.md`
//! §3.2), as data. The order the environment is resolved in, and why each
//! refusal exists, are on `oxy_host_dispatch::custom_app_env_request`, which
//! re-exports these and maps the refusals to HTTP
//! (`env_request_error_response`, `origin_refused_response`).

use http::{HeaderMap, header};

use super::app_host::parse_app_host;
use crate::custom_app_environment::AppEnvironment;

pub use crate::custom_app_environment::ENV_HEADER;

/// The session cookie every app host shares.
const SESSION_COOKIE: &str = "oxy_session";

/// How a request is authenticated, as far as the headers say. Decides whether
/// the environment header can be honoured and whether the origin check applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Credential {
    /// An `Authorization` header or an `X-API-Key`: attached on purpose by the
    /// caller, so no page can make a browser send it cross-site.
    Explicit,
    /// Only the session cookie, which the browser attaches on its own.
    Ambient,
    /// Nothing: the request authenticates as nobody (or as the zero-config
    /// guest).
    None,
}

/// Which credential the request carries. Mirrors the authenticator's order: a
/// non-empty `Authorization` header is tried before the cookie, and an API key
/// is its fallback.
pub fn credential_of(headers: &HeaderMap) -> Credential {
    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.trim().is_empty());
    if authorization || headers.contains_key("x-api-key") {
        return Credential::Explicit;
    }
    let has_session = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .any(|pair| {
            pair.trim()
                .split_once('=')
                .is_some_and(|(name, value)| name == SESSION_COOKIE && !value.is_empty())
        });
    if has_session {
        Credential::Ambient
    } else {
        Credential::None
    }
}

/// Why an `X-Oxy-App-Env` header was not honoured. Every variant is a 400.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvRequestError {
    /// The header rode a request authenticated only by the session cookie.
    /// Honouring it would let any page pick another environment for the
    /// viewer; ignoring it would silently run production.
    AmbientCredential,
    /// The header names no environment (`Production` is not `production`).
    UnknownEnvironment(String),
    /// The header and the host name different environments.
    ConflictsWithHost { host: String, header: String },
}

impl EnvRequestError {
    pub fn message(&self) -> String {
        match self {
            Self::AmbientCredential => format!(
                "{ENV_HEADER} is honoured only on a request authenticated by a bearer token or an \
                 API key; strip the session cookie from a request you tag"
            ),
            Self::UnknownEnvironment(name) => {
                format!("{ENV_HEADER} names no app environment: {name:?}")
            }
            Self::ConflictsWithHost { host, header } => format!(
                "{ENV_HEADER} names {header} but the host addresses {host}; send one or the other"
            ),
        }
    }
}

/// The environment the request's host names, when it is an app host. The host
/// is the one the origin allowlist reads (`X-Forwarded-Host`, else `Host`): a
/// function call a replica relays to the Factory arrives with the in-cluster
/// Service as its `Host`, and reading that alone made every relayed staging
/// call production. A caller that sets the header itself gains nothing: the
/// origin check runs against whichever environment it names.
fn host_environment(headers: &HeaderMap) -> Option<AppEnvironment> {
    parse_app_host(crate::origin::request_host(headers)).map(|h| h.environment)
}

/// The environment this request addresses. See the module docs for the order.
pub fn request_environment(headers: &HeaderMap) -> Result<AppEnvironment, EnvRequestError> {
    let from_host = host_environment(headers);
    let Some(raw) = headers.get(ENV_HEADER) else {
        return Ok(from_host.unwrap_or(AppEnvironment::Production));
    };
    let name = raw.to_str().unwrap_or("").trim().to_string();
    if credential_of(headers) != Credential::Explicit {
        return Err(EnvRequestError::AmbientCredential);
    }
    let named =
        AppEnvironment::parse(&name).ok_or(EnvRequestError::UnknownEnvironment(name.clone()))?;
    match from_host {
        Some(host) if host != named => Err(EnvRequestError::ConflictsWithHost {
            host: host.name(),
            header: name,
        }),
        _ => Ok(named),
    }
}

/// The environment of the page that sent this request: the `Origin`, or the
/// `Referer`'s origin when there is none. `None` when neither is present (a
/// non-browser client). An origin that is not an app host is production — the
/// admin host, an org subdomain, and every other site.
pub fn origin_environment(headers: &HeaderMap) -> Option<AppEnvironment> {
    let origin = headers
        .get(header::ORIGIN)
        .or_else(|| headers.get(header::REFERER))
        .and_then(|v| v.to_str().ok())?;
    let host = origin
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or(""))
        .unwrap_or("");
    Some(
        parse_app_host(host)
            .map(|h| h.environment)
            .unwrap_or(AppEnvironment::Production),
    )
}

/// A cookie-authenticated request sent from a page in another environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginRefused {
    pub origin: AppEnvironment,
    pub target: AppEnvironment,
}

impl OriginRefused {
    /// The refusal's message, as the 403 says it.
    pub fn message(&self) -> String {
        format!(
            "a page in the {} environment cannot write to {} with the session cookie",
            self.origin, self.target
        )
    }
}

/// The origin check (§3.2): a request authenticated by the session cookie must
/// come from a page in the environment it targets. A request with an explicit
/// credential, or with no `Origin` / `Referer` at all, passes.
pub fn check_origin(headers: &HeaderMap, target: &AppEnvironment) -> Result<(), OriginRefused> {
    if credential_of(headers) != Credential::Ambient {
        return Ok(());
    }
    match origin_environment(headers) {
        Some(origin) if origin != *target => Err(OriginRefused {
            origin,
            target: target.clone(),
        }),
        _ => Ok(()),
    }
}
