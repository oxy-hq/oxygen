//! Client for Airhouse's versioned monitoring API (`/api/v1/...`).
//!
//! The control plane serves the fleet, tenant and maintenance reports; each
//! data-plane pod serves its own counters, activity and statement statistics.
//! A process too old to have the API answers 404 to [`StatsEndpoint::v1_index`]
//! (`StatsError::Status { status: 404, .. }`), which is how a reader tells
//! "older Airhouse" from "Airhouse is down".
//!
//! Every answer starts with the same envelope fields and ignores fields it
//! does not know, so a newer Airhouse does not break this reader.
//!
//! An Airhouse that sets `AIRHOUSE_MONITORING_TOKEN` answers 401 to a request
//! without it. Oxy sends the token it has under the same name; an Airhouse that
//! sets none ignores the header, so Oxy can be given the token first.

pub mod cancel;
pub mod diagnostics;
pub mod figures;
pub mod fleet;
pub mod pod;

use std::time::Duration;

use serde::Deserialize;

pub use cancel::*;
pub use diagnostics::*;
pub use figures::CostFigures;
pub use fleet::*;
pub use pod::*;

use super::{QUICK_TIMEOUT, SCAN_TIMEOUT, StatsEndpoint, StatsError};

pub const AIRHOUSE_MONITORING_TOKEN_VAR: &str = "AIRHOUSE_MONITORING_TOKEN";

/// The bearer for `/api/v1`, when the deployment has one. Empty counts as unset.
pub(super) fn monitoring_token_from_env() -> Option<String> {
    monitoring_token(std::env::var(AIRHOUSE_MONITORING_TOKEN_VAR).ok())
}

/// The token a raw variable value stands for: trimmed, and none when blank.
fn monitoring_token(raw: Option<String>) -> Option<String> {
    raw.map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// The fields every v1 success body starts with.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Envelope {
    pub api: Option<String>,
    pub generated_at: Option<String>,
    /// The answering pod's `HOSTNAME`.
    pub pod: Option<String>,
    /// `all`, `control` or `data`.
    pub role: Option<String>,
    pub version: Option<String>,
}

/// A v1 body: the envelope and the endpoint's own fields, side by side.
#[derive(Debug, Clone, Deserialize)]
pub struct Enveloped<T> {
    #[serde(flatten)]
    pub envelope: Envelope,
    #[serde(flatten)]
    pub body: T,
}

/// Which finished statements `GET /api/v1/queries` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryKind {
    Slow,
    Failed,
    Recent,
}

impl QueryKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Slow => "slow",
            Self::Failed => "failed",
            Self::Recent => "recent",
        }
    }
}

/// How `GET /api/v1/statements` orders its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementOrder {
    TotalTime,
    Calls,
    MaxTime,
    Errors,
}

impl StatementOrder {
    fn as_str(self) -> &'static str {
        match self {
            Self::TotalTime => "total_time",
            Self::Calls => "calls",
            Self::MaxTime => "max_time",
            Self::Errors => "errors",
        }
    }
}

/// Percent-encodes everything but unreserved characters, so a tenant id cannot
/// change the path or the query it is put in.
fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl StatsEndpoint {
    async fn v1<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        timeout: Duration,
    ) -> Result<Enveloped<T>, StatsError> {
        let resp = self
            .send(path, timeout, self.monitoring_token.as_deref())
            .await?;
        Self::decode(resp).await
    }

    /// `GET /api/v1`: 404 on an Airhouse without the monitoring API.
    pub async fn v1_index(&self) -> Result<Enveloped<IndexBody>, StatsError> {
        self.v1("/api/v1", QUICK_TIMEOUT).await
    }

    pub async fn v1_fleet(&self) -> Result<Enveloped<FleetBody>, StatsError> {
        self.v1("/api/v1/fleet", SCAN_TIMEOUT).await
    }

    pub async fn v1_tenants(&self) -> Result<Enveloped<TenantsBody>, StatsError> {
        self.v1("/api/v1/tenants", SCAN_TIMEOUT).await
    }

    /// 404 for a tenant Airhouse does not have.
    pub async fn v1_tenant(&self, tenant: &str) -> Result<Enveloped<TenantBody>, StatsError> {
        let path = format!("/api/v1/tenants/{}", encode(tenant));
        self.v1(&path, SCAN_TIMEOUT).await
    }

    pub async fn v1_maintenance_runs(&self, limit: u32) -> Result<Enveloped<RunsBody>, StatsError> {
        let path = format!("/api/v1/maintenance/runs?limit={limit}");
        self.v1(&path, QUICK_TIMEOUT).await
    }

    pub async fn v1_maintenance_events(&self) -> Result<Enveloped<EventsBody>, StatsError> {
        self.v1("/api/v1/maintenance/events", QUICK_TIMEOUT).await
    }

    /// 503 with code `history_disabled` when Airhouse's sampler is off.
    pub async fn v1_fleet_history(&self, days: u32) -> Result<Enveloped<HistoryBody>, StatsError> {
        let path = format!("/api/v1/fleet/history?days={days}");
        self.v1(&path, QUICK_TIMEOUT).await
    }

    pub async fn v1_tenant_history(
        &self,
        tenant: &str,
        days: u32,
    ) -> Result<Enveloped<HistoryBody>, StatsError> {
        let path = format!("/api/v1/tenants/{}/history?days={days}", encode(tenant));
        self.v1(&path, QUICK_TIMEOUT).await
    }

    pub async fn v1_pod(&self) -> Result<Enveloped<PodBody>, StatsError> {
        self.v1("/api/v1/pod", QUICK_TIMEOUT).await
    }

    pub async fn v1_pod_tenants(&self) -> Result<Enveloped<PodTenantsBody>, StatsError> {
        self.v1("/api/v1/pod/tenants", QUICK_TIMEOUT).await
    }

    pub async fn v1_activity(&self) -> Result<Enveloped<ActivityBody>, StatsError> {
        self.v1("/api/v1/activity", QUICK_TIMEOUT).await
    }

    pub async fn v1_queries(
        &self,
        kind: QueryKind,
        tenant: Option<&str>,
        limit: u32,
    ) -> Result<Enveloped<QueriesBody>, StatsError> {
        let mut path = format!("/api/v1/queries?kind={}&limit={limit}", kind.as_str());
        if let Some(tenant) = tenant {
            path.push_str(&format!("&tenant={}", encode(tenant)));
        }
        self.v1(&path, QUICK_TIMEOUT).await
    }

    pub async fn v1_statements(
        &self,
        tenant: Option<&str>,
        order: StatementOrder,
        limit: u32,
    ) -> Result<Enveloped<StatementsBody>, StatsError> {
        let mut path = format!("/api/v1/statements?order={}&limit={limit}", order.as_str());
        if let Some(tenant) = tenant {
            path.push_str(&format!("&tenant={}", encode(tenant)));
        }
        self.v1(&path, QUICK_TIMEOUT).await
    }
}

/// True for the answer of an Airhouse process that has no such route (a
/// build older than the monitoring API). A v1 route that answers 404 for a
/// tenant it does not have carries the code `not_found`; that is
/// [`is_unknown_tenant`], not this.
pub fn is_no_such_route(err: &StatsError) -> bool {
    matches!(err, StatsError::Status { status: 404, .. }) && !is_unknown_tenant(err)
}

/// True when a v1 route answered that Airhouse has no such tenant.
pub fn is_unknown_tenant(err: &StatsError) -> bool {
    matches!(err, StatsError::Status { status: 404, code: Some(c), .. } if c == "not_found")
}

#[cfg(test)]
mod tests;
