//! The audit rows of switching a tenant's diagnosis logs on and off.
//!
//! Built here, apart from the handler, so what they record is tested without a
//! database. Both record the tenant, what was asked for, and what every pod said:
//! turning on structured engine logs is a change to what the engine writes about a
//! tenant, and the question afterwards is which pods took it.
//!
//! A row is a success only when the engine took the intent: `on` when some pod has the
//! switch on, `off` when some pod answered that it is off. Anything else (an engine
//! too old, no token, an idle tenant, a pod down) is a failure with the state as the
//! reason, because the operator who reads the row next wants to know whether logs are
//! being written.

use axum::http::StatusCode;
use oxy_surface_core::audit::{AuditEntry, RequestActor};
use uuid::Uuid;

use super::inner::{Diagnosis, DiagnosisState};

pub(super) const ACTION_ON: &str = "airhouse.diagnosis_on";
pub(super) const ACTION_OFF: &str = "airhouse.diagnosis_off";

/// What the staff member asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    /// `minutes` as sent, `None` for the engine's default.
    On {
        minutes: Option<i64>,
    },
    Off,
}

impl Intent {
    fn action(self) -> &'static str {
        match self {
            Intent::On { .. } => ACTION_ON,
            Intent::Off => ACTION_OFF,
        }
    }

    fn wanted(self) -> DiagnosisState {
        match self {
            Intent::On { .. } => DiagnosisState::On,
            Intent::Off => DiagnosisState::Off,
        }
    }

    fn minutes(self) -> Option<i64> {
        match self {
            Intent::On { minutes } => minutes,
            Intent::Off => None,
        }
    }
}

pub(super) fn diagnosis_entry(
    user: &RequestActor,
    workspace_id: Uuid,
    org_id: Option<Uuid>,
    intent: Intent,
    out: &Result<Diagnosis, (StatusCode, String)>,
) -> AuditEntry {
    let entry = AuditEntry::for_request(user, intent.action()).workspace(workspace_id);
    let entry = match out {
        Ok(d) => {
            let pods: Vec<_> = d
                .pods
                .iter()
                .map(|p| serde_json::json!({ "pod": p.pod, "outcome": p.outcome }))
                .collect();
            let entry = entry
                .target(
                    "airhouse_diagnosis",
                    workspace_id.to_string(),
                    d.tenant.clone(),
                )
                .metadata(serde_json::json!({
                    "tenant": d.tenant,
                    "minutes": intent.minutes(),
                    "state": d.state,
                    "until": d.until,
                    "pods": pods,
                }));
            if d.state == intent.wanted() {
                entry
            } else {
                entry.failure(format!("the engine answered {}", state_word(d.state)))
            }
        }
        Err((status, why)) => entry
            .target(
                "airhouse_diagnosis",
                workspace_id.to_string(),
                String::new(),
            )
            .metadata(serde_json::json!({ "requested_minutes": intent.minutes() }))
            .failure(format!("{status}: {why}")),
    };
    match org_id {
        Some(org) => entry.org(org),
        None => entry,
    }
}

fn state_word(s: DiagnosisState) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
