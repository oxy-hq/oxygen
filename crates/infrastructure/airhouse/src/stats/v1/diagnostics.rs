//! The diagnosis switch: structured engine logs for one tenant, for a bounded time.
//!
//! `GET /api/v1/diagnostics/{tenant}`, `POST` (with `{minutes?}`) and `DELETE` on
//! **one data-plane pod**. A tenant lives on the pods that hold an instance of it, so
//! a reader asks every pod and each answers for itself. The pod answers:
//!
//! | answer | meaning |
//! |---|---|
//! | 200 `{tenant, active, until, remaining_seconds, types, ...}` | the switch's state on this pod |
//! | 404 with an error code | the tenant has no instance on this pod |
//! | 404/405 with no error code | a build without the route |
//! | 403 (POST, DELETE) | the pod has no `AIRHOUSE_MONITORING_TOKEN`: writes fail closed |
//! | 401 | the bearer is wrong |
//! | 503 | a control-role pod: nothing to switch |
//! | 400 | `minutes` outside 1 to 30, or an unknown type |
//!
//! [`diagnosis_refusal`] reads that table once, so the staff route and its tests share it.
//! The logs themselves go to the engine's own log on target `airhouse::diagnostics`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::figures::lenient_count;
use super::{Enveloped, QUICK_TIMEOUT, StatsEndpoint, StatsError, encode};

/// The most minutes the engine accepts, and what it uses with none named.
pub const DIAGNOSIS_MAX_MINUTES: u32 = 30;
pub const DIAGNOSIS_DEFAULT_MINUTES: u32 = 5;

/// A list of names, or empty when it is anything else.
fn lenient_names<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Array(items)) => items
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    })
}

fn lenient_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::String(s)) => Some(s),
        _ => None,
    })
}

/// What one pod says about a tenant's diagnosis switch. A figure it does not send
/// is absent, never `0`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiagnosisBody {
    pub tenant: String,
    pub active: bool,
    #[serde(deserialize_with = "lenient_names")]
    pub types: Vec<String>,
    #[serde(deserialize_with = "lenient_text")]
    pub started_at: Option<String>,
    /// When the switch turns itself off.
    #[serde(deserialize_with = "lenient_text")]
    pub until: Option<String>,
    #[serde(deserialize_with = "lenient_count")]
    pub remaining_seconds: Option<u64>,
    #[serde(deserialize_with = "lenient_count")]
    pub entries_emitted: Option<u64>,
    #[serde(deserialize_with = "lenient_count")]
    pub entries_dropped: Option<u64>,
}

/// Why a pod did not take or report a diagnosis switch, from the way it answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiagnosisRefusal {
    /// The tenant has no instance on this pod: idle, or on another pod.
    NoInstance,
    /// The pod has no such route: an Airhouse that predates the switch.
    NoRoute,
    /// The pod has no monitoring token, so it refuses every write.
    NoToken,
    /// The pod rejected Oxy's monitoring token.
    TokenRejected,
    /// The pod is a control-plane pod, or not able to serve this now.
    NotAvailable,
    /// The pod refused the request itself (minutes out of range, unknown type).
    BadRequest,
    /// The pod did not answer, or answered something unreadable.
    Unreachable,
    /// Any other failure the pod reported.
    Other,
}

/// Which refusal an error is. Total: every error is exactly one.
pub fn diagnosis_refusal(err: &StatsError) -> DiagnosisRefusal {
    match err {
        StatsError::Unreachable(_) | StatsError::Decode(_) => DiagnosisRefusal::Unreachable,
        StatsError::Status { status: 404, .. } if super::is_unknown_tenant(err) => {
            DiagnosisRefusal::NoInstance
        }
        StatsError::Status { status: 404, .. } | StatsError::Status { status: 405, .. } => {
            DiagnosisRefusal::NoRoute
        }
        StatsError::Status { status: 403, .. } => DiagnosisRefusal::NoToken,
        StatsError::Status { status: 401, .. } => DiagnosisRefusal::TokenRejected,
        StatsError::Status { status: 503, .. } => DiagnosisRefusal::NotAvailable,
        StatsError::Status { status: 400, .. } => DiagnosisRefusal::BadRequest,
        StatsError::Status { .. } => DiagnosisRefusal::Other,
    }
}

impl StatsEndpoint {
    fn diagnosis_path(tenant: &str) -> String {
        format!("/api/v1/diagnostics/{}", encode(tenant))
    }

    /// Whether the switch is on for `tenant` on this pod.
    pub async fn v1_diagnosis(&self, tenant: &str) -> Result<Enveloped<DiagnosisBody>, StatsError> {
        let resp = self
            .send(
                &Self::diagnosis_path(tenant),
                QUICK_TIMEOUT,
                self.monitoring_token.as_deref(),
            )
            .await?;
        Self::decode(resp).await
    }

    /// Switch it on for `minutes` (the pod's default with `None`). A second call
    /// restarts the clock.
    pub async fn v1_diagnosis_on(
        &self,
        tenant: &str,
        minutes: Option<u32>,
    ) -> Result<Enveloped<DiagnosisBody>, StatsError> {
        let body = match minutes {
            Some(m) => serde_json::json!({ "minutes": m }),
            None => serde_json::json!({}),
        };
        let resp = self
            .send_body(
                reqwest::Method::POST,
                &Self::diagnosis_path(tenant),
                QUICK_TIMEOUT,
                self.monitoring_token.as_deref(),
                Some(&body),
            )
            .await?;
        Self::decode(resp).await
    }

    /// Switch it off. Idempotent on the pod.
    pub async fn v1_diagnosis_off(
        &self,
        tenant: &str,
    ) -> Result<Enveloped<DiagnosisBody>, StatsError> {
        let resp = self
            .send_as(
                reqwest::Method::DELETE,
                &Self::diagnosis_path(tenant),
                QUICK_TIMEOUT,
                self.monitoring_token.as_deref(),
            )
            .await?;
        Self::decode(resp).await
    }
}

#[cfg(test)]
mod tests;
