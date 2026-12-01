//! The pre-aggregation cache's blob store: `oxy-preagg`'s
//! [`PreaggBlobStore`] port over the compile-boundary blob bucket
//! (`oxy_compile::blob_store`, `OXY_COMPILE_BLOB_S3_BUCKET`).
//!
//! `oxy-preagg` mirrors a rollup's manifest and Parquet through the port and
//! names no S3 client (domain wave D, decision F7(a)). This crate builds every
//! cycle's `PreaggWorkerConfig` ([`crate::preagg_executor`]) and reads the
//! mirrored manifest back on a status read ([`crate::preagg`]), so the adapter
//! lives here.

use async_trait::async_trait;
use oxy_compile::blob_store;
use oxy_preagg::blob::{PreaggBlobError, PreaggBlobStore};

/// The compile-boundary bucket. Stateless: the bucket and client are the
/// process's (`blob_store::bucket`), so no bucket means every call answers
/// "not configured" and the local file stays the only copy.
pub struct CompilePreaggBlobStore;

#[async_trait]
impl PreaggBlobStore for CompilePreaggBlobStore {
    async fn put(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
    ) -> Result<bool, PreaggBlobError> {
        blob_store::put_object_at_key(key, body, content_type)
            .await
            .map(|stored| stored.is_some())
            .map_err(|e| PreaggBlobError(e.to_string()))
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, PreaggBlobError> {
        blob_store::get_blob(key)
            .await
            .map_err(|e| PreaggBlobError(e.to_string()))
    }
}

/// The shared manifest's read-through on a status read
/// ([`oxy_preagg::blob::fetch_manifest`] over [`CompilePreaggBlobStore`]).
pub(crate) async fn fetch_manifest(cache_key: &str) -> Option<Vec<u8>> {
    oxy_preagg::blob::fetch_manifest(&CompilePreaggBlobStore, cache_key).await
}
