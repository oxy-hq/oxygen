//! The OLTP change stream, on the platform side (design
//! `2026-11-22-oltp-change-stream-design.md`, §5.2): every committed change to
//! a table an app declares under `oltpChanges` lands in its store's
//! `oxy_changes.log`, in the same transaction, with who made it.
//!
//! - [`install`]: capture, installed at a production promote after the app's
//!   OLTP migrations and before its pointer moves, on the tables the build
//!   declares, and removed from those it no longer does. Behind the per-org
//!   flag `oltp_changes`
//!   ([`enabled_for`](oxy_custom_apps_data::oltp_changes::enabled_for)).
//! - [`provenance`](oxy_custom_apps_data::oltp_changes::provenance): who made each
//!   change, signed. The host signs every production `ctx.oltp` transaction
//!   of an app that declares a table, and each migration file such an app
//!   applies to production; the relay verifies the MAC each log row carries.
//! - [`relay`]: the log, shipped to typed change tables in the app's
//!   workspace Airhouse (§5.3, §5.4).
//! - [`resync`]: an operator re-baselines an app's captured tables.
//! - [`status`]: the rows waiting in an app's store, when staff ask (its
//!   mark and holds are `oxy_custom_apps_data::oltp_changes::status`).
//! - [`PlatformOltpChangeStatus`]: the one implementation of the console's
//!   port (`oxy_custom_apps_data::ports::OltpChangeStatus`) over the three
//!   above (custom-apps split C5-prep).

pub mod install;
mod owner;
pub mod relay;
pub mod resync;
pub mod status;

use std::collections::BTreeMap;

use async_trait::async_trait;
use oxy_custom_apps_data::oltp_changes::resync::{ResyncError, ResyncReport};
use oxy_custom_apps_data::ports::OltpChangeStatus;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

/// The staff console's port onto the relay (custom-apps split C5-prep):
/// each method is the relay function it names, unchanged. `oxy-server` sets
/// it in the surface's state (`custom_apps_seams::custom_apps_state`).
#[derive(Clone)]
pub struct PlatformOltpChangeStatus {
    /// The task queue a relay pass is enqueued on (oxy-server's one adapter,
    /// ac1f-5).
    pub queue: crate::task_queue::DataQueue,
}

#[async_trait]
impl OltpChangeStatus for PlatformOltpChangeStatus {
    async fn resync(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        app_slug: &str,
        table: Option<&str>,
    ) -> Result<ResyncReport, ResyncError> {
        resync::resync(db, org_id, app_slug, table).await
    }

    async fn enqueue_relay(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        environment: &str,
    ) -> Result<bool, DbErr> {
        relay::enqueue_relay(db, self.queue.as_ref(), org_id, environment).await
    }

    async fn backlog(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        writer: &str,
    ) -> Result<BTreeMap<String, i64>, String> {
        status::backlog(db, org_id, writer).await
    }
}
