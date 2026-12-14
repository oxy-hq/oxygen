//! `GET <app-base>/__oxy/survey.js` — the in-app survey widget (`widget.js`).
//!
//! Loaded by the inline runtime only for a build that declares
//! `insights.surveys`. `private, no-cache` with an ETag, for the same reasons
//! as the recorder (`replay::script`).

use std::sync::OnceLock;

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};

const WIDGET_SRC: &str = include_str!("widget.js");

fn etag() -> &'static str {
    static ETAG: OnceLock<String> = OnceLock::new();
    ETAG.get_or_init(|| oxy_surface_core::http_cache::weak_etag(WIDGET_SRC.as_bytes()))
}

pub fn response(request_headers: &HeaderMap) -> Response {
    let etag = etag();
    if oxy_surface_core::http_cache::if_none_match(request_headers, etag) {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::CACHE_CONTROL, "private, no-cache"),
                (header::ETAG, etag),
            ],
        )
            .into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "private, no-cache"),
            (header::ETAG, etag),
        ],
        WIDGET_SRC,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The widget draws with `textContent` only: an app's survey text can
    /// never become markup in the page.
    #[test]
    fn the_widget_never_writes_html() {
        assert!(!WIDGET_SRC.contains("innerHTML"));
        assert!(!WIDGET_SRC.contains("insertAdjacentHTML"));
        assert!(WIDGET_SRC.contains("attachShadow({ mode: \"closed\" })"));
    }

    #[test]
    fn a_page_holding_this_version_gets_a_304() {
        let mut headers = HeaderMap::new();
        assert_eq!(response(&headers).status(), StatusCode::OK);
        headers.insert(header::IF_NONE_MATCH, etag().parse().unwrap());
        assert_eq!(response(&headers).status(), StatusCode::NOT_MODIFIED);
    }
}
