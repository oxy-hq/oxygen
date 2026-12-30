//! The response headers `ctx.fetch` hands a function, as a plain object.
//!
//! Names are lowercase (as `http` stores them). A header sent more than once
//! (`link`, `vary`) is one entry, its values joined with `", "` in the order
//! received, which is how RFC 9110 §5.3 says repeated field lines combine.
//!
//! Left out:
//! - `set-cookie` (and the obsolete `set-cookie2`): a function has no cookie
//!   jar, a cookie is a credential the upstream meant for a browser, and its
//!   values cannot be comma-joined without becoming ambiguous.
//! - Hop-by-hop headers (RFC 9110 §7.6.1) and any header the response's own
//!   `Connection` names: they describe the connection the host made, not the
//!   resource.
//! - Proxy headers (`via`, `proxy-*`, `x-envoy-*`): they describe the path the
//!   request took out of the platform.
//! - A value whose bytes are not UTF-8: the isolate gets strings. UTF-8 beyond
//!   ASCII (`filename="café.pdf"`) is kept; `HeaderValue::to_str` would drop it.
//!
//! Capped at [`FETCH_HEADER_MAX_BYTES`] of names plus values, SEPARATE from the
//! body's `maxResponseBytes`, so a body that fit its cap before still fits.
//! hyper already bounds what it will parse; this bounds what crosses into the
//! isolate. A header that would pass the cap is left out whole (never cut
//! mid-value, which would make a `link` lie), and later smaller ones may still
//! fit. Leaving headers out never fails the call: the body is the answer.

use reqwest::header::{CONNECTION, HeaderMap};
use serde_json::{Map, Value};

/// Total bytes of header names and values one `ctx.fetch` returns.
pub(super) const FETCH_HEADER_MAX_BYTES: usize = 16 * 1024;

/// RFC 9110 §7.6.1's hop-by-hop set, plus the non-standard ones still seen.
const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

fn always_dropped(name: &str) -> bool {
    HOP_BY_HOP.contains(&name)
        || name == "set-cookie"
        || name == "set-cookie2"
        || name == "via"
        || name.starts_with("proxy-")
        || name.starts_with("x-envoy-")
}

/// The header names the response's `Connection` header lists, lowercased.
fn connection_named(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(text)
        .flat_map(|v| v.split(','))
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect()
}

/// A header value as UTF-8 text, or `None` when its bytes are not UTF-8.
fn text(value: &reqwest::header::HeaderValue) -> Option<&str> {
    std::str::from_utf8(value.as_bytes()).ok()
}

/// One header's values joined, or `None` when none is text.
fn joined(headers: &HeaderMap, name: &reqwest::header::HeaderName) -> Option<String> {
    let values: Vec<&str> = headers.get_all(name).iter().filter_map(text).collect();
    (!values.is_empty()).then(|| values.join(", "))
}

/// The response headers a function sees (module docs).
pub(super) fn response_headers(headers: &HeaderMap) -> Value {
    let named = connection_named(headers);
    let mut out = Map::new();
    let mut used = 0usize;
    for name in headers.keys() {
        let key = name.as_str();
        if always_dropped(key) || named.iter().any(|n| n == key) {
            continue;
        }
        let Some(value) = joined(headers, name) else {
            continue;
        };
        let cost = key.len() + value.len();
        if used + cost > FETCH_HEADER_MAX_BYTES {
            continue;
        }
        used += cost;
        out.insert(key.to_string(), Value::String(value));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderName, HeaderValue};

    fn map(pairs: &[(&str, &[u8])]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(
                HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_bytes(v).unwrap(),
            );
        }
        h
    }

    #[test]
    fn names_are_lowercase_and_repeats_are_comma_joined() {
        let h = map(&[
            ("Content-Type", b"application/json"),
            ("Link", b"<https://api.github.com/x?page=2>; rel=\"next\""),
            ("link", b"<https://api.github.com/x?page=9>; rel=\"last\""),
        ]);
        let out = response_headers(&h);
        assert_eq!(out["content-type"], "application/json");
        assert_eq!(
            out["link"],
            "<https://api.github.com/x?page=2>; rel=\"next\", <https://api.github.com/x?page=9>; rel=\"last\""
        );
    }

    #[test]
    fn cookies_hop_by_hop_and_proxy_headers_are_left_out() {
        let h = map(&[
            ("set-cookie", b"session=secret"),
            ("set-cookie", b"other=secret"),
            ("connection", b"keep-alive, x-hop"),
            ("x-hop", b"1"),
            ("keep-alive", b"timeout=5"),
            ("transfer-encoding", b"chunked"),
            ("proxy-authenticate", b"Basic"),
            ("via", b"1.1 egress"),
            ("x-envoy-upstream-service-time", b"3"),
            ("retry-after", b"7"),
        ]);
        let out = response_headers(&h);
        let obj = out.as_object().unwrap();
        assert_eq!(obj.len(), 1, "{obj:?}");
        assert_eq!(out["retry-after"], "7");
    }

    #[test]
    fn a_value_that_is_not_utf8_is_left_out_and_utf8_beyond_ascii_is_kept() {
        let h = map(&[
            ("x-bin", b"caf\xe9"),
            ("etag", b"\"abc\""),
            (
                "content-disposition",
                "attachment; filename=\"café.pdf\"".as_bytes(),
            ),
        ]);
        let out = response_headers(&h);
        assert!(out.get("x-bin").is_none());
        assert_eq!(out["etag"], "\"abc\"");
        assert_eq!(
            out["content-disposition"],
            "attachment; filename=\"café.pdf\""
        );
    }

    #[test]
    fn the_cap_leaves_whole_headers_out_and_never_fails() {
        let big = vec![b'a'; FETCH_HEADER_MAX_BYTES];
        let h = map(&[("x-big", &big), ("etag", b"\"abc\"")]);
        let out = response_headers(&h);
        assert!(out.get("x-big").is_none());
        assert_eq!(out["etag"], "\"abc\"");

        // Many repeats of one header are measured joined, so they cannot sneak past.
        let mut h = HeaderMap::new();
        for _ in 0..2000 {
            h.append(
                "link",
                HeaderValue::from_static("<https://x/?page=2>; rel=\"next\""),
            );
        }
        let out = response_headers(&h);
        assert!(out.get("link").is_none());
        let total: usize = out
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| k.len() + v.as_str().unwrap().len())
            .sum();
        assert!(total <= FETCH_HEADER_MAX_BYTES);
    }
}
