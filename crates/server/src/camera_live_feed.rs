//! Camera domain events onto the world-model live feed.
//!
//! `oxy-cameras` cannot depend on the feed, so it emits through a process-wide
//! sink (`service::events::set_sink`), its own port. This module is that sink's
//! adapter, registered once at boot by [`background`]. It lives at the
//! composition root because it joins two domains: the world-model surface no
//! longer names the cameras core (domain backlog, `oxy-api-world-model ->
//! oxy-cameras`). The events land as rows like every other publish
//! (`oxy_world_model::live_feed`), so the compliance ingest on a serve replica
//! reaches a viewer on any pod.

use chrono::Utc;
use oxy_cameras::service::events::CameraDomainEvent;
use oxy_world_model::live_feed::{CameraHealthEvent, ComplianceEvent, WorldModelEvent, publish};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::router::BackgroundSeam;

/// Registers the bridge on every serve process, as `world_model_live_feed`
/// did before this moved here. Chained right before
/// `oxy_api_world_model::background()`, so the sink is set before the feed's
/// tailer starts, the order that one seam gave.
pub(crate) fn background() -> Vec<BackgroundSeam> {
    vec![BackgroundSeam {
        name: "camera_live_feed_bridge",
        start: |deps| {
            // Bridge camera domain events (compliance ingest, health
            // transitions) onto the feed, appending through the boot's
            // platform database.
            let db = deps.db.clone();
            oxy_cameras::service::events::set_sink(Box::new(move |workspace_id, event| {
                publish_camera_domain_event(&db, workspace_id, event)
            }));
            None
        },
    }]
}

/// Bridges `oxy_cameras` domain events onto the bus. Registered once at
/// startup ([`background`]) via the cameras crate's `service::events` sink.
fn publish_camera_domain_event(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    event: CameraDomainEvent,
) {
    let event = match event {
        CameraDomainEvent::ComplianceReport {
            camera_id,
            report_id,
            violation,
            missing_items,
            confidence,
            segment_start,
            segment_end,
        } => WorldModelEvent::Compliance(ComplianceEvent {
            kind: if violation {
                "compliance_violation"
            } else {
                "compliance_report"
            },
            camera_id: camera_id.to_string(),
            report_id: report_id.to_string(),
            violation,
            missing_items,
            confidence,
            segment_start,
            segment_end,
            ts: Utc::now(),
        }),
        CameraDomainEvent::HealthTransition {
            camera_id,
            from,
            to,
            reason,
        } => WorldModelEvent::Health(CameraHealthEvent {
            kind: "camera_health",
            camera_id: camera_id.to_string(),
            from,
            to,
            reason,
            ts: Utc::now(),
        }),
    };
    publish(db, workspace_id, event);
}
