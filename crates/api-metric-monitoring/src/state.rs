//! The surface's router state (domain S1): exactly the ports its handlers and
//! extractors take, built by `oxy-server` from `AppState` at the mount and
//! applied inside this crate, so no router here names `AppState`.

use std::sync::Arc;

use axum::extract::FromRef;
use oxy_compile::CompileHost;
use oxy_metric_monitoring::notify::DeliveryQueue;
use oxy_workspace_request::WorkspaceMetricExecutors;

/// What the metric tree and the anomaly inbox take from router state.
#[derive(Clone)]
pub struct MetricMonitoringState {
    /// The compile ports (`AppState::compile_host`). No handler reads them
    /// since domain S7-3b(iv): the handlers take the port
    /// `WorkspaceManagerReadOnly`, not oxy's `ScanInputs`, which carried them.
    /// A follow-up drops the field with its `oxy-server` mount.
    pub compile_host: CompileHost,
    /// The metric-executor port the metric tree and the anomaly handlers
    /// resolve their scan and build their runner and executors through
    /// (domain S3-2; `oxy-server`'s adapter over the workspace runtime).
    pub executors: Arc<dyn WorkspaceMetricExecutors>,
    /// Where a manual scan queues its Insights delivery: the kernel
    /// `RunQueue` port (domain R2). `oxy-server` hands in the runtime's
    /// adapter; this crate never names it.
    pub run_queue: Arc<DeliveryQueue>,
}

impl FromRef<MetricMonitoringState> for CompileHost {
    fn from_ref(state: &MetricMonitoringState) -> Self {
        state.compile_host.clone()
    }
}

impl FromRef<MetricMonitoringState> for Arc<dyn WorkspaceMetricExecutors> {
    fn from_ref(state: &MetricMonitoringState) -> Self {
        state.executors.clone()
    }
}

impl FromRef<MetricMonitoringState> for Arc<DeliveryQueue> {
    fn from_ref(state: &MetricMonitoringState) -> Self {
        state.run_queue.clone()
    }
}
