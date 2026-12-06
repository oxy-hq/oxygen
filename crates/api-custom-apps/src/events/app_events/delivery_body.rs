//! The half of a delivery's `begin` that reads the event's body from the
//! org's OLTP store (app events design §6.2, §6.6). The records, the attempt
//! bookkeeping and what a read answers are `oxy_custom_apps_data::event_store`'s
//! (`deliveries`, `envelope`); the body read stays here, beside the store
//! client, which that crate does not name.

use entity::app_events;
use oxy_custom_apps_data::event_store::deliveries::{self, DeliveryStart, Opened};
use oxy_custom_apps_data::event_store::envelope::BodyError;
use oxy_oltp::events::{EventsError, read_body};
use oxy_shared::oltp_writer::OutboxTarget;
use sea_orm::{DatabaseConnection, DbErr};
use serde_json::Value;
use uuid::Uuid;

use super::stores::store_of;

/// Lock the delivery, skip it unless it is pending, close an attempt an
/// earlier run left open as `crash`, then open attempt n + 1 and count it, in
/// one transaction; then, the lock released, read the event's body from the
/// org's store (`oxy_custom_apps_data::event_store::deliveries` says why in that
/// order).
pub async fn begin(db: &DatabaseConnection, delivery_id: Uuid) -> Result<DeliveryStart, DbErr> {
    let (records, info) = match deliveries::open(db, delivery_id).await? {
        Opened::Attempt { records, info } => (records, info),
        Opened::Not(start) => return Ok(start),
    };
    let read = load_event_data(db, &records.event).await;
    Ok(deliveries::settle_body(db, delivery_id, records, info, read).await)
}

/// What a failed read of `event_id`'s body from the org's store means.
/// A body there that Rust cannot decode (a number past `f64`) is
/// permanent; a store not reached or a tenant not active may pass. Every
/// variant is named, so a new one is a decision, never a silent retry.
fn body_error(event_id: Uuid, e: EventsError) -> BodyError {
    match e {
        EventsError::Undecodable(why) => BodyError::Permanent(format!(
            "the body of event {event_id} cannot be decoded ({why}); no attempt can read it"
        )),
        e @ (EventsError::Store(_) | EventsError::NotProvisioned { .. }) => {
            BodyError::Transient(e.to_string())
        }
        // A read finds nothing in a branch that is gone (`Ok(None)`), so
        // this is never a read's; were it one, the body went with it.
        e @ EventsError::NoBranch { .. } => BodyError::Permanent(format!(
            "the body of event {event_id} went with its store ({e}); no attempt can read it"
        )),
    }
}

/// The store `event`'s body is in: the outbox log of the store its
/// publisher's environment's events wait in (production's, the staging branch
/// for staging and the schema sandboxes, or a sandbox's own branch;
/// `app_events::stores`). Reading the publisher's planes may fail and pass.
async fn body_store(
    db: &DatabaseConnection,
    event: &app_events::Model,
) -> Result<OutboxTarget, BodyError> {
    store_of(db, event.source_app_id, &event.environment)
        .await
        .map_err(|e| BodyError::Transient(format!("find the event's store: {e}")))?
        .ok_or_else(|| {
            BodyError::Permanent(format!(
                "event {} is in `{}`, whose outbox the platform does not relay: its body \
                 cannot be read",
                event.id, event.environment
            ))
        })
}

/// The body of `event`, read from the org's OLTP store by `(writer_role, id)`
/// (§6.2): `None` when it is no longer kept (retention deleted it). The one
/// place a delivery reads it; the platform never holds it. Opens one short
/// connection to the org's store, which may be cold, so call it with no lock
/// and no platform transaction held.
pub async fn load_event_data(
    db: &DatabaseConnection,
    event: &app_events::Model,
) -> Result<Option<Value>, BodyError> {
    let target = body_store(db, event).await?;
    read_body(db, event.org_id, &target, &event.writer_role, event.id)
        .await
        .map_err(|e| body_error(event.id, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn event(environment: &str) -> app_events::Model {
        let id = Uuid::new_v4();
        app_events::Model {
            id,
            org_id: Uuid::new_v4(),
            workspace_id: Uuid::new_v4(),
            environment: environment.into(),
            source_app_id: Some(Uuid::new_v4()),
            r#type: "billing/statement.uploaded".into(),
            key: "s-1".into(),
            data_bytes: 2,
            writer_role: "app_billing_rw".into(),
            schema_revision_id: None,
            actor: None,
            causation_id: None,
            root_id: id,
            depth: 0,
            invocation_id: None,
            delay_seconds: 0,
            published_at: Utc::now().fixed_offset(),
            relayed_at: Utc::now().fixed_offset(),
            relay_error: None,
            mirrored_at: None,
            invoker: None,
            invoker_token_id: None,
        }
    }

    /// A body the store holds but Rust cannot decode will never be read: the
    /// reason names the event and says so. Anything else from the store (not
    /// reached, no active tenant, a failed query) may pass on a later attempt.
    #[test]
    fn only_an_undecodable_body_is_permanent() {
        let id = Uuid::new_v4();
        let undecodable = body_error(
            id,
            EventsError::Undecodable("number out of range at line 1 column 9".into()),
        );
        let BodyError::Permanent(reason) = &undecodable else {
            panic!("permanent: {undecodable:?}");
        };
        assert!(reason.contains(&id.to_string()), "{reason}");
        assert!(reason.contains("cannot be decoded"), "{reason}");

        for e in [
            EventsError::Store("open the org's OLTP store: error connecting to server".into()),
            EventsError::NotProvisioned { org_id: id },
        ] {
            let text = e.to_string();
            let mapped = body_error(id, e);
            assert_eq!(mapped, BodyError::Transient(text), "retryable");
            assert!(
                mapped
                    .to_string()
                    .starts_with("could not read the event's body: "),
                "{mapped}"
            );
        }
    }

    /// Every environment's body is in a store the platform reads: production's,
    /// the staging branch, or a sandbox's own branch (`stores`, which reads a
    /// sandbox's planes). An event in a name that is no environment has none:
    /// dead, and no store is ever touched (a disconnected handle would fail
    /// any query).
    #[tokio::test]
    async fn an_environment_with_no_relayed_store_is_permanent() {
        let nowhere = event("nowhere");
        let got = load_event_data(&DatabaseConnection::default(), &nowhere).await;
        let Err(BodyError::Permanent(reason)) = got else {
            panic!("permanent: {got:?}");
        };
        assert!(reason.contains(&nowhere.id.to_string()), "{reason}");
        assert!(reason.contains("`nowhere`"), "{reason}");
        let db = DatabaseConnection::default();
        assert_eq!(
            body_store(&db, &event("production")).await,
            Ok(OutboxTarget::Production)
        );
        assert_eq!(
            body_store(&db, &event("staging")).await,
            Ok(OutboxTarget::Branch("staging".to_string()))
        );
    }
}
