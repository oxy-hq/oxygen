//! The audit row of an inbound email's outcome. Ids, the outcome and its
//! reason only: never the sender, the subject or any of the message.

use entity::apps;
use oxy_custom_apps_runtime::mail_intake::MailOutcome;
use oxy_surface_core::audit::{self, ActorType, AuditEntry};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;

/// Who the row names: nobody in the platform sent the message.
const ACTOR: &str = "system:mail-in";

/// `app.mail.received`: one row per outcome that named an app. Best effort:
/// the message is already stored, queued or refused.
pub(super) async fn record(
    db: &DatabaseConnection,
    (app, environment): (&apps::Model, &AppEnvironment),
    outcome: &MailOutcome,
) {
    let mut entry = AuditEntry::new(ACTOR, "app.mail.received");
    entry.actor_type = ActorType::System;
    let entry = entry
        .org(app.org_id)
        .workspace(app.project_id)
        .target("custom_app", app.id.to_string(), app.slug.clone())
        .environment(environment.name())
        .metadata(metadata(outcome));
    audit::record_best_effort(db, entry).await;
}

/// What the row records of an outcome.
fn metadata(outcome: &MailOutcome) -> serde_json::Value {
    serde_json::json!({
        "outcome": outcome.label(),
        "mail_id": outcome.id(),
        "reason": outcome.reason(),
        "run_id": outcome.run_id(),
    })
}

#[cfg(test)]
mod tests {
    use oxy_custom_apps_runtime::mail_intake::HoldReason;

    use super::*;

    #[test]
    fn a_row_holds_ids_and_the_outcome_and_nothing_of_the_message() {
        let held = metadata(&MailOutcome::Held {
            id: "m_1".into(),
            reason: HoldReason::SenderNotAllowed,
        });
        assert_eq!(
            held,
            serde_json::json!({
                "outcome": "held", "mail_id": "m_1", "reason": "sender_not_allowed", "run_id": null
            })
        );
        let delivered = metadata(&MailOutcome::Delivered {
            id: "m_2".into(),
            run_id: "r_9".into(),
        });
        assert_eq!(delivered["run_id"], "r_9");
        assert_eq!(
            metadata(&MailOutcome::Paused)["mail_id"],
            serde_json::Value::Null
        );
    }
}
