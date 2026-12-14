//! `GET <app-base>/__oxy/replay.js` — the session recorder.
//!
//! The vendored rrweb build (`vendor/`), wrapped so it cannot register with an
//! AMD loader the app might ship, followed by the platform's own recorder
//! (`recorder.js`). One file, so the page makes one request for it, and only a
//! page whose build turned `insights.replay` on makes that request at all: the
//! inline runtime loads it after the page's `load` event, off the critical
//! path.
//!
//! `private, no-cache` with an ETag: the response is behind the app's gate (so
//! no shared cache may keep it), and every page load revalidates for one 304,
//! which means a platform upgrade of the recorder reaches open apps on their
//! next load without a versioned URL to thread through the inline runtime.

use std::sync::OnceLock;

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};

/// The vendored `@rrweb/record` version. The player in the web app must read
/// the same event format: bump `rrweb` in `web-app/package.json` with it.
pub const RRWEB_VERSION: &str = "2.2.2";

const RRWEB_SRC: &str = include_str!("vendor/rrweb-record-2.2.2.umd.min.js");
const RRWEB_LICENSE: &str = include_str!("vendor/LICENSE-rrweb.txt");
const RECORDER_SRC: &str = include_str!("recorder.js");

/// The served file. Built once: the parts are compile-time constants.
pub fn script() -> &'static str {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| {
        format!(
            "/*! @rrweb/record {RRWEB_VERSION} (https://github.com/rrweb-io/rrweb)\n\
             {RRWEB_LICENSE}*/\n\
             (function (define, module, exports) {{\n\
             {RRWEB_SRC}\n\
             }}).call(window);\n\
             {RECORDER_SRC}"
        )
    })
}

fn etag() -> &'static str {
    static ETAG: OnceLock<String> = OnceLock::new();
    ETAG.get_or_init(|| oxy_surface_core::http_cache::weak_etag(script().as_bytes()))
}

/// The response, or a 304 when the page already holds this version.
pub fn response(request_headers: &HeaderMap) -> Response {
    let etag = etag();
    let cache = [
        (header::CACHE_CONTROL, "private, no-cache"),
        (header::ETAG, etag),
    ];
    if oxy_surface_core::http_cache::if_none_match(request_headers, etag) {
        return (StatusCode::NOT_MODIFIED, cache).into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "private, no-cache"),
            (header::ETAG, etag),
        ],
        script(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_license_travels_with_the_code() {
        let src = script();
        assert!(src.starts_with("/*! @rrweb/record 2.2.2"));
        assert!(src.contains("Permission is hereby granted, free of charge"));
        assert!(
            !RRWEB_LICENSE.contains("*/"),
            "the license must not close its comment"
        );
    }

    #[test]
    fn the_vendored_build_cannot_reach_an_amd_loader_and_the_recorder_follows_it() {
        let src = script();
        let wrapper = src.find("(function (define, module, exports) {").unwrap();
        let rrweb = src.find("rrwebRecord").unwrap();
        let recorder = src.find("window.__OXY_REPLAY__").unwrap();
        assert!(wrapper < rrweb && rrweb < recorder);
        assert!(
            !src.contains("sourceMappingURL=record.umd"),
            "the map is not served"
        );
    }

    #[test]
    fn a_page_holding_this_version_gets_a_304() {
        let mut headers = HeaderMap::new();
        assert_eq!(response(&headers).status(), StatusCode::OK);
        headers.insert(header::IF_NONE_MATCH, etag().parse().unwrap());
        assert_eq!(response(&headers).status(), StatusCode::NOT_MODIFIED);
    }

    /// The recorder masks every input and never captures a request body,
    /// header or query string. A change that loosened either should have to
    /// change this test too.
    #[test]
    fn the_recorder_masks_inputs_and_drops_query_strings() {
        assert!(RECORDER_SRC.contains("maskAllInputs: true"));
        assert!(RECORDER_SRC.contains("recordCanvas: false"));
        assert!(RECORDER_SRC.contains("var path = u.pathname"));
        assert!(!RECORDER_SRC.contains("u.search"));
    }
}
