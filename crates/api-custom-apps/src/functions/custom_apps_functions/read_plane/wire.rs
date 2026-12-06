//! What the read plane says on the wire: request and response headers, the
//! `x-oxy-fn-cache` values, and the `__oxy/fn-events` stream
//! (`internal-docs/custom-app-function-read-plane.md`, "Frozen contracts").
//!
//! Mirrored by `sdk/typescript/src/custom-app/read-plane-wire.ts`, which the
//! browser reads; a test below holds the two to the same strings.

use oxy_shared::read_plane::Uncacheable;
use serde::{Deserialize, Serialize};

/// Request header asking for a query-mode call: `x-oxy-fn-mode: query`.
pub const MODE_HEADER: &str = "x-oxy-fn-mode";
/// The one value [`MODE_HEADER`] takes.
pub const MODE_QUERY: &str = "query";
/// Query parameter that skips the lookup and runs; the result is still stored.
pub const REFRESH_PARAM: &str = "refresh";
/// The `error` of the `409` a query-mode call to a function that is not
/// `readOnly` answers.
pub const NOT_READ_ONLY_ERROR: &str = "FunctionNotReadOnly";

/// Response header saying what the lookup did ([`CacheStatus`]).
pub const CACHE_HEADER: &str = "x-oxy-fn-cache";
/// Response header listing the dependency tags of the result, comma-separated,
/// or [`ALL_DEPS`] past [`MAX_DEP_TAGS`].
pub const DEPS_HEADER: &str = "x-oxy-fn-deps";
/// Response header on a writing call: the tags its writes invalidated, or
/// [`ALL_DEPS`].
pub const INVALIDATED_HEADER: &str = "x-oxy-fn-invalidated";
/// Response header: the seconds the result may be reused for.
pub const MAX_AGE_HEADER: &str = "x-oxy-fn-max-age";
/// Every dependency: the whole project.
pub const ALL_DEPS: &str = "*";
/// The most tags [`DEPS_HEADER`] and [`INVALIDATED_HEADER`] list.
pub const MAX_DEP_TAGS: usize = 32;
/// `cache-control` of a query-mode answer: the browser's own HTTP cache never
/// keeps it; the SDK's in-memory one decides.
pub const CACHE_CONTROL: &str = "private, no-store";
/// Characters of the `etag` value between its quotes: base64url of the
/// SHA-256 of status and body, cut.
pub const ETAG_CHARS: usize = 22;

/// The invalidation stream, under an app's root: `GET …/__oxy/fn-events`.
pub const EVENTS_PATH: &str = "__oxy/fn-events";
/// First event on a stream: the browser is now told of every invalidation.
pub const EVENT_OPEN: &str = "open";
/// Some results are stale ([`InvalidateEvent`]).
pub const EVENT_INVALIDATE: &str = "invalidate";
/// The server may have missed invalidations: every result is stale.
pub const EVENT_RESET: &str = "reset";

/// The log line a mismatch in observe mode writes: identifiers only, never
/// result bytes.
pub const MISMATCH_LOG: &str = "fn_read_plane_mismatch";

/// What a lookup did, as `x-oxy-fn-cache` and the `result` label of
/// `oxy.custom_app.read_plane.lookups` say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheStatus {
    /// Answered from the cache.
    Hit,
    /// Not in the cache: ran, and stored.
    Miss,
    /// The caller's `if-none-match` still holds: `304`.
    Revalidated,
    /// Not looked up (`?refresh`, a staging pin, a mode that never caches).
    Bypass,
    /// Observe mode: ran, and the stored result was the same.
    ObserveMatch,
    /// Observe mode: ran, and the stored result differed.
    ObserveMismatch,
    /// Ran, and the result may not be stored, for this reason.
    Uncacheable(Uncacheable),
    /// The org's mode is off.
    Off,
}

impl CacheStatus {
    /// The status without its reason: the metric label.
    pub const fn code(self) -> &'static str {
        match self {
            CacheStatus::Hit => "hit",
            CacheStatus::Miss => "miss",
            CacheStatus::Revalidated => "revalidated",
            CacheStatus::Bypass => "bypass",
            CacheStatus::ObserveMatch => "observe-match",
            CacheStatus::ObserveMismatch => "observe-mismatch",
            CacheStatus::Uncacheable(_) => "uncacheable",
            CacheStatus::Off => "off",
        }
    }

    /// The `x-oxy-fn-cache` value: [`Self::code`], with `;reason=<code>` for
    /// an uncacheable result.
    pub fn header_value(self) -> String {
        match self {
            CacheStatus::Uncacheable(reason) => format!("uncacheable;reason={}", reason.code()),
            other => other.code().to_string(),
        }
    }
}

/// The data of an [`EVENT_INVALIDATE`] event: the tags whose results are
/// stale, or `all` for every result of the app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidateEvent {
    pub tags: Vec<String>,
    pub all: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIRE_TS: &str =
        include_str!("../../../../../../sdk/typescript/src/custom-app/read-plane-wire.ts");

    /// Every string the server sends or reads is the one the browser's copy
    /// names, quoted as a TypeScript literal.
    #[test]
    fn the_sdk_names_the_same_strings() {
        let mut strings = vec![
            MODE_HEADER,
            MODE_QUERY,
            REFRESH_PARAM,
            NOT_READ_ONLY_ERROR,
            CACHE_HEADER,
            DEPS_HEADER,
            INVALIDATED_HEADER,
            MAX_AGE_HEADER,
            ALL_DEPS,
            CACHE_CONTROL,
            EVENTS_PATH,
            EVENT_OPEN,
            EVENT_INVALIDATE,
            EVENT_RESET,
        ];
        let statuses = [
            CacheStatus::Hit,
            CacheStatus::Miss,
            CacheStatus::Revalidated,
            CacheStatus::Bypass,
            CacheStatus::ObserveMatch,
            CacheStatus::ObserveMismatch,
            CacheStatus::Uncacheable(Uncacheable::Random),
            CacheStatus::Off,
        ];
        strings.extend(statuses.iter().map(|s| s.code()));
        strings.extend(Uncacheable::ALL.iter().map(|r| r.code()));
        for s in strings {
            assert!(
                WIRE_TS.contains(&format!("\"{s}\"")),
                "read-plane-wire.ts does not name {s:?}"
            );
        }
        for n in [MAX_DEP_TAGS, ETAG_CHARS] {
            assert!(
                WIRE_TS.contains(&format!("= {n};")),
                "read-plane-wire.ts does not name {n}"
            );
        }
    }

    #[test]
    fn an_uncacheable_status_carries_its_reason() {
        assert_eq!(CacheStatus::Hit.header_value(), "hit");
        assert_eq!(
            CacheStatus::Uncacheable(Uncacheable::TooLarge).header_value(),
            "uncacheable;reason=too_large"
        );
    }

    #[test]
    fn an_invalidate_event_reads_as_documented() {
        let event = InvalidateEvent {
            tags: vec!["0123456789abcdef".into()],
            all: false,
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            serde_json::json!({ "tags": ["0123456789abcdef"], "all": false })
        );
    }
}
