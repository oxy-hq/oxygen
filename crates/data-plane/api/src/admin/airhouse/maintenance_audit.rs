//! The audit rows of pausing, resuming and moving up a tenant's maintenance.
//!
//! Built here, apart from the handlers, so what they record is tested without a
//! database. A pause records its reason and end; on failure the row says what was
//! asked and why it did not land, because the next question is whether
//! maintenance is still paused.

use axum::http::StatusCode;
use oxy_surface_core::audit::{AuditEntry, RequestActor};
use uuid::Uuid;

use ::airhouse::admin::maintenance::TenantMaintenance;

use super::inner::MaintenanceBody;

pub(super) const ACTION_PAUSED: &str = "airhouse.maintenance_paused";
pub(super) const ACTION_RESUMED: &str = "airhouse.maintenance_resumed";
pub(super) const ACTION_RUN: &str = "airhouse.maintenance_run_requested";

/// What the staff member asked for.
#[derive(Debug, Clone)]
pub(super) enum Intent {
    Pause(MaintenanceBody),
    Resume,
    Run,
}

impl Intent {
    pub(super) fn of(body: &MaintenanceBody) -> Self {
        if body.paused {
            Intent::Pause(body.clone())
        } else {
            Intent::Resume
        }
    }

    fn action(&self) -> &'static str {
        match self {
            Intent::Pause(_) => ACTION_PAUSED,
            Intent::Resume => ACTION_RESUMED,
            Intent::Run => ACTION_RUN,
        }
    }

    fn requested(&self) -> serde_json::Value {
        match self {
            Intent::Pause(b) => serde_json::json!({
                "reason": b.reason,
                "paused_until": b.paused_until,
            }),
            Intent::Resume | Intent::Run => serde_json::json!({}),
        }
    }
}

pub(super) fn maintenance_entry(
    user: &RequestActor,
    workspace_id: Uuid,
    org_id: Option<Uuid>,
    intent: &Intent,
    out: &Result<TenantMaintenance, (StatusCode, String)>,
) -> AuditEntry {
    let entry = AuditEntry::for_request(user, intent.action()).workspace(workspace_id);
    let tenant = out.as_ref().map(|s| s.tenant.clone()).unwrap_or_default();
    let entry = entry.target("airhouse_maintenance", workspace_id.to_string(), tenant);
    let entry = match out {
        Ok(state) => entry.metadata(serde_json::json!({
            "tenant": state.tenant,
            "paused": state.paused,
            "reason": state.reason,
            "paused_until": state.paused_until,
            "run_requested_at": state.run_requested_at,
        })),
        Err((status, why)) => entry
            .metadata(serde_json::json!({ "requested": intent.requested() }))
            .failure(format!("{status}: {why}")),
    };
    match org_id {
        Some(org) => entry.org(org),
        None => entry,
    }
}

#[cfg(test)]
mod tests;
