//! The one implementation of the functions group's port onto app events
//! (`oxy_custom_apps_data::ports::AppEventsHost`, custom-apps split C5-prep):
//! each method is the app events code the host and the queued job called
//! directly before, unchanged. `oxy-server` hands it to the function host, the
//! queued job and the decision loaders (`custom_apps_seams`).

use async_trait::async_trait;
use entity::app_events;
use oxy_custom_apps_data::event_store::deliveries::DeliveryStart;
use oxy_custom_apps_data::events::table::{ChangePage, TableRef};
use oxy_custom_apps_data::ports::{AppEventsHost, TablePage};
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use super::table_watch::reader::{ReadError, reader};
use super::table_watch::{nudge, track};
use super::{delivery_body, relay};
use crate::task_queue::DataQueue;

/// App events, as the functions group reaches them.
#[derive(Clone)]
pub struct PlatformAppEventsHost {
    /// The task queue a relay and a table pass are enqueued on (oxy-server's
    /// one adapter, ac1f-5).
    pub queue: DataQueue,
}

#[async_trait]
impl AppEventsHost for PlatformAppEventsHost {
    async fn enqueue_relay(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        environment: &str,
    ) -> Result<bool, DbErr> {
        relay::enqueue_relay(db, self.queue.as_ref(), org_id, environment).await
    }

    async fn nudge_tables(&self, db: &DatabaseConnection, org_id: Uuid, workspace_id: Uuid) {
        nudge(db, self.queue.as_ref(), org_id, workspace_id).await;
    }

    async fn table_changes(
        &self,
        event: &app_events::Model,
        table: &TableRef,
        page: TablePage,
    ) -> Result<ChangePage, String> {
        let TablePage {
            snapshot,
            limit,
            offset,
        } = page;
        let reader = reader();
        let (schema, columns) = track::watched_schema(
            reader.as_ref(),
            event.workspace_id,
            &event.environment,
            table,
        )
        .await
        .map_err(|e| format!("TableChangesUnavailable: {e}"))?;
        if columns.is_none() {
            return Err(format!(
                "TableChangesUnavailable: table `{}.{}` is gone",
                table.schema, table.table
            ));
        }
        reader
            .change_page(
                event.workspace_id,
                &schema,
                &table.table,
                snapshot,
                limit,
                offset,
            )
            .await
            .map_err(|e| match e {
                ReadError::SnapshotGone(_) => format!(
                    "TableChangesUnavailable: snapshot {snapshot} has been expired; its rows \
                     are no longer kept"
                ),
                other => format!("TableChangesUnavailable: {other}"),
            })
    }

    async fn begin_delivery(
        &self,
        db: &DatabaseConnection,
        delivery_id: Uuid,
    ) -> Result<DeliveryStart, DbErr> {
        delivery_body::begin(db, delivery_id).await
    }
}
