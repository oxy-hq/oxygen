//! What a metric-tree runner or executor does with rollups: the freshness
//! posture a caller asks for ([`RollupFreshness`]) and the short-circuit it
//! carries ([`RunnerPreagg`]).
//!
//! Down from `oxy-workspace-runtime`'s `preagg_context` and
//! `metric_tree_runner` in domain S3-2, so the metric-executor port
//! (`oxy_workspace_request::metric_executors`) can name them; the workspace
//! runtime re-exports both at their old paths. Plain values over the
//! kernel's refresh-key cache: no IO.

use std::sync::{Arc, RwLock};

use crate::query::refresh_key_cache::RefreshKeyCache;

/// What a caller wants done with a rollup the freshness check calls stale.
///
/// Named rather than a bare `bool`, because "this surface forgot to say" is
/// the exact failure this module keeps having: a `bool` reads as noise in an
/// argument list, and the wrong answer here is silent — a number that is
/// merely late on a chart, or a false anomaly in the inbox. The default is
/// deliberately the read-surface posture, so a call site that says nothing
/// gets the answer that is only ever *late*, never wrong in kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RollupFreshness {
    /// Serve it anyway. Right for every read surface: the rollup is a display
    /// of the data, the **Pre-aggregated** badge says so, and the freshness
    /// check has already seeded the rebuild.
    #[default]
    ServeStale,
    /// Fall through to the warehouse. Right where the number becomes an
    /// assertion *about* the data — the anomaly scan and its explain, which
    /// persist to the Insights Inbox and can page Slack.
    ///
    /// A **cold-cache guard, not a lag detector.** `check_and_seed_freshness`
    /// answers "was this rollup's refresh key checked within the renewal
    /// threshold, and does it still match the manifest?" — and since a miss
    /// seeds the cache from that same manifest, it cannot tell how far behind
    /// the rollup's `preagg_cycle` is. So this declines on a cold or expired
    /// entry and on a manifest that moved under a live one; a rollup that is
    /// uniformly stale still gets served. Measuring real lag means comparing
    /// the manifest's `build_date` against the rollup's refresh interval,
    /// which the compile-path context does not carry.
    RequireFresh,
}

/// The rollup short-circuit a runner carries: the shared Layer-1 cache, the
/// renewal threshold its freshness check runs against, and what to do with a
/// rollup that check calls stale.
///
/// One struct rather than three arguments because they are only ever correct
/// together — a call site that attached the cache and forgot the threshold got
/// 120s while the rebuild cycle honoured the workspace's own setting, and one
/// that forgot the freshness posture got a read surface's tolerance on a path
/// that writes anomalies to the Insights Inbox.
///
/// `Default` is the no-rollup posture: no cache, so every query compiles to
/// warehouse SQL.
#[derive(Clone, Default)]
pub struct RunnerPreagg {
    pub cache: Option<Arc<RwLock<RefreshKeyCache>>>,
    pub renewal_threshold_secs: u64,
    pub freshness: RollupFreshness,
}

impl RunnerPreagg {
    /// This short-circuit, or a cache-less copy of it when the request buckets
    /// in a non-UTC timezone.
    ///
    /// Rollups are built UTC-truncated, and airlayer's rollup match predicate
    /// considers granularity but not timezone — so a tz'd query served from a
    /// rollup would get silently UTC-bucketed data. Withholding the cache makes
    /// the executor take the warehouse path, which is correct by construction.
    /// UTC monitors keep their rollups. (Timezone-aware rollups are an upstream
    /// airlayer change.)
    pub fn for_timezone(&self, timezone: Option<&str>) -> Self {
        match timezone {
            Some(tz) if tz != "UTC" => Self {
                cache: None,
                ..self.clone()
            },
            _ => self.clone(),
        }
    }
}
