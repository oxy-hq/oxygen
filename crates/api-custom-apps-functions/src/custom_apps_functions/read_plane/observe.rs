//! Observe mode's verdict: a fresh run compared with what the cache would
//! have answered, by etag. The run always answers; the verdict is a metric,
//! and a mismatch is a log line with identifiers only, never result bytes.
//!
//! What graduates an org from observe to serve is these counts (the design's
//! default: under 0.1% mismatch over seven days, every mismatch explained).

use std::time::Instant;

use tracing::warn;

use super::key::{FnCacheEntry, FnCacheKey};
use oxy_custom_apps_runtime::read_plane::wire::{CacheStatus, MISMATCH_LOG};

/// What observe mode says of a fresh run whose etag is `fresh`, against the
/// etag stored under `key` (`None`: nothing stored, a miss).
pub(super) fn verdict(key: &FnCacheKey, stored: Option<&FnCacheEntry>, fresh: &str) -> CacheStatus {
    let Some(stored) = stored else {
        return CacheStatus::Miss;
    };
    let matched = stored.etag == fresh;
    oxy_telemetry::metrics::record::read_plane_observe(matched);
    if matched {
        return CacheStatus::ObserveMatch;
    }
    warn!(
        project_id = %key.project_id,
        app_id = %key.app_id,
        env = %key.env,
        pin_scope = %key.pin_scope,
        build_id = %key.build_id,
        function = %key.function,
        stored_age_ms = Instant::now().saturating_duration_since(stored.stored_at).as_millis() as u64,
        "{MISMATCH_LOG}"
    );
    CacheStatus::ObserveMismatch
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use bytes::Bytes;
    use oxy_shared::read_plane::ReadSet;
    use uuid::Uuid;

    use super::*;
    use crate::custom_apps_functions::read_plane::body_digest;

    fn key() -> FnCacheKey {
        FnCacheKey {
            project_id: Uuid::nil(),
            app_id: Uuid::nil(),
            env: "production".into(),
            pin_scope: String::new(),
            build_id: Uuid::nil(),
            function: "orders".into(),
            viewer: [0; 32],
            body: body_digest(b"{}"),
        }
    }

    fn stored(etag: &str) -> FnCacheEntry {
        let now = Instant::now();
        FnCacheEntry {
            body: Bytes::new(),
            http_status: 200,
            etag: etag.into(),
            read_set: ReadSet::default(),
            stored_at: now,
            expires_at: now + Duration::from_secs(60),
        }
    }

    #[test]
    fn the_verdict_compares_etags_and_nothing_stored_is_a_miss() {
        assert_eq!(verdict(&key(), None, "\"a\""), CacheStatus::Miss);
        assert_eq!(
            verdict(&key(), Some(&stored("\"a\"")), "\"a\""),
            CacheStatus::ObserveMatch
        );
        assert_eq!(
            verdict(&key(), Some(&stored("\"a\"")), "\"b\""),
            CacheStatus::ObserveMismatch
        );
    }
}
