//! [`OxyMonitoring`]: this domain's implementation of the monitoring ports
//! (`oxy_airlayer_compat::monitoring::MonitoringAdapters`, depth E9d).
//!
//! The workspace runtime hands these out from its `RuntimeHost`, so it needs no
//! dependency on this crate: the anomaly store is [`OxyAnomalyStore`], and the
//! scheduled scan is the orchestration that lived in the runtime's
//! `project_ctx::monitor_scan` until E9d. The runtime still decides whether a
//! context may write (the preview hold) and where its `.monitor.yml` is.

use std::sync::Arc;

use oxy_airlayer_compat::MetricTreeRunner;
use oxy_airlayer_compat::anomaly_store::AnomalyStore;
use oxy_airlayer_compat::monitoring::{MonitorConfigAt, MonitoringAdapters, ScanRequest};
use sea_orm::DatabaseConnection;

use crate::config::{Granularity, default_config_path};
use crate::notify::DeliveryQueue;
use crate::store::OxyAnomalyStore;

/// The monitoring ports over Oxy's own tables. The database comes with each
/// call; `queue` is where a scan queues its Insights delivery task (the kernel
/// `RunQueue` port, domain R2).
#[derive(Clone)]
pub struct OxyMonitoring {
    queue: Arc<DeliveryQueue>,
}

impl std::fmt::Debug for OxyMonitoring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OxyMonitoring").finish_non_exhaustive()
    }
}

/// The ports as the value `RuntimeHost` and `AppState` carry. `queue` is
/// required: the composition root passes
/// `agentic_runtime::run_queue::DurableRunQueue`.
pub fn adapters(queue: Arc<DeliveryQueue>) -> Arc<dyn MonitoringAdapters<DatabaseConnection>> {
    Arc::new(OxyMonitoring { queue })
}

fn granularity(name: &str) -> Result<Granularity, String> {
    match name {
        "day" => Ok(Granularity::Day),
        "week" => Ok(Granularity::Week),
        "month" => Ok(Granularity::Month),
        other => Err(format!("unknown granularity: {other:?}")),
    }
}

#[async_trait::async_trait]
impl MonitoringAdapters<DatabaseConnection> for OxyMonitoring {
    fn anomaly_store(&self, db: Arc<DatabaseConnection>) -> Arc<dyn AnomalyStore> {
        Arc::new(OxyAnomalyStore { db })
    }

    async fn scan(
        &self,
        runner: Arc<dyn MetricTreeRunner>,
        db: &DatabaseConnection,
        request: ScanRequest<'_>,
    ) -> Result<String, String> {
        let ScanRequest {
            workspace_id,
            granularity: name,
            config,
        } = request;
        let gran = granularity(name)?;
        let config_path = match config {
            MonitorConfigAt::File(path) => path.to_path_buf(),
            MonitorConfigAt::WorkspaceRoot(root) => default_config_path(root),
        };
        let open_events = crate::load_open_events(db, workspace_id)
            .await
            .map_err(|e| e.to_string())?;
        // One clock reading for the scan and its records, so an unchanged
        // re-scan issues the same commands (R7).
        let now = chrono::Utc::now();
        let scan = crate::scan_workspace(
            runner,
            &config_path,
            now,
            crate::ScanScope {
                granularity: Some(gran),
                forecast_ahead: true,
            },
            &open_events,
        )
        .await
        .map_err(|e| e.to_string())?;
        let persisted = crate::persist_scan(db, workspace_id, &scan)
            .await
            .map_err(|e| e.to_string())?;
        crate::notify::enqueue_if_due(db, self.queue.as_ref(), workspace_id, scan.notify.as_ref())
            .await;
        let records = crate::airdynamic_record::commands(workspace_id, &scan.outcomes, now);
        crate::airdynamic_record::log_forward_fit_failures(workspace_id, scan.forward_fit_failures);
        crate::airdynamic_record::enqueue_records(db, self.queue.as_ref(), records).await;
        let summary = format!(
            "scanned={} failed={} persisted={}",
            scan.outcomes.len(),
            scan.failures.len(),
            persisted
        );
        if scan.failures.is_empty() {
            Ok(summary)
        } else {
            Err(summary)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_tiers_and_nothing_else() {
        assert!(matches!(granularity("day"), Ok(Granularity::Day)));
        assert!(matches!(granularity("week"), Ok(Granularity::Week)));
        assert!(matches!(granularity("month"), Ok(Granularity::Month)));
        assert_eq!(
            granularity("hour").unwrap_err(),
            "unknown granularity: \"hour\""
        );
    }
}
