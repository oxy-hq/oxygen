//! The monitoring ports a workspace runtime context hands out (depth E9d).
//!
//! A context exposes two things that belong to the metric-monitoring domain:
//! the anomaly store the analytics tools read and write
//! ([`crate::anomaly_store::AnomalyStore`]), and the scheduled anomaly scan.
//! The runtime that builds contexts (`oxy-workspace-runtime`) must not depend
//! on that domain: it moves down to the domains' tier (T2) at depth E12, where
//! the dependency would point sideways. So it names both through this port.
//! `oxy-metric-monitoring` implements it (`OxyMonitoring`), and the
//! composition root, `oxy-server`, hands the implementation to the runtime's
//! `RuntimeHost` and to `AppState` as a required value.
//!
//! The port lives here, beside the two ports it hands out and drives, because
//! this crate sits below both the runtime and the domain, and `AppState` (in
//! `oxy-server`) must be able to name it.
//!
//! It is generic over the database it hands a store and a scan, `Db`, so this
//! kernel crate names no database library (audit B8, kernel purity): every
//! holder fixes it at the `dyn` site, `dyn MonitoringAdapters<sea_orm::DatabaseConnection>`,
//! the way the kernel `RunQueue<Tx>` port is held as
//! `dyn RunQueue<sea_orm::DatabaseTransaction>` (domain R2).

use std::path::Path;
use std::sync::Arc;

use uuid::Uuid;

use crate::MetricTreeRunner;
use crate::anomaly_store::AnomalyStore;

/// Where a scan reads its `.monitor.yml`.
#[derive(Debug, Clone, Copy)]
pub enum MonitorConfigAt<'a> {
    /// A config file already in hand: the compiled row, materialised.
    File(&'a Path),
    /// The workspace's working copy; the domain knows where the file sits in it.
    WorkspaceRoot(&'a Path),
}

/// One scheduled scan: a workspace, one granularity tier, and its config.
#[derive(Debug, Clone, Copy)]
pub struct ScanRequest<'a> {
    pub workspace_id: Uuid,
    /// `"day"`, `"week"` or `"month"`.
    pub granularity: &'a str,
    pub config: MonitorConfigAt<'a>,
}

#[async_trait::async_trait]
pub trait MonitoringAdapters<Db: Send + Sync + 'static>: Send + Sync {
    /// The anomaly store over `db`.
    fn anomaly_store(&self, db: Arc<Db>) -> Arc<dyn AnomalyStore>;

    /// Run the monitors of one granularity tier through `runner`, persist the
    /// anomalies they find, queue any notifications that are due, and return
    /// a short audit summary. `Err` carries the summary too when any monitor
    /// failed.
    async fn scan(
        &self,
        runner: Arc<dyn MetricTreeRunner>,
        db: &Db,
        request: ScanRequest<'_>,
    ) -> Result<String, String>;
}
