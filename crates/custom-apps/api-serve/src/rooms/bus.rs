//! The messenger between servers. Two people in one room are routinely on
//! different replicas, so each server tells the others what its own people
//! did.
//!
//! [`RoomBus`] is the port: Postgres today, and what a broker would implement
//! if the load ever called for one (`internal-docs/custom-app-rooms.md`,
//! "When Postgres is not enough"). Hearing is the other half:
//! `fn_events::listener` already holds this process's one `LISTEN` connection,
//! and hands what arrives on [`NOTIFY_CHANNEL`] to [`Hub::hear`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::hub::Hub;
use super::wire::NOTIFY_CHANNEL;

/// The least time between two sends. A `NOTIFY` serialises its transaction's
/// commit on a database-wide lock, so a server sends at most twenty
/// transactions a second however many rooms it holds and however fast people
/// type or move.
pub const FLUSH_EVERY: Duration = Duration::from_millis(50);
/// How often the hub is swept when nothing is happening.
const SWEEP_EVERY: Duration = Duration::from_secs(1);

/// Sends envelopes to every server, this one included, in order.
#[async_trait::async_trait]
pub trait RoomBus: Send + Sync {
    async fn publish(&self, envelopes: &[String]) -> Result<(), BusError>;
}

#[derive(Debug, thiserror::Error)]
#[error("rooms: the other servers could not be told: {0}")]
pub struct BusError(pub String);

/// [`RoomBus`] over `NOTIFY` on the platform database.
pub struct PgRoomBus(pub DatabaseConnection);

#[async_trait::async_trait]
impl RoomBus for PgRoomBus {
    /// One statement, so one commit, for all of them.
    async fn publish(&self, envelopes: &[String]) -> Result<(), BusError> {
        let failed = |e: &dyn std::fmt::Display| BusError(e.to_string());
        let list = serde_json::to_string(envelopes).map_err(|e| failed(&e))?;
        self.0
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT pg_notify($1, e) FROM json_array_elements_text($2::text::json) AS t(e)",
                [NOTIFY_CHANNEL.into(), list.into()],
            ))
            .await
            .map_err(|e| failed(&e))?;
        Ok(())
    }
}

/// Send what `hub` has for the others until `shutdown`: at once when it has
/// been quiet, then at most every [`FLUSH_EVERY`].
pub fn spawn(hub: Arc<Hub>, bus: Arc<dyn RoomBus>, shutdown: CancellationToken) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                _ = hub.has_mail() => {}
                _ = tokio::time::sleep(SWEEP_EVERY) => {}
            }
            hub.sweep(Instant::now());
            let Some(mail) = hub.take_mail(Instant::now()) else {
                continue;
            };
            if let Err(e) = bus.publish(&mail.envelopes).await {
                tracing::warn!(error = %e, "rooms: a flush failed");
                hub.put_back(mail);
                tokio::time::sleep(SWEEP_EVERY).await;
            }
            tokio::time::sleep(FLUSH_EVERY).await;
        }
    })
}
