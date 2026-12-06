//! The adapter of the publish saga's `EventGate` port
//! (`oxy_custom_apps::publisher`, custom-apps split B7): forwards to
//! [`gate::check`], which every production move and a promote's dry run
//! called directly before, unchanged. The port's scope and report are the
//! core's; this maps them onto the gate's own, field for field. `oxy-server`
//! builds the `Publisher` from it at the seam
//! (`custom_apps_seams::custom_apps_publisher`).

use async_trait::async_trait;
use entity::{app_builds, apps};
use oxy_custom_apps::publisher::{EventGate, GateReport, GateScope};
use sea_orm::{DatabaseConnection, DbErr};

use super::gate;

/// The listeners the app's production and other environments subscribe
/// (`app_events::gate`).
pub struct ListenerEventGate;

#[async_trait]
impl EventGate for ListenerEventGate {
    async fn check(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        target: &app_builds::Model,
        scope: GateScope,
    ) -> Result<GateReport, DbErr> {
        let scope = match scope {
            GateScope::Ship { break_listeners } => gate::GateScope::Ship { break_listeners },
            GateScope::Rollback => gate::GateScope::Rollback,
        };
        let gate::GateReport { refusals, warnings } = gate::check(db, app, target, scope).await?;
        Ok(GateReport { refusals, warnings })
    }
}
