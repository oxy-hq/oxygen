//! The audit entries a custom app's writes and held calls are recorded as,
//! with the actor each row names: the invocation's verified user, the platform
//! acting for the app (`system:app:<slug>`), or the app's service account.
//!
//! Up from `oxy_custom_apps::write_record` (depth D5), which keeps the
//! runtime-free shape of a write (`WriteRecord`): these builders name
//! app-core's `AuditEntry`, and `oxy-custom-apps` no longer depends on
//! app-core. The function host (`custom_apps_functions::data_audit`), the
//! platform-action audit and the staging held log (`staging_held`) call them.

use oxy_custom_apps::write_record::WriteRecord;
use oxy_surface_core::audit::{ActorType, AuditEntry};
use uuid::Uuid;

/// A row's actor: the verified user (`audit_events.actor_user_id`), or the
/// platform acting for the app (`system:app:<slug>`) when no human called.
pub fn actor_entry(
    action: &'static str,
    user: Option<(Uuid, Option<&str>)>,
    app_slug: &str,
) -> AuditEntry {
    match user {
        Some((uid, email)) => AuditEntry::new(email.unwrap_or("unknown").to_string(), action)
            .actor(uid, ActorType::User),
        None => {
            let mut e = AuditEntry::new(format!("system:app:{app_slug}"), action);
            e.actor_type = ActorType::System;
            e
        }
    }
}

/// The row a platform action an org admin approved for an app writes
/// (`ctx.frontline.*`, `ctx.sourceUploads.*`): the app's service account acted,
/// with the app's credential, so `api_key` as for any token. The caller adds the
/// org, the target, and the app, invocation and person in the metadata.
pub fn app_action_entry(action: &'static str, account_user_id: Uuid, app_slug: &str) -> AuditEntry {
    AuditEntry::new(format!("app:{app_slug}"), action).actor(account_user_id, ActorType::ApiKey)
}

/// The row's target: its first write's table.
pub fn with_first_target(e: AuditEntry, writes: &[WriteRecord]) -> AuditEntry {
    match writes.first() {
        Some(w) => e.target(
            format!("{}.table", w.plane),
            w.target(),
            format!("{} {}", w.verb, w.target()),
        ),
        None => e,
    }
}
