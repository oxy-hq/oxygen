//! The semantic caches a workspace request carries: the process's layer and
//! engine caches, scoped to the request's workspace, keyed by a type private to
//! this module.
//!
//! The writers are the workspace middleware (`oxy-workspace-runtime`) and
//! oxy-server's local-mode context; the readers are the
//! `SemanticLayerCacheCtx` and `SemanticEngineCacheCtx` extractors in
//! `oxy-workspace-request`. They sit in tiers that may not name each other
//! (domain S3), so the key lives here, beside the caches, in the kernel all of
//! them reach. Writing is [`insert`] and reading is [`get`], so a writer and a
//! reader cannot disagree on the key.

use std::sync::Arc;

use uuid::Uuid;

use crate::{SemanticEngineCache, SemanticLayerCache};

/// The two caches and the workspace they are scoped to.
#[derive(Clone)]
pub struct RequestCaches {
    pub layers: Arc<SemanticLayerCache>,
    pub engines: Arc<SemanticEngineCache>,
    pub workspace_id: Uuid,
}

/// The extension key: private, so [`insert`] and [`get`] are the one pair of
/// doors.
#[derive(Clone)]
struct Key(RequestCaches);

/// Leave the request's semantic caches in its extensions.
pub fn insert(extensions: &mut http::Extensions, caches: RequestCaches) {
    extensions.insert(Key(caches));
}

/// What [`insert`] left, `None` on a request no workspace middleware ran for.
pub fn get(extensions: &http::Extensions) -> Option<RequestCaches> {
    extensions.get::<Key>().map(|key| key.0.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_inserted_is_what_is_read() {
        let caches = RequestCaches {
            layers: SemanticLayerCache::new(),
            engines: SemanticEngineCache::new(),
            workspace_id: Uuid::new_v4(),
        };
        let mut extensions = http::Extensions::new();
        assert!(get(&extensions).is_none());
        insert(&mut extensions, caches.clone());
        let read = get(&extensions).expect("inserted");
        assert_eq!(read.workspace_id, caches.workspace_id);
        assert!(Arc::ptr_eq(&read.layers, &caches.layers));
        assert!(Arc::ptr_eq(&read.engines, &caches.engines));
    }
}
