//! Monitoring ports for tests that run no anomaly scan and touch no anomaly
//! rows (depth E9d).
//!
//! Every `AppState` and `RuntimeHost` takes the monitoring ports as a required
//! value, and the real ones (`oxy_metric_monitoring::OxyMonitoring`) live in a
//! domain crate most test crates do not depend on. A test that builds a state
//! or a host but never scans or reads anomalies takes these, `#[path]`-included
//! the way `no_compiles` is. Test-only: it is never compiled into a library.
//!
//! Resolving works, as in production: `anomaly_store` hands out a store, so a
//! test that checks a context resolves one passes. Only *using* it fails, and
//! the panic names the wiring that is missing.

use std::sync::Arc;

use oxy_airlayer_compat::MetricTreeRunner;
use oxy_airlayer_compat::anomaly_store::{
    AnomalyFilter, AnomalyRecord, AnomalyStore, AnomalyStoreError, DetectAndUpsertResult,
    DetectRequest,
};
use oxy_airlayer_compat::monitoring::{MonitoringAdapters, ScanRequest};

const UNWIRED: &str = "a test used the `no_monitoring` fake: it wires no monitoring ports. \
     A test that scans or reads anomalies must pass \
     `oxy_metric_monitoring::monitoring::adapters(queue)`";

/// Hands out a [`RefusesAnomalies`] store and refuses every scan.
pub(crate) struct NoMonitoring;

#[async_trait::async_trait]
impl MonitoringAdapters<sea_orm::DatabaseConnection> for NoMonitoring {
    fn anomaly_store(&self, _db: Arc<sea_orm::DatabaseConnection>) -> Arc<dyn AnomalyStore> {
        Arc::new(RefusesAnomalies)
    }

    async fn scan(
        &self,
        _runner: Arc<dyn MetricTreeRunner>,
        _db: &sea_orm::DatabaseConnection,
        _request: ScanRequest<'_>,
    ) -> Result<String, String> {
        panic!("{UNWIRED}")
    }
}

/// An anomaly store whose every call panics.
pub(crate) struct RefusesAnomalies;

#[async_trait::async_trait]
impl AnomalyStore for RefusesAnomalies {
    async fn list(
        &self,
        _: uuid::Uuid,
        _: AnomalyFilter,
    ) -> Result<Vec<AnomalyRecord>, AnomalyStoreError> {
        panic!("{UNWIRED}")
    }

    async fn get(
        &self,
        _: uuid::Uuid,
        _: uuid::Uuid,
    ) -> Result<Option<AnomalyRecord>, AnomalyStoreError> {
        panic!("{UNWIRED}")
    }

    async fn detect_and_upsert(
        &self,
        _: uuid::Uuid,
        _: DetectRequest,
    ) -> Result<DetectAndUpsertResult, AnomalyStoreError> {
        panic!("{UNWIRED}")
    }

    async fn get_explain_cache(
        &self,
        _: uuid::Uuid,
        _: uuid::Uuid,
    ) -> Result<Option<serde_json::Value>, AnomalyStoreError> {
        panic!("{UNWIRED}")
    }

    async fn set_explain_cache(
        &self,
        _: uuid::Uuid,
        _: uuid::Uuid,
        _: serde_json::Value,
    ) -> Result<(), AnomalyStoreError> {
        panic!("{UNWIRED}")
    }
}

/// The ports a test state or host takes when it scans nothing.
pub(crate) fn adapters() -> Arc<dyn MonitoringAdapters<sea_orm::DatabaseConnection>> {
    Arc::new(NoMonitoring)
}
