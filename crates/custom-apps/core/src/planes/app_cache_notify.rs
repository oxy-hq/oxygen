//! The app resolution cache's fan-out, sending half: each [`CacheDrop`] one
//! `pg_notify` on [`NOTIFY_CHANNEL`], which every server's listener
//! (`oxy_api_custom_apps_serve::fn_events::listener`) hears and applies to its
//! own cache. The announcing half is `core::cache_broadcast`.
//!
//! - **Off the caller's path.** A mutation queues its drop and returns; this
//!   task sends it. A `NOTIFY` serialises its transaction's commit on a
//!   database-wide lock (see `read_plane_notify`), which is fine here because
//!   every caller of the `cache::invalidate_*` functions is a publish, promote,
//!   pause or admin write, never a per-request read, and the send is its own
//!   one-statement transaction on this task, not the caller's.
//! - **Coalesced.** What is already waiting is read in one go, duplicates are
//!   sent once, and a large batch is sent as one [`CacheDrop::All`].
//! - **Best effort.** A failed send is logged and counted, not retried: the
//!   other servers' 60 s TTL is the fallback.

use std::collections::HashSet;

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::cache_broadcast::{CacheDrop, NOTIFY_CHANNEL, Outcome, record};

/// The most queued drops one round reads before it sends.
const BATCH_LIMIT: usize = 256;

/// A batch with more distinct drops than this is sent as one
/// [`CacheDrop::All`]: cheaper than many statements, and the cost is one cold
/// miss per app on each server.
const COLLAPSE_ABOVE: usize = 32;

/// Send every announcement `rx` yields until `shutdown`. `rx` is
/// `cache_broadcast::install`'s.
pub fn spawn(
    db: DatabaseConnection,
    shutdown: CancellationToken,
    rx: mpsc::Receiver<CacheDrop>,
) -> JoinHandle<()> {
    tokio::spawn(run(db, shutdown, rx))
}

async fn run(
    db: DatabaseConnection,
    shutdown: CancellationToken,
    mut rx: mpsc::Receiver<CacheDrop>,
) {
    loop {
        let first = tokio::select! {
            _ = shutdown.cancelled() => return,
            first = rx.recv() => first,
        };
        let Some(first) = first else { return };
        let mut batch = vec![first];
        while batch.len() < BATCH_LIMIT {
            match rx.try_recv() {
                Ok(drop) => batch.push(drop),
                Err(_) => break,
            }
        }
        for drop in coalesce(batch) {
            send_logged(&db, &drop).await;
        }
    }
}

/// What to send for `batch`: each distinct drop once, in the order first
/// queued; or one [`CacheDrop::All`] when the batch holds one or has more
/// distinct drops than [`COLLAPSE_ABOVE`].
pub fn coalesce(batch: Vec<CacheDrop>) -> Vec<CacheDrop> {
    let mut seen = HashSet::new();
    let distinct: Vec<CacheDrop> = batch
        .into_iter()
        .filter(|d| seen.insert(d.clone()))
        .collect();
    if distinct.len() > COLLAPSE_ABOVE || seen.contains(&CacheDrop::All) {
        return vec![CacheDrop::All];
    }
    distinct
}

async fn send_logged(db: &DatabaseConnection, drop: &CacheDrop) {
    match send(db, drop).await {
        Ok(()) => record(Outcome::Sent),
        Err(e) => {
            record(Outcome::Failed);
            tracing::warn!(
                error = %e,
                "app cache: the drop was not announced; other servers keep their copy for up to 60 s"
            );
        }
    }
}

/// One `NOTIFY` of `drop`.
pub async fn send(db: &impl ConnectionTrait, drop: &CacheDrop) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_notify($1, $2)",
        [NOTIFY_CHANNEL.into(), drop.payload().into()],
    ))
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn duplicates_are_sent_once_in_first_seen_order() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let batch = vec![
            CacheDrop::App(a),
            CacheDrop::Org("acme".into()),
            CacheDrop::App(a),
            CacheDrop::App(b),
            CacheDrop::Org("acme".into()),
        ];
        assert_eq!(
            coalesce(batch),
            [
                CacheDrop::App(a),
                CacheDrop::Org("acme".into()),
                CacheDrop::App(b)
            ]
        );
    }

    #[test]
    fn an_all_or_a_large_batch_is_one_all() {
        let with_all = vec![CacheDrop::App(Uuid::new_v4()), CacheDrop::All];
        assert_eq!(coalesce(with_all), [CacheDrop::All]);
        let many: Vec<_> = (0..=COLLAPSE_ABOVE)
            .map(|_| CacheDrop::App(Uuid::new_v4()))
            .collect();
        assert_eq!(coalesce(many), [CacheDrop::All]);
        let at_limit: Vec<_> = (0..COLLAPSE_ABOVE)
            .map(|_| CacheDrop::App(Uuid::new_v4()))
            .collect();
        assert_eq!(coalesce(at_limit).len(), COLLAPSE_ABOVE);
    }

    /// With no database behind it a send fails and says so; nothing panics.
    #[tokio::test]
    async fn a_failed_send_is_an_error_not_a_panic() {
        let db = DatabaseConnection::default();
        assert!(send(&db, &CacheDrop::All).await.is_err());
        send_logged(&db, &CacheDrop::All).await;
    }
}
