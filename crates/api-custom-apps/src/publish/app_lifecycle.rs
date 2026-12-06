//! The saga's side of the console port (`oxy_surface_core::app_lifecycle::AppLifecycle`):
//! the partner console's publish and unpublish, and the staff console's moves
//! (custom-apps split C10a). Each method is the call its console made to the
//! saga directly before, with the same arguments; who records the audit row is
//! fixed per method, as each handler fixed it.

use async_trait::async_trait;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::{app_builds, apps};
use oxy_custom_apps::promotion::{AuditedBy, OverrideRequest};
use oxy_custom_apps::publisher::Publisher;
use oxy_surface_core::app_lifecycle::{
    AppLifecycle, AppOpError, ConsoleChecks, ConsoleMoved, PromoteRefusal,
};
use oxy_surface_core::audit::{AuditEntry, RequestActor};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::custom_apps_console_moves::{
    self as moves, promote_latest_one, publish_one, publish_one_asking, unpublish_one,
};
use crate::custom_apps_promote::MoveChecks;
use crate::custom_apps_promote::audit::{published_entry, unpublished_entry};

/// The console moves, with their steps run through `publisher` (domain CA3).
pub struct Lifecycle {
    pub publisher: Publisher,
}

/// `checks`, as the saga's own [`MoveChecks`] asks the gate: the override
/// rebuilt from its reason, its one field.
fn owned_override(checks: ConsoleChecks<'_>) -> Option<OverrideRequest> {
    checks.override_reason.map(|reason| OverrideRequest {
        reason: reason.to_string(),
    })
}

#[async_trait]
impl AppLifecycle for Lifecycle {
    async fn publish(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
    ) -> Result<apps::Model, Response> {
        publish_one((db, &self.publisher), app_id, actor, AuditedBy::Caller)
            .await
            .map_err(|e| PromoteRefusal::from(e).into_response())
    }

    async fn unpublish(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
    ) -> Result<apps::Model, StatusCode> {
        unpublish_one(db, app_id, actor, AuditedBy::Caller)
            .await
            .map_err(|e| e.status)
    }

    async fn make_live(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
        checks: ConsoleChecks<'_>,
    ) -> Result<apps::Model, AppOpError> {
        let override_checks = owned_override(checks);
        let checks = MoveChecks {
            override_checks: override_checks.as_ref(),
            publish_token: checks.publish_token,
        };
        publish_one_asking(
            (db, &self.publisher),
            app_id,
            actor,
            AuditedBy::Caller,
            checks,
        )
        .await
    }

    async fn batch_publish(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
        checks: ConsoleChecks<'_>,
    ) -> Result<apps::Model, AppOpError> {
        let override_checks = owned_override(checks);
        let checks = MoveChecks {
            override_checks: override_checks.as_ref(),
            publish_token: checks.publish_token,
        };
        publish_one_asking(
            (db, &self.publisher),
            app_id,
            actor,
            AuditedBy::Move,
            checks,
        )
        .await
    }

    async fn batch_promote_latest(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
        checks: ConsoleChecks<'_>,
    ) -> Result<apps::Model, AppOpError> {
        let override_checks = owned_override(checks);
        let checks = MoveChecks {
            override_checks: override_checks.as_ref(),
            publish_token: checks.publish_token,
        };
        promote_latest_one(
            (db, &self.publisher),
            app_id,
            actor,
            AuditedBy::Move,
            checks,
        )
        .await
    }

    async fn batch_unpublish(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
    ) -> Result<apps::Model, AppOpError> {
        unpublish_one(db, app_id, actor, AuditedBy::Move).await
    }

    async fn rollback(
        &self,
        db: &DatabaseConnection,
        actor: &RequestActor,
        target: (&apps::Model, &app_builds::Model),
        override_reason: Option<&str>,
    ) -> Result<ConsoleMoved, PromoteRefusal> {
        moves::rollback_one((db, &self.publisher), actor, target, override_reason).await
    }

    async fn record_rollback(
        &self,
        db: &DatabaseConnection,
        actor: &RequestActor,
        rolled_back: &ConsoleMoved,
        builds: (Uuid, Option<Uuid>),
    ) {
        moves::record_rollback(db, actor, rolled_back, builds).await
    }

    fn published_entry(&self, actor: &RequestActor, app: &apps::Model) -> AuditEntry {
        published_entry(actor, app)
    }

    fn unpublished_entry(&self, actor: &RequestActor, app: &apps::Model) -> AuditEntry {
        unpublished_entry(actor, app)
    }

    async fn by_publish_token(
        &self,
        db: &DatabaseConnection,
        entry: AuditEntry,
        token: (Uuid, Option<&str>),
        detail: serde_json::Value,
    ) -> AuditEntry {
        crate::custom_apps_publish_audit::by_publish_token(db, entry, token, detail).await
    }
}
