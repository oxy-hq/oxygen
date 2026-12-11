//! The app events' store and its vocabulary (app events design §6): each
//! event's schema stored as an immutable revision, checked for compatibility
//! and used to validate a payload ([`schema`]); who listens to what
//! ([`subscriptions`]); each delivery's attempts ([`deliveries`]) and the
//! records its envelope is rebuilt from ([`envelope`]); the table watches'
//! cursors ([`table_cursors`]); and a sandbox teardown's share ([`retire`]).
//!
//! Moved down from `oxy-api-custom-apps`' `app_events` (custom-apps split
//! B3a), the part the other groups of that surface name. What needs the
//! org's OLTP store or Airhouse (the relay, the body read, retention's
//! sweep, the event log mirror, the table reader) stays in the surface: this
//! crate names neither.

pub mod deliveries;
pub mod envelope;
pub mod retire;
pub mod schema;
pub mod subscriptions;
pub mod table_cursors;

use crate::events::catalog::EventCatalog;
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DbErr};
use serde_json::Value;
use uuid::Uuid;

/// The events a build's manifest declares, each schema checked. Names the
/// event in the message, so a publish refused for a bad schema says which.
///
/// Each schema is at most `max_schema_bytes` serialized. The publish passes
/// the cap a function's schema has (`oxy_custom_apps::function_schema::
/// MAX_SCHEMA_BYTES`, which this crate cannot name: the two are siblings): a
/// schema is stored with every build, compiled for every publish of the
/// event, and compared with its revisions by the gate
/// ([`schema::incompatibilities`]), so every document those read is bounded.
pub fn declared_events(
    manifest: Option<&Value>,
    max_schema_bytes: usize,
) -> Result<EventCatalog, String> {
    let catalog = EventCatalog::from_manifest(manifest)?;
    for (name, decl) in &catalog.events {
        let size = serde_json::to_vec(&decl.schema).map_or(usize::MAX, |b| b.len());
        if size > max_schema_bytes {
            return Err(format!(
                "event `{name}`: its schema is {size} bytes; an event's schema may be at most \
                 {max_schema_bytes} bytes"
            ));
        }
        schema::check_schema(&decl.schema).map_err(|e| format!("event `{name}`: {e}"))?;
    }
    Ok(catalog)
}

/// Record the revision of every event the build declares (a schema already
/// stored is reused, a changed one becomes the next revision). Run for every
/// publish, in any environment: a revision is immutable and says nothing
/// about which environment serves it.
pub async fn record_revisions(
    db: &DatabaseConnection,
    app_id: Uuid,
    manifest: Option<&Value>,
) -> Result<(), DbErr> {
    // Checked at admission (`declared_events`); a manifest that fails it never gets here.
    let Ok(catalog) = EventCatalog::from_manifest(manifest) else {
        return Ok(());
    };
    for (name, decl) in &catalog.events {
        schema::revision_for(db, app_id, name, &decl.schema).await?;
    }
    Ok(())
}

/// Whether `environment` names one whose events are relayed: production,
/// staging or a sandbox. A name that is no environment has no store.
pub fn is_relayed(environment: &str) -> bool {
    AppEnvironment::parse(environment).is_some()
}

/// The cap the publish passes [`declared_events`]
/// (`oxy_custom_apps::function_schema::MAX_SCHEMA_BYTES`, 16 KiB), for this
/// crate's tests. It is that constant, so the two cannot drift apart: the
/// core is a dev-dependency here, never a normal one.
#[cfg(test)]
pub(crate) const TEST_MAX_SCHEMA_BYTES: usize = oxy_custom_apps::function_schema::MAX_SCHEMA_BYTES;

#[cfg(test)]
mod tests {
    use super::*;

    /// R40: an event's schema is held to the 16 KiB a function's schema is
    /// (`MAX_SCHEMA_BYTES`), at admission, naming the event: every schema
    /// comparison and validation then reads a bounded document.
    #[test]
    fn an_event_schema_over_the_size_cap_is_refused_at_admission() {
        const MAX_SCHEMA_BYTES: usize = TEST_MAX_SCHEMA_BYTES;
        let schema = |description_len: usize| serde_json::json!({"type":"object","description":"x".repeat(description_len)});
        let base = serde_json::to_vec(&schema(0)).unwrap().len();
        let manifest =
            |schema: Value| serde_json::json!({"events":{"order.placed":{"schema":schema}}});

        let at_cap = schema(MAX_SCHEMA_BYTES - base);
        assert_eq!(serde_json::to_vec(&at_cap).unwrap().len(), MAX_SCHEMA_BYTES);
        declared_events(Some(&manifest(at_cap)), MAX_SCHEMA_BYTES).expect("at the cap");

        let over = schema(MAX_SCHEMA_BYTES - base + 1);
        let error =
            declared_events(Some(&manifest(over)), MAX_SCHEMA_BYTES).expect_err("over the cap");
        assert_eq!(
            error,
            format!(
                "event `order.placed`: its schema is {} bytes; an event's schema may be at most \
                 {MAX_SCHEMA_BYTES} bytes",
                MAX_SCHEMA_BYTES + 1
            )
        );
    }

    #[test]
    fn only_an_environment_is_relayed() {
        for environment in ["production", "staging", "dev-a1b2c3"] {
            assert!(is_relayed(environment), "{environment}");
        }
        for nothing in ["Production", "dev-", "dev-UPPER", "", "nowhere"] {
            assert!(!is_relayed(nothing), "{nothing:?}");
        }
    }
}
