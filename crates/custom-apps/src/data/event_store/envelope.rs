//! The event a delivery hands its listener, rebuilt from the delivery's own
//! records (app events design §6.1, §6.6): its `app_events` row, the apps
//! that publish and listen, and the schema revision. Never from the task's
//! copy of the envelope, which the relay wrote once.
//!
//! The body is not in any of those: the platform holds an event's routing
//! metadata only, and the body stays in the org's OLTP outbox log under
//! `(writer_role, id)` (§6.2). The surface's `load_event_data` is the one place a delivery
//! reads it, from the org's store, at run time.

use crate::events::OxyEvent;
use crate::events::table::{TableRef, is_table_event_type};
use chrono::Utc;
use entity::{app_event_deliveries as deliveries, app_event_schemas, app_events, apps};
use sea_orm::{DatabaseTransaction, DbErr, EntityTrait};
use serde_json::Value;
use uuid::Uuid;

/// What a delivery's envelope is built from: its event, the slugs of its
/// listener's and its publisher's apps, and the revision it was published
/// against.
pub struct Records {
    pub event: app_events::Model,
    /// The listener app's slug.
    pub listener: String,
    source: String,
    revision: Option<i32>,
}

impl Records {
    /// `None` when one is gone. Deleting the event or either app deletes the
    /// delivery (cascade), so that is a delivery about to go: a skip, not a
    /// guess.
    pub async fn read(
        txn: &DatabaseTransaction,
        delivery: &deliveries::Model,
    ) -> Result<Option<Self>, DbErr> {
        let Some(event) = app_events::Entity::find_by_id(delivery.event_id)
            .one(txn)
            .await?
        else {
            return Ok(None);
        };
        let Some(listener) = app_slug(txn, delivery.app_id).await? else {
            return Ok(None);
        };
        // A table event's publisher is the platform, which `source` names by
        // the table; an app's event by the app.
        let source = match event.source_app_id {
            Some(app) => match app_slug(txn, app).await? {
                Some(slug) => event_source(&slug),
                None => return Ok(None),
            },
            None => table_source(&event.r#type),
        };
        let revision = match event.schema_revision_id {
            Some(id) => app_event_schemas::Entity::find_by_id(id)
                .one(txn)
                .await?
                .map(|s| s.revision),
            None => None,
        };
        Ok(Some(Self {
            event,
            listener,
            source,
            revision,
        }))
    }

    /// Who the event's sending run ran as, as the relay stored it after the
    /// host's invoker MAC verified (`relay::read`): set for a send only.
    pub fn invoker(&self) -> Option<crate::events::provenance::Invoker> {
        crate::events::provenance::Invoker::from_columns(
            self.event.invoker.as_deref(),
            self.event.invoker_token_id,
        )
    }

    /// The envelope a listener receives, as the relay built it
    /// (`relay::read_row`), carrying `data`, which the relay's copy leaves
    /// null.
    pub fn envelope(self, data: Value) -> OxyEvent {
        let event = self.event;
        OxyEvent {
            specversion: "1.0".to_string(),
            id: event.id,
            dataschema: event_dataschema(&event.r#type, self.revision),
            source: self.source,
            time: event.published_at.with_timezone(&Utc),
            data,
            key: event.key,
            environment: event.environment,
            invocation: event.invocation_id,
            actor: event.actor,
            causationid: event.causation_id,
            rootid: event.root_id,
            depth: event.depth,
            event_type: event.r#type,
        }
    }
}

/// Why the surface's `load_event_data` could not read a body that should be there (a body
/// that is gone is `Ok(None)`). Neither message ever holds the body.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BodyError {
    /// No attempt will ever read it: the delivery is dead, with this reason.
    #[error("{0}")]
    Permanent(String),
    /// Reading it failed this time (the org's store could not be reached,
    /// say): the attempt is an error, and the queue retries.
    #[error("could not read the event's body: {0}")]
    Transient(String),
}

/// `/apps/<slug>`: an event's `source`.
pub fn event_source(publisher_slug: &str) -> String {
    format!("/apps/{publisher_slug}")
}

/// The `dataschema` of every table event: its `data` has one shape.
pub const TABLE_DATASCHEMA: &str = "oxy/table.change@1";

/// `/tables/<table>`: a table event's `source`.
fn table_source(event_type: &str) -> String {
    TableRef::from_event_type(event_type)
        .map(|table| table.source())
        .unwrap_or_else(|| "/tables".to_string())
}

/// `<type>@<revision>`: an event's `dataschema`, empty without a revision;
/// [`TABLE_DATASCHEMA`] for a table event.
pub fn event_dataschema(event_type: &str, revision: Option<i32>) -> String {
    if is_table_event_type(event_type) {
        return TABLE_DATASCHEMA.to_string();
    }
    revision
        .map(|r| format!("{event_type}@{r}"))
        .unwrap_or_default()
}

async fn app_slug(txn: &DatabaseTransaction, app_id: Uuid) -> Result<Option<String>, DbErr> {
    Ok(apps::Entity::find_by_id(app_id)
        .one(txn)
        .await?
        .map(|app| app.slug))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dataschema_names_the_revision() {
        assert_eq!(event_dataschema("a/b.c", Some(3)), "a/b.c@3");
        assert_eq!(event_dataschema("a/b.c", None), "");
        assert_eq!(event_source("billing"), "/apps/billing");
    }
}
