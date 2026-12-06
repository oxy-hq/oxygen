//! The ports the custom-app surfaces call across the coming crate line
//! (custom-apps split C5-prep): what the staff console and the functions host
//! ask of app events and the OLTP change stream, which open stores and queue
//! tasks this crate cannot. The trait and its vocabulary live here, below every
//! surface; the one production implementation of each sits beside the code it
//! wraps (`oxy-api-custom-apps`' `oltp_changes` and `app_events`), and
//! `oxy-server` wires it as a required field (`custom_apps_seams.rs`).

use std::collections::BTreeMap;

use async_trait::async_trait;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use crate::event_store::deliveries::DeliveryStart;
use crate::events::table::{ChangePage, TableRef};
use crate::oltp_changes::resync::{ResyncError, ResyncReport};

/// What the functions group asks of app events (custom-apps split C5-prep):
/// the host's publish, table nudge and `ctx.tables.changes`, and the queued
/// job's start of a delivery. Each opens an org store, reads Airhouse or
/// queues a task, which this crate cannot. Implemented once, by
/// `oxy-api-custom-apps`' `app_events::PlatformAppEventsHost`.
#[async_trait]
pub trait AppEventsHost: Send + Sync {
    /// Queue a relay of `org_id`'s `environment` outbox, unless one already
    /// waits; `false` when the org has no app to queue it under (the relay's
    /// `enqueue_relay`).
    async fn enqueue_relay(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        environment: &str,
    ) -> Result<bool, DbErr>;

    /// After a host write in `workspace_id`'s Airhouse: queue a tracker pass
    /// for each environment of the workspace that watches a table. Best
    /// effort, as the tracker's `nudge` is: a failure is logged and left to
    /// the sweep.
    async fn nudge_tables(&self, db: &DatabaseConnection, org_id: Uuid, workspace_id: Uuid);

    /// One page of what `snapshot` of `table` changed, for `event` (an event
    /// the host already found to be this run's own): the rows of each side
    /// from `offset`, at most `limit`. `Err` is the host op's error text
    /// (`TableChangesUnavailable: …`), returned to the function as it is.
    async fn table_changes(
        &self,
        event: &entity::app_events::Model,
        table: &TableRef,
        page: TablePage,
    ) -> Result<ChangePage, String>;

    /// Start delivery `delivery_id`: lock it, open its next attempt, then read
    /// the event's body from the org's store (`delivery_body::begin`).
    async fn begin_delivery(
        &self,
        db: &DatabaseConnection,
        delivery_id: Uuid,
    ) -> Result<DeliveryStart, DbErr>;
}

/// Which page of a snapshot's changes [`AppEventsHost::table_changes`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TablePage {
    /// The DuckLake snapshot whose changes are read.
    pub snapshot: i64,
    /// The most rows of each side.
    pub limit: usize,
    /// The first row of each side.
    pub offset: usize,
}

/// What the staff console's OLTP change stream routes
/// (`/api/customer-apps/{id}/oltp-changes/*`) ask of the relay beyond the
/// platform database: a resync, a queued pass, and the rows waiting in the
/// store. The org's mark and holds are platform reads
/// ([`crate::oltp_changes::status`]), so they are not here. Implemented once,
/// by `oxy-api-custom-apps`' `oltp_changes::PlatformOltpChangeStatus`.
#[async_trait]
pub trait OltpChangeStatus: Send + Sync {
    /// Resync `app_slug`'s production capture in `org_id`: `table`, or every
    /// captured table (the relay's `resync::resync`).
    async fn resync(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        app_slug: &str,
        table: Option<&str>,
    ) -> Result<ResyncReport, ResyncError>;

    /// Queue a relay pass over `org_id`'s `environment`, unless one already
    /// waits; `false` when the org has no app to queue it under (the relay's
    /// `enqueue_relay`).
    async fn enqueue_relay(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        environment: &str,
    ) -> Result<bool, DbErr>;

    /// The rows `writer` has waiting in `org_id`'s store, by table: the one
    /// read that opens the store (the relay's `status::backlog`).
    async fn backlog(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        writer: &str,
    ) -> Result<BTreeMap<String, i64>, String>;
}
