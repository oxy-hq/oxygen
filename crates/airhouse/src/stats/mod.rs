//! Read-only client for the numbers an Airhouse deployment reports about itself.
//!
//! Not the Admin API ([`crate::admin`]): these endpoints sit at the server root,
//! take no token, and change nothing. The control plane serves the per-tenant
//! reports (`/api/maintenance`, `/api/usage`, `/api/maintenance/history`,
//! `/api/compaction/events`); every process serves its own counters
//! (`/api/stats`, `/metrics`), which is how the data-plane pods are read
//! ([`data_planes`]).

pub mod data_planes;
pub mod prometheus;
pub mod types;

use std::time::Duration;

use serde::de::DeserializeOwned;

pub use types::{
    CompactionEvent, CompactionEvents, MaintenanceHistory, MaintenanceReport, MaintenanceRun,
    ProcessStats, TableUsage, TenantHealth, TenantReport, TenantUsage, UsageReport,
};

/// The two reports that open every tenant's catalog. Airhouse caches both and
/// bounds its own scan, so this only has to outlast a cold one.
const SCAN_TIMEOUT: Duration = Duration::from_secs(20);
/// Everything else is one query or an in-memory read.
const QUICK_TIMEOUT: Duration = Duration::from_secs(5);
/// The most history rows Airhouse returns for one request.
pub const MAX_HISTORY_ROWS: u32 = 500;

#[derive(Debug, thiserror::Error)]
pub enum StatsError {
    /// No answer: refused, unresolvable, or slower than the timeout.
    #[error("no answer from Airhouse: {0}")]
    Unreachable(String),
    /// Airhouse answered with a failure, and usually says why.
    #[error("Airhouse answered {status}: {reason}")]
    Status { status: u16, reason: String },
    #[error("could not read Airhouse's answer: {0}")]
    Decode(String),
}

/// One Airhouse process's HTTP port: the control plane, or one data-plane pod.
#[derive(Clone)]
pub struct StatsEndpoint {
    client: reqwest::Client,
    base_url: String,
}

impl StatsEndpoint {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            client: oxy_http::client(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }

    pub async fn maintenance(&self) -> Result<MaintenanceReport, StatsError> {
        self.get_json("/api/maintenance", SCAN_TIMEOUT).await
    }

    pub async fn usage(&self) -> Result<UsageReport, StatsError> {
        self.get_json("/api/usage", SCAN_TIMEOUT).await
    }

    pub async fn maintenance_history(&self) -> Result<MaintenanceHistory, StatsError> {
        let path = format!("/api/maintenance/history?limit={MAX_HISTORY_ROWS}");
        self.get_json(&path, QUICK_TIMEOUT).await
    }

    pub async fn compaction_events(&self) -> Result<CompactionEvents, StatsError> {
        self.get_json("/api/compaction/events", QUICK_TIMEOUT).await
    }

    pub async fn process_stats(&self) -> Result<ProcessStats, StatsError> {
        self.get_json("/api/stats", QUICK_TIMEOUT).await
    }

    /// The process's `/metrics`, as Prometheus text.
    pub async fn metrics_text(&self) -> Result<String, StatsError> {
        let resp = self.send("/metrics", QUICK_TIMEOUT).await?;
        resp.text()
            .await
            .map_err(|e| StatsError::Decode(e.to_string()))
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        timeout: Duration,
    ) -> Result<T, StatsError> {
        let resp = self.send(path, timeout).await?;
        resp.json::<T>()
            .await
            .map_err(|e| StatsError::Decode(e.to_string()))
    }

    async fn send(&self, path: &str, timeout: Duration) -> Result<reqwest::Response, StatsError> {
        let url = format!("{}{path}", self.base_url);
        let resp = self
            .client
            .get(url)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| StatsError::Unreachable(e.without_url().to_string()))?;
        if resp.status().is_success() {
            return Ok(resp);
        }
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        Err(StatsError::Status {
            status,
            reason: failure_reason(&body),
        })
    }
}

/// Airhouse's failures are `{"available": false, "reason": "..."}`. Anything
/// else is passed on cut short, so an HTML error page does not fill the screen.
fn failure_reason(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("reason")?.as_str().map(str::to_string))
        .unwrap_or_else(|| body.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn serve(route: &str, body: serde_json::Value) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        server
    }

    /// The keys are Airhouse's own (`compaction/report.rs`, `health.rs`). A tenant
    /// that could not be scanned carries `error` and no `health`.
    #[tokio::test]
    async fn reads_the_maintenance_report() {
        let server = serve(
            "/api/maintenance",
            serde_json::json!({
                "generated_at_unix": 1_796_000_000u64,
                "tenants_total": 2, "tenants_scanned": 1, "tenants_failed": 1,
                "tier": "critical", "totals_partial": true,
                "live_files": 32765, "backlog_files": 14000,
                "tenants": [
                    { "tenant": "broken", "error": "scan timed out", "scan_ms": 10000 },
                    { "tenant": "pokehouse", "scan_ms": 812, "health": {
                        "live_files": 32765, "small_files": 30100, "backlog_files": 14000,
                        "unplannable_small_files": 18700, "snapshot_depth": 9120,
                        "reasons": ["snapshot depth 9120"], "tier": "critical", "tables": [] } }
                ]
            }),
        )
        .await;
        let report = StatsEndpoint::new(server.uri())
            .maintenance()
            .await
            .unwrap();
        assert_eq!(report.tier, "critical");
        assert!(report.totals_partial);
        assert_eq!(report.tenants[0].error.as_deref(), Some("scan timed out"));
        assert!(report.tenants[0].health.is_none());
        let health = report.tenants[1].health.as_ref().unwrap();
        assert_eq!(health.unplannable_small_files, 18_700);
        assert_eq!(health.snapshot_depth, Some(9120));
    }

    #[tokio::test]
    async fn reads_usage_with_a_tenant_that_failed_inline() {
        let server = serve(
            "/api/usage",
            serde_json::json!({ "available": true, "tenants": [
                { "tenant": "broken", "error": "connect: refused" },
                { "tenant": "pokehouse", "tables_total": 1, "live_files": 40, "rows": 1200,
                  "bytes": 4096, "writes_24h": 22, "tables_upserting": 1, "tables": [
                    { "table_id": 7, "table_name": "orders", "schema_name": "toast_pos",
                      "live_files": 40, "rows": 1200, "bytes": 4096, "snapshots_24h": 22,
                      "delete_files": 3, "avg_file_bytes": 102, "last_write_unix": 1_796_000_000 } ] }
            ]}),
        )
        .await;
        let usage = StatsEndpoint::new(server.uri()).usage().await.unwrap();
        assert_eq!(usage.tenants[0].error.as_deref(), Some("connect: refused"));
        assert_eq!(usage.tenants[1].writes_24h, 22);
        assert_eq!(usage.tenants[1].tables[0].schema_name, "toast_pos");
    }

    #[tokio::test]
    async fn asks_for_the_longest_history_airhouse_gives() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/maintenance/history"))
            .and(query_param("limit", "500"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "available": true, "runs": [{
                    "tenant": "pokehouse", "started_at": "2026-12-03T17:30:04Z",
                    "duration_ms": 496000, "units_planned": 0, "units_committed": 0,
                    "files_eliminated": 0, "backlog_files_before": 14000,
                    "backlog_files_after": 14000, "stop_reason": "Stalled", "dry_run": false }]
            })))
            .mount(&server)
            .await;
        let history = StatsEndpoint::new(server.uri())
            .maintenance_history()
            .await
            .unwrap();
        assert_eq!(history.runs[0].stop_reason, "Stalled");
        assert_eq!(history.runs[0].files_eliminated, 0);
    }

    /// A data-plane pod has no control-plane database and says so with a 503.
    /// The reason it gives is what the page shows.
    #[tokio::test]
    async fn a_failure_carries_airhouses_own_reason() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/compaction/events"))
            .respond_with(ResponseTemplate::new(503).set_body_json(
                serde_json::json!({ "available": false, "reason": "no control-plane database" }),
            ))
            .mount(&server)
            .await;
        let err = StatsEndpoint::new(server.uri())
            .compaction_events()
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "Airhouse answered 503: no control-plane database"
        );
    }

    #[tokio::test]
    async fn nothing_listening_is_unreachable() {
        let err = StatsEndpoint::new("http://127.0.0.1:1")
            .process_stats()
            .await
            .unwrap_err();
        assert!(matches!(err, StatsError::Unreachable(_)), "{err}");
    }
}
