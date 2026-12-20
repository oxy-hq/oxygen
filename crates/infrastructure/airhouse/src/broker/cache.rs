//! The credential cache's read and fill paths: a hit, or one mint per key
//! (`flight`) whose result is stored and which sweeps expired entries.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use super::{AirhouseTokenBroker, BrokerError, CacheEntry, CacheKey};
use crate::admin::EphemeralCredential;

impl AirhouseTokenBroker {
    /// The cached credential for `key` if it is still fresh.
    async fn fresh_cached(&self, key: &CacheKey) -> Option<EphemeralCredential> {
        let read = self.cache.read().await;
        read.get(key)
            .filter(|entry| entry.is_fresh(Utc::now()))
            .map(|entry| entry.cred.clone())
    }

    /// Cache hit, or `mint` once per key: concurrent callers for `key` wait
    /// for the one in flight and read what it stored. An error is returned to
    /// the caller that ran `mint` and stored nowhere.
    pub(super) async fn cached_or_mint<F, Fut>(
        &self,
        key: CacheKey,
        mint: F,
    ) -> Result<EphemeralCredential, BrokerError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<EphemeralCredential, BrokerError>>,
    {
        // Fast path: cache hit.
        if let Some(cred) = self.fresh_cached(&key).await {
            crate::metrics::broker_cache_hit();
            return Ok(cred);
        }

        // Slow path: one mint per key. Whoever was ahead of us may have filled
        // the cache while we waited.
        let _flight = self.flights.enter(&key).await;
        if let Some(cred) = self.fresh_cached(&key).await {
            crate::metrics::broker_singleflight_wait();
            return Ok(cred);
        }

        let minted = mint().await;
        crate::metrics::broker_mint(minted.is_ok());
        let cred = minted?;
        let mut cache = self.cache.write().await;
        cache.insert(key, CacheEntry { cred: cred.clone() });
        crate::metrics::broker_sweep_removed(sweep_expired(&mut cache, Utc::now()));
        Ok(cred)
    }
}

/// Drop every entry whose credential has expired by `now`.
pub(super) fn sweep_expired(
    cache: &mut HashMap<CacheKey, CacheEntry>,
    now: DateTime<Utc>,
) -> usize {
    let before = cache.len();
    cache.retain(|_, entry| entry.cred.expires_at > now);
    before - cache.len()
}
