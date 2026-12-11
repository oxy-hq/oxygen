//! **The fleet's job claims**, as the storage jobs take them (domain CA6): a
//! driven port, so this crate names no `oxy-host-dispatch`. Its one
//! implementation is `oxy-server`'s `FleetClaimRows`, over
//! `oxy_host_dispatch::fleet_claim` and the `fleet_job_claims` table.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use async_trait::async_trait;
use sea_orm::{DatabaseConnection, DbErr};
use tokio_util::sync::CancellationToken;

/// One pass of a claimed job.
pub type Pass = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Claims a fleet job so one replica runs it.
#[async_trait]
pub trait FleetClaims: Send + Sync {
    /// Claim `job` for `key` once: `Ok(true)` for the replica that wins it.
    async fn claim_once(
        &self,
        db: &DatabaseConnection,
        job: &str,
        key: &str,
    ) -> Result<bool, DbErr>;

    /// Run `pass` whenever this replica wins `job`'s claim for an `interval`,
    /// until `shutdown` is cancelled.
    async fn run_claimed(
        &self,
        (db, shutdown): (DatabaseConnection, CancellationToken),
        job: &'static str,
        interval: Duration,
        pass: Box<dyn FnMut() -> Pass + Send>,
    );
}
