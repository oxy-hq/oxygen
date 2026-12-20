//! `POST /api/v1/activity/{query_id}/cancel?tenant=<id>`: ask the pod that runs
//! a statement to cancel it.
//!
//! The one write in the monitoring API, and it goes to a **data-plane pod**,
//! not the control plane: only the pod that runs a statement can signal it.
//! The pod answers:
//!
//! | answer | meaning |
//! |---|---|
//! | 200 `{query_id, tenant, state, cancelled: true}` | the signal was delivered; a statement that finished first completes normally |
//! | 404 with an error code | unknown id on this pod, or the id belongs to another tenant |
//! | 403 | the pod has no `AIRHOUSE_MONITORING_TOKEN`: cancel fails closed (the reads stay open) |
//! | 401 | the bearer is wrong |
//! | 503 | a control-role pod, which runs no statements |
//! | 404/405 with no error code | a build without the route |
//!
//! [`refusal`] reads that table once, so the staff route and its tests share it.

use serde::Deserialize;

use super::{Enveloped, QUICK_TIMEOUT, StatsEndpoint, StatsError, encode};

/// What the pod says it did.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CancelBody {
    pub query_id: String,
    pub tenant: String,
    /// The statement's state when the signal was delivered.
    pub state: String,
    pub cancelled: bool,
}

/// Why a pod did not cancel, from the way it answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CancelRefusal {
    /// This pod no longer runs the statement (finished, or never here).
    NotRunning,
    /// The pod has no monitoring token, so it refuses every cancel.
    CancelOff,
    /// The pod rejected Oxy's monitoring token.
    TokenRejected,
    /// The pod is a control-plane pod: it runs no statements.
    ControlPod,
    /// The pod has no such route: an Airhouse that predates cancel.
    NoRoute,
    /// The pod did not answer, or answered something unreadable.
    Unreachable,
    /// Any other failure the pod reported.
    Other,
}

/// Which refusal an error is. Total: every error is exactly one.
pub fn refusal(err: &StatsError) -> CancelRefusal {
    match err {
        StatsError::Unreachable(_) | StatsError::Decode(_) => CancelRefusal::Unreachable,
        StatsError::Status {
            status: 404, code, ..
        } => {
            // A v1 answer for an unknown id carries an error code; a build
            // without the route answers with none.
            if code.is_some() {
                CancelRefusal::NotRunning
            } else {
                CancelRefusal::NoRoute
            }
        }
        StatsError::Status { status: 405, .. } => CancelRefusal::NoRoute,
        StatsError::Status { status: 403, .. } => CancelRefusal::CancelOff,
        StatsError::Status { status: 401, .. } => CancelRefusal::TokenRejected,
        StatsError::Status { status: 503, .. } => CancelRefusal::ControlPod,
        StatsError::Status { .. } => CancelRefusal::Other,
    }
}

impl StatsEndpoint {
    /// Ask this pod to cancel `query_id`, which must belong to `tenant`.
    pub async fn v1_cancel_statement(
        &self,
        query_id: &str,
        tenant: &str,
    ) -> Result<Enveloped<CancelBody>, StatsError> {
        let path = format!(
            "/api/v1/activity/{}/cancel?tenant={}",
            encode(query_id),
            encode(tenant)
        );
        let resp = self
            .send_as(
                reqwest::Method::POST,
                &path,
                QUICK_TIMEOUT,
                self.monitoring_token.as_deref(),
            )
            .await?;
        Self::decode(resp).await
    }
}

#[cfg(test)]
mod tests;
