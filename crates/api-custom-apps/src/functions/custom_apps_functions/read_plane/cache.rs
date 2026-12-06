//! The stored results: a least-recently-used map bounded by bytes, in memory
//! only, and the rule for which of them a write drops
//! (`internal-docs/custom-app-function-read-plane.md`, rules 12 and 15).
//!
//! Plain data, no clock and no globals: [`super::local`] holds the one the
//! process uses and hands it `now`, so every rule here is tested without
//! waiting.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use lru::LruCache;
use oxy_shared::read_plane::{INVALIDATION_VERSION, Invalidation, Plane, ReadSet, Scope};
use uuid::Uuid;

use super::key::{FnCacheEntry, FnCacheKey};

/// The largest body stored: a result this size or larger is answered and not
/// kept (`Uncacheable::TooLarge`).
pub const MAX_BODY_BYTES: usize = 1 << 20;

/// What the process keeps across every app: 64 MiB of bodies and their keys.
pub(super) const MAX_BYTES: usize = 64 << 20;

/// Bytes charged per entry beside its body, key and read set: the map's
/// nodes, the `Arc`, the instants. An estimate, so an empty body still costs.
const ENTRY_OVERHEAD: usize = 256;

/// One stored result. An observe-mode store keeps the etag and the read set
/// and drops the body (`body_kept: false`): it can be compared with a fresh
/// run and never answers one.
#[derive(Clone, Debug)]
pub(super) struct Slot {
    pub(super) entry: Arc<FnCacheEntry>,
    pub(super) body_kept: bool,
    size: usize,
}

impl Slot {
    pub(super) fn new(key: &FnCacheKey, entry: FnCacheEntry, body_kept: bool) -> Self {
        let entry = if body_kept {
            entry
        } else {
            FnCacheEntry {
                body: bytes::Bytes::new(),
                ..entry
            }
        };
        let size = ENTRY_OVERHEAD
            + entry.body.len()
            + entry.etag.len()
            + key.env.len()
            + key.pin_scope.len()
            + key.function.len()
            + read_set_bytes(&entry.read_set);
        Self {
            entry: Arc::new(entry),
            body_kept,
            size,
        }
    }
}

fn read_set_bytes(read_set: &ReadSet) -> usize {
    read_set
        .relations
        .iter()
        .map(|r| {
            48 + r.home.len()
                + r.schema.as_ref().map_or(0, String::len)
                + r.table.as_ref().map_or(0, String::len)
        })
        .sum()
}

/// The stored results, least recently used first out.
pub(super) struct Store {
    lru: LruCache<FnCacheKey, Slot>,
    bytes: usize,
    max_bytes: usize,
    /// Every stored key by project, so a write scans its own project only.
    by_project: HashMap<Uuid, HashSet<FnCacheKey>>,
}

impl Store {
    pub(super) fn new(max_bytes: usize) -> Self {
        Self {
            lru: LruCache::unbounded(),
            bytes: 0,
            max_bytes,
            by_project: HashMap::new(),
        }
    }

    /// The slot under `key` if it has not expired; an expired one is dropped.
    /// A read marks the slot recently used.
    pub(super) fn get(&mut self, key: &FnCacheKey, now: Instant) -> Option<&Slot> {
        let expired = self.lru.peek(key)?.entry.expires_at <= now;
        if expired {
            self.remove(key);
            return None;
        }
        self.lru.get(key)
    }

    /// The stored result that may answer a lookup: one that kept its body.
    pub(super) fn hit(&mut self, key: &FnCacheKey, now: Instant) -> Option<Arc<FnCacheEntry>> {
        self.get(key, now)
            .filter(|slot| slot.body_kept)
            .map(|slot| slot.entry.clone())
    }

    /// Keep `slot` under `key`, evicting the least recently used until it
    /// fits. A slot larger than the whole budget is not kept.
    pub(super) fn insert(&mut self, key: FnCacheKey, slot: Slot) {
        self.remove(&key);
        if slot.size > self.max_bytes {
            return;
        }
        while self.bytes + slot.size > self.max_bytes {
            match self.lru.pop_lru() {
                Some((evicted, old)) => self.forget(&evicted, old.size),
                None => break,
            }
        }
        self.bytes += slot.size;
        self.by_project
            .entry(key.project_id)
            .or_default()
            .insert(key.clone());
        self.lru.put(key, slot);
    }

    pub(super) fn remove(&mut self, key: &FnCacheKey) {
        if let Some(old) = self.lru.pop(key) {
            self.forget(key, old.size);
        }
    }

    fn forget(&mut self, key: &FnCacheKey, size: usize) {
        self.bytes -= size;
        if let Some(keys) = self.by_project.get_mut(&key.project_id) {
            keys.remove(key);
            if keys.is_empty() {
                self.by_project.remove(&key.project_id);
            }
        }
    }

    /// Drop every slot of the invalidation's project whose read set it
    /// touches; answers how many.
    pub(super) fn drop_invalidated(&mut self, i: &Invalidation) -> usize {
        let Some(keys) = self.by_project.get(&i.project_id) else {
            return 0;
        };
        let doomed: Vec<FnCacheKey> = keys
            .iter()
            .filter(|key| {
                self.lru
                    .peek(*key)
                    .is_some_and(|slot| invalidates(i, &slot.entry.read_set))
            })
            .cloned()
            .collect();
        for key in &doomed {
            self.remove(key);
        }
        doomed.len()
    }

    pub(super) fn clear(&mut self) {
        self.lru.clear();
        self.by_project.clear();
        self.bytes = 0;
    }

    /// `(entries, bytes)`, for the gauges.
    pub(super) fn size(&self) -> (u64, u64) {
        (self.lru.len() as u64, self.bytes as u64)
    }
}

/// Whether a write `i` reports could change what a run that read `read_set`
/// answers. An invalidation of a version this build does not know is the
/// whole project, as `Invalidation::v` says.
pub(super) fn invalidates(i: &Invalidation, read_set: &ReadSet) -> bool {
    if i.v != INVALIDATION_VERSION {
        return true;
    }
    match &i.scope {
        Scope::Project => true,
        Scope::Relations(written) => overlaps_any(written, read_set),
        Scope::Lake {
            changed: Some(written),
            ..
        } => overlaps_any(written, read_set),
        Scope::Lake { changed: None, .. } => {
            read_set.relations.iter().any(|r| r.plane == Plane::Lake)
        }
    }
}

fn overlaps_any(written: &[oxy_shared::read_plane::RelationKey], read_set: &ReadSet) -> bool {
    written
        .iter()
        .any(|w| read_set.relations.iter().any(|r| r.overlaps(w)))
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
