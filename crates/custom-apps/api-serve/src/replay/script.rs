//! `GET <app-base>/__oxy/replay.js` — the session recorder.
//!
//! The vendored rrweb build (`vendor/`), wrapped so it cannot register with an
//! AMD loader the app might ship, followed by the platform's own recorder: its
//! parts (`recorder/*.js`, [`RECORDER_PARTS`], one factory function each) and
//! its start (`recorder.js`), all inside one function scope, so no part's name
//! reaches `window`. One file, so the page makes one request for it, and only a
//! page whose build turned `insights.replay` on makes that request at all: the
//! inline runtime loads it after the page's `load` event, off the critical
//! path.
//!
//! `web-app/tests/recorder/harness.ts` assembles the same file from this one
//! (it reads [`RECORDER_PARTS`], [`SCOPE_OPEN`] and [`SCOPE_CLOSE`] here) to run
//! the recorder in a real browser.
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

/// The recorder's parts, in the order they are served. Each file is one
/// top-level `function oxyReplayX(ctx) {...}` that `recorder.js`, served after
/// them, calls; a part reaches another only through that `ctx`.
const RECORDER_PARTS: [(&str, &str); 7] = [
    ("privacy.js", include_str!("recorder/privacy.js")),
    ("transport.js", include_str!("recorder/transport.js")),
    ("scroll.js", include_str!("recorder/scroll.js")),
    ("clicks.js", include_str!("recorder/clicks.js")),
    ("marks.js", include_str!("recorder/marks.js")),
    ("visibility.js", include_str!("recorder/visibility.js")),
    ("network.js", include_str!("recorder/network.js")),
];

/// Opens the one scope the parts and the recorder share.
const SCOPE_OPEN: &str = "(function () {\n\"use strict\";\n";
/// Closes it, and runs it.
const SCOPE_CLOSE: &str = "})();\n";

/// The served file. Built once: the parts are compile-time constants.
pub fn script() -> &'static str {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| {
        let mut out = format!(
            "/*! @rrweb/record {RRWEB_VERSION} (https://github.com/rrweb-io/rrweb)\n\
             {RRWEB_LICENSE}*/\n\
             (function (define, module, exports) {{\n\
             {RRWEB_SRC}\n\
             }}).call(window);\n"
        );
        out.push_str(SCOPE_OPEN);
        for (_, part) in RECORDER_PARTS {
            out.push_str(part);
        }
        out.push_str(RECORDER_SRC);
        out.push_str(SCOPE_CLOSE);
        out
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
    /// change this test too. (What really reaches the server is proven in a
    /// browser: `web-app/tests/recorder/`.)
    #[test]
    fn the_recorder_masks_inputs_and_drops_query_strings() {
        let src = script();
        // Every input by tag (rrweb's `maskAllInputs` leaves some types out),
        // and every contenteditable as text.
        let privacy = part("privacy.js");
        assert!(privacy.contains("input: true, textarea: true, select: true"));
        assert!(privacy.contains(r#"[contenteditable]:not([contenteditable="false"])"#));
        assert!(!privacy.contains("maskAllInputs"));
        assert!(RECORDER_SRC.contains("options.recordCanvas = false"));
        assert!(part("network.js").contains("ctx.privacy.cut(u.pathname, 200)"));
        assert!(!src.contains("u.search"));
    }

    fn part(name: &str) -> &'static str {
        RECORDER_PARTS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, src)| *src)
            .unwrap_or_else(|| panic!("no recorder part {name}"))
    }

    /// Every file in `recorder/` is served, once, in `RECORDER_PARTS` order,
    /// inside the one scope and before the start that calls it. A part left
    /// out of the list would be a `ReferenceError` in every app's page, which
    /// the recorder's silence would hide.
    #[test]
    fn every_part_is_served_once_in_order_inside_the_scope() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/replay/recorder");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".js"))
            .collect();
        on_disk.sort();
        let mut listed: Vec<String> = RECORDER_PARTS.iter().map(|(n, _)| n.to_string()).collect();
        listed.sort();
        assert_eq!(on_disk, listed, "every recorder/*.js is in RECORDER_PARTS");

        let src = script();
        let open = src.find(SCOPE_OPEN).expect("the scope opens");
        let mut at = open;
        for (name, part) in RECORDER_PARTS {
            assert_eq!(src.matches(part).count(), 1, "{name} is served once");
            let found = src.find(part).unwrap();
            assert!(found > at, "{name} is served in RECORDER_PARTS order");
            at = found;
            let factory = format!("function oxyReplay{}(ctx) {{", factory_name(name));
            assert!(part.contains(&factory), "{name} declares `{factory}`");
            assert!(RECORDER_SRC.contains(&format!("oxyReplay{}(ctx)", factory_name(name))));
        }
        let start = src.find(RECORDER_SRC).unwrap();
        assert!(start > at, "the start follows every part");
        assert!(src.ends_with(&format!("{RECORDER_SRC}{SCOPE_CLOSE}")));
    }

    /// `privacy.js` -> `Privacy`.
    fn factory_name(file: &str) -> String {
        let stem = file.trim_end_matches(".js");
        let mut chars = stem.chars();
        let first = chars.next().unwrap().to_ascii_uppercase();
        std::iter::once(first).chain(chars).collect()
    }
}
