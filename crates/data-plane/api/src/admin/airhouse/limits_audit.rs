//! The audit row of `PUT /admin/workspaces/{id}/airhouse/limits`.
//!
//! Built here, apart from the handler, so what it records is tested without a
//! database. On success: the tenant, the override that was replaced and the one
//! now in force. On failure: what was asked for and why it did not land, because
//! the next question is whether the old limits still hold.

use ::airhouse::admin::limits::LimitOverrides;
use axum::http::StatusCode;
use oxy_surface_core::audit::{AuditEntry, RequestActor};
use uuid::Uuid;

use super::inner::LimitsChange;

/// The action name an operator filters `/admin/audit` by.
pub(super) const ACTION: &str = "airhouse.limits_set";

pub(super) fn limits_entry(
    user: &RequestActor,
    workspace_id: Uuid,
    org_id: Option<Uuid>,
    requested: &LimitOverrides,
    out: &Result<LimitsChange, (StatusCode, String)>,
) -> AuditEntry {
    let entry = AuditEntry::for_request(user, ACTION).workspace(workspace_id);
    let entry = match out {
        Ok(change) => entry
            .target(
                "airhouse_limits",
                workspace_id.to_string(),
                change.now.tenant.clone(),
            )
            .metadata(serde_json::json!({
                "tenant": change.now.tenant,
                "old": change.previous,
                "new": change.now.overrides,
            })),
        Err((status, why)) => entry
            .target("airhouse_limits", workspace_id.to_string(), String::new())
            .metadata(serde_json::json!({ "requested": requested }))
            .failure(format!("{status}: {why}")),
    };
    match org_id {
        Some(org) => entry.org(org),
        None => entry,
    }
}

#[cfg(test)]
mod tests;
