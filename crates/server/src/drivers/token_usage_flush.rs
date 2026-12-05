//! Write the in-process token-usage counters to `api_token_usage_daily` once a
//! minute, and once more on graceful shutdown (API-tokens design §3.7).
//!
//! **Why an in-process loop and not a `TaskSpec`.** The work is "flush *this
//! process's* memory": the counters live in `oxy_authn::token::usage`'s
//! accumulator, so a task claimed by another worker would have nothing to
//! write. It is also deliberately not durable — a lost minute of counts is the
//! stated trade for not writing a row per request — which is the one class of
//! periodic work the task queue is not for. Every HTTP replica runs its own;
//! the upsert is additive, so they sum. The retention prune, which *is* global
//! and idempotent, is its own daily loop instead
//! (`spawn_token_usage_prune_loop`, below), started with the flusher.
//!
//! Best-effort throughout: a failed flush is logged and its rows stay in the
//! accumulator for the next tick.

use oxy_authn::token::usage;
use oxy_platform::db::establish_connection;
use tokio_util::sync::CancellationToken;

/// Spawn the flusher. The returned handle finishes after the final flush, so
/// the serve command can wait for it on the way out.
pub fn spawn_token_usage_flush(shutdown: CancellationToken) -> tokio::task::JoinHandle<()> {
    spawn_token_usage_prune_loop(crate::workspace_ports::platform_db());
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(usage::FLUSH_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = tick.tick() => flush_once().await,
                _ = shutdown.cancelled() => {
                    // What the last partial minute counted.
                    flush_once().await;
                    break;
                }
            }
        }
    })
}

/// One flush. Never touches the database on a quiet minute.
pub(crate) async fn flush_once() {
    if !usage::has_pending() {
        return;
    }
    let db = match establish_connection().await {
        Ok(db) => db,
        Err(e) => {
            tracing::warn!(error = %e, "token usage flush: DB connect failed; keeping counts");
            return;
        }
    };
    match usage::flush(&db).await {
        Ok(rows) => tracing::debug!(rows, "token usage flushed"),
        Err(e) => {
            tracing::warn!(error = %e, "token usage flush failed; counts kept for the next tick")
        }
    }
}

/// A detached **daily** sweep of per-token usage past
/// [`usage::USAGE_RETENTION_DAYS`], on its own (longer) window than the audit
/// log's. Idempotent, so every replica running it is harmless.
fn spawn_token_usage_prune_loop(
    platform: std::sync::Arc<
        dyn entity::platform_db::PlatformDb<Error = oxy_shared::errors::OxyError>,
    >,
) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(24 * 60 * 60));
        loop {
            tick.tick().await;
            prune_token_usage(&*platform).await;
        }
    });
}

async fn prune_token_usage(
    platform: &dyn entity::platform_db::PlatformDb<Error = oxy_shared::errors::OxyError>,
) {
    let db = match entity::platform_db::PlatformDb::connect(platform).await {
        Ok(db) => db,
        Err(e) => {
            tracing::warn!(error = %e, "token usage prune: DB connect failed; skipping");
            return;
        }
    };
    match usage::prune_older_than(&db, usage::USAGE_RETENTION_DAYS).await {
        Ok(n) if n > 0 => {
            tracing::info!(
                pruned = n,
                retain_days = usage::USAGE_RETENTION_DAYS,
                "token usage prune"
            )
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "token usage prune failed"),
    }
}
