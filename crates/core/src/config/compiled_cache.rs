//! Process-wide cache of the deserialised compiled `config.yml`, by revision.
//!
//! Every workspace-scoped request builds a `ConfigManager`, and for a compiled
//! origin that was a Postgres read of the `workspace_compiled_configs` row plus
//! a `serde_json::from_value::<Config>` — the same immutable revision, re-read
//! and re-parsed each time.
//!
//! **Why it needs no invalidation.** A revision's config row is written exactly
//! once, by `oxy_compile::writer::write_compiled_rows`, as a plain `INSERT` in
//! the same transaction that flips the revision to its final status, under a
//! `revision_id` minted fresh (`Uuid::new_v4()`) for every compile. A recompile
//! of the same commit gets a new id; nothing updates or upserts an existing
//! row. A revision is only ever deleted (never changed) by the retention sweep,
//! and only once nothing serves it, after which no request asks for its id.
//!
//! **Only successes are stored.** The caller inserts after a successful read
//! *and* a successful deserialise. `Ok(None)` (a revision mid-compile may get
//! its row later), a database error and a deserialise failure are never cached,
//! so they keep falling through to the working copy exactly as before.
//!
//! **Relation to `oxy_compile::servability`'s `config_validity_cache`.** That
//! cache holds a *verdict* and warns against a second copy that could disagree
//! with it. This one holds the parsed value, and only after the same row has
//! read and parsed successfully, so it cannot report a config usable that the
//! database does not hold. It never answers "is this servable".
//!
//! **No per-request state.** The stored `Config` is the bare compiled value.
//! `workspace_path` is `#[serde(skip)]` and is stamped per request after load,
//! so [`get`] hands out a clone of the `Arc`'s contents, never the shared value.

use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, OnceLock};

use lru::LruCache;
use oxy_config::model::Config;
use uuid::Uuid;

/// Revisions held at once. A deployment serves a handful of current revisions
/// plus staging pins; 256 is far above that and a `Config` is small.
const CAPACITY: usize = 256;

struct RevisionConfigs(Mutex<LruCache<Uuid, Arc<Config>>>);

impl RevisionConfigs {
    fn new(capacity: usize) -> Self {
        let cap = NonZeroUsize::new(capacity).unwrap_or(NonZeroUsize::MIN);
        Self(Mutex::new(LruCache::new(cap)))
    }

    // The lock is held only for the map operation, never across an await.
    // A poisoned lock only means another thread panicked mid-operation on a
    // cache; recover the guard rather than propagate the panic to a request.
    fn get(&self, revision_id: Uuid) -> Option<Config> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(&revision_id).map(|c| Config::clone(c))
    }

    fn put(&self, revision_id: Uuid, config: &Config) {
        let value = Arc::new(config.clone());
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.put(revision_id, value);
    }
}

fn cache() -> &'static RevisionConfigs {
    static CACHE: OnceLock<RevisionConfigs> = OnceLock::new();
    CACHE.get_or_init(|| RevisionConfigs::new(CAPACITY))
}

/// The cached config for `revision_id`, as a copy the caller may mutate.
pub(super) fn get(revision_id: Uuid) -> Option<Config> {
    cache().get(revision_id)
}

/// Remember a config that was read and deserialised successfully.
pub(super) fn put(revision_id: Uuid, config: &Config) {
    cache().put(revision_id, config);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(timezone: &str) -> Config {
        serde_json::from_value(serde_json::json!({
            "defaults": null,
            "builder_agent": null,
            "timezone": timezone,
        }))
        .expect("minimal config parses")
    }

    #[test]
    fn a_stored_config_is_returned_for_its_revision() {
        let cache = RevisionConfigs::new(4);
        let rev = Uuid::new_v4();
        assert!(cache.get(rev).is_none());
        cache.put(rev, &config("UTC"));
        assert_eq!(cache.get(rev).unwrap().timezone.as_deref(), Some("UTC"));
        assert!(cache.get(Uuid::new_v4()).is_none());
    }

    #[test]
    fn the_least_recently_used_revision_is_evicted_at_capacity() {
        let cache = RevisionConfigs::new(2);
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        cache.put(a, &config("A"));
        cache.put(b, &config("B"));
        assert!(cache.get(a).is_some()); // touch a, so b is now the oldest
        cache.put(c, &config("C"));
        assert!(cache.get(b).is_none());
        assert!(cache.get(a).is_some());
        assert!(cache.get(c).is_some());
    }

    #[test]
    fn mutating_a_returned_copy_does_not_change_the_cached_value() {
        let cache = RevisionConfigs::new(2);
        let rev = Uuid::new_v4();
        cache.put(rev, &config("UTC"));

        let mut mine = cache.get(rev).unwrap();
        mine.timezone = Some("Asia/Tokyo".to_string());
        mine.workspace_path = "/per/request/path".into();

        let again = cache.get(rev).unwrap();
        assert_eq!(again.timezone.as_deref(), Some("UTC"));
        assert!(again.workspace_path.as_os_str().is_empty());
    }

    #[test]
    fn a_source_config_mutated_after_put_does_not_change_the_cached_value() {
        let cache = RevisionConfigs::new(2);
        let rev = Uuid::new_v4();
        let mut source = config("UTC");
        cache.put(rev, &source);
        source.timezone = Some("Asia/Tokyo".to_string());
        assert_eq!(cache.get(rev).unwrap().timezone.as_deref(), Some("UTC"));
    }
}
