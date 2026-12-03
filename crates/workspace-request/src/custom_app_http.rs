//! The custom-app endpoints' plain HTTP helpers (domain S3-3d): the
//! `{ message, code? }` error envelope, the `?refresh` cache-bypass flag and
//! the `"v": 1` body versioning, as the workspace runtime's
//! `semantic_boundary` and `custom_apps_gates` define them, for the surfaces
//! that no longer name the runtime. Pure: axum and serde only.
//!
//! Both copies exist until the runtime is re-tiered (S3-7) and may name this
//! crate, or the custom-app crates repoint here (CA).

use std::borrow::Cow;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct ApiErr {
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
}

/// `{ message }` JSON error — same envelope the other customer-app
/// endpoints use, so the SDK renders errors uniformly.
pub fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (
        status,
        Json(ApiErr {
            message: msg.into(),
            code: None,
        }),
    )
        .into_response()
}

/// `{ message, code }` JSON error — `code` lets the SDK pattern-match.
pub fn err_with_code(status: StatusCode, msg: impl Into<String>, code: &'static str) -> Response {
    (
        status,
        Json(ApiErr {
            message: msg.into(),
            code: Some(code),
        }),
    )
        .into_response()
}

/// Parse the `?refresh` flag from the raw query string (present, or
/// `refresh=…`) — the cache-bypass convention shared with `semantic_query.rs`.
pub fn wants_refresh(query: Option<&str>) -> bool {
    query
        .map(|q| {
            q.split('&')
                .any(|kv| kv == "refresh" || kv.starts_with("refresh="))
        })
        .unwrap_or(false)
}

/// Parse a custom-app endpoint's JSON body, enforcing the
/// `"v": 1` versioning convention.
///
/// Versioning policy:
///   - If `v` is absent in the body, the request is treated as
///     v1 (backwards-compat for the existing `/query` SDK which
///     pre-dates the versioning convention).
///   - If `v` is present and non-`1`, the request is rejected with
///     400 + `code: "unsupported_version"`.
///
/// New SDK hooks always send `v: 1` explicitly so a future v2 client
/// hitting an old v1 server gets a clear error instead of silently
/// downgrading.
pub fn parse_versioned_body<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, Response> {
    // Peek at `v` before deserializing the typed payload. We can't
    // declare `v` on every request struct because the existing
    // `QueryRequest` uses `deny_unknown_fields` and we don't want to
    // require it on shipped SDK clients.
    if let Ok(envelope) = serde_json::from_slice::<VersionEnvelope>(body)
        && let Some(v) = envelope.v
        && v != 1
    {
        return Err(err_with_code(
            StatusCode::BAD_REQUEST,
            format!("unsupported body version: {v} (only 1 is supported)"),
            "unsupported_version",
        ));
    }

    // Strip the `v` field before passing to the typed deserializer —
    // request types that use `deny_unknown_fields` would otherwise
    // reject it. Only do the strip when the field is present, so we
    // avoid an unconditional re-serialize for the common case.
    let payload_slice = strip_version_field(body);
    let parsed = match payload_slice {
        Cow::Borrowed(b) => serde_json::from_slice(b),
        Cow::Owned(bytes) => serde_json::from_slice(&bytes),
    };
    parsed.map_err(|e| {
        err(
            StatusCode::BAD_REQUEST,
            format!("invalid request body: {e}"),
        )
    })
}

#[derive(Deserialize)]
struct VersionEnvelope {
    #[serde(default)]
    v: Option<u32>,
}

/// If the body has a top-level `"v"` field, produce a copy of the
/// body with that field removed. Otherwise return the input slice
/// unchanged (zero-copy on the common path).
fn strip_version_field(body: &[u8]) -> Cow<'_, [u8]> {
    // Cheap reject: if there's no `"v"` substring at all, skip the
    // full JSON re-parse. False positives are fine (will fall
    // through to the parse-and-rewrite path); false negatives are
    // not possible (any v field MUST contain the literal `"v"`).
    if !body.windows(3).any(|w| w == b"\"v\"") {
        return Cow::Borrowed(body);
    }
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Cow::Borrowed(body);
    };
    if let Some(obj) = value.as_object_mut()
        && obj.remove("v").is_some()
    {
        return Cow::Owned(serde_json::to_vec(&value).unwrap_or_else(|_| body.to_vec()));
    }
    Cow::Borrowed(body)
}

#[cfg(test)]
mod tests {
    use super::{parse_versioned_body, wants_refresh};

    #[test]
    fn refresh_is_the_bare_flag_or_a_value_never_a_substring() {
        assert!(!wants_refresh(None));
        assert!(!wants_refresh(Some("root=orders.net_revenue&limit=50")));
        assert!(wants_refresh(Some("limit=50&refresh")));
        assert!(wants_refresh(Some("root=x&refresh=true")));
        assert!(!wants_refresh(Some("auto_refresh=1")));
        assert!(!wants_refresh(Some("refreshed=1")));
    }

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        a: u32,
    }

    #[test]
    fn a_v1_body_parses_with_or_without_its_version() {
        assert_eq!(parse_versioned_body::<Body>(br#"{"a":1}"#).unwrap().a, 1);
        assert_eq!(
            parse_versioned_body::<Body>(br#"{"v":1,"a":2}"#).unwrap().a,
            2
        );
    }

    #[test]
    fn another_version_and_a_bad_body_are_400s() {
        let refused = |body: &[u8]| parse_versioned_body::<Body>(body).err().unwrap().status();
        assert_eq!(
            refused(br#"{"v":2,"a":1}"#),
            axum::http::StatusCode::BAD_REQUEST
        );
        assert_eq!(refused(br#"{"b":1}"#), axum::http::StatusCode::BAD_REQUEST);
    }
}
