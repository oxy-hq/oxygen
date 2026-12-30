//! The surface's router state (domain S1): exactly the pieces of router state
//! its handlers and extractors take, built by `oxy-server` from `AppState` at
//! the mount (`custom_apps_operate_state`) and applied inside this crate, so
//! no router here names `AppState`.

use std::sync::Arc;

use axum::extract::FromRef;
use oxy_access::PlatformDatabase;
use oxy_custom_apps::usage_airhouse::UsageSink;
use oxy_custom_apps::usage_probe::UsageCounter;
use oxy_custom_apps_data::ports::OltpChangeStatus;
use oxy_custom_apps_runtime::function_runs::FunctionRuns;
use oxy_custom_apps_runtime::mail_intake::MailIntake;
use oxy_surface_core::app_lifecycle::AppLifecycle;

use crate::data::AppDataStores;

/// What the operate routes take from router state.
#[derive(Clone)]
pub struct OperateState {
    /// The platform database port the data-flow page's `PlatformOperate`
    /// layer reads (`AppState::platform_db`).
    pub platform: PlatformDatabase,
    /// What the console's Run now queues a function run through (custom-apps
    /// split B4): required, and set by `oxy-server` to the function runtime's
    /// one adapter, `QueuedFunctionRuns`.
    pub function_runs: Arc<dyn FunctionRuns>,
    /// The console port, whose saga stamps a publish token's Run now audit row
    /// (custom-apps split C10a): required, and set by `oxy-server` to the one
    /// adapter, the publish group's `app_lifecycle::Lifecycle`.
    pub lifecycle: Arc<dyn AppLifecycle>,
    /// Where the release read-back's Web Vitals are read from (the
    /// workspace's Airhouse, domain CA8): required, and set by `oxy-server` to
    /// the one implementation, `AirhouseUsageSink`.
    pub usage_sink: Arc<dyn UsageSink>,
    /// What counts a log read against the API token it used (custom-apps
    /// split C7-prep): required, and set by `oxy-server` to the one adapter,
    /// `AuthnUsageCounter`, as the serve route's state is.
    pub usage_counter: Arc<dyn UsageCounter>,
    /// What the OLTP change stream routes ask of the relay: a resync, a queued
    /// pass, the store's backlog (custom-apps split C5-prep): required, and
    /// set by `oxy-server` to the one adapter, the `oltp` group's
    /// `oltp_changes::PlatformOltpChangeStatus`.
    pub oltp_status: Arc<dyn OltpChangeStatus>,
    /// Where the app-data browser finds an environment's OLTP store, decided
    /// and connected as the function gate does (custom-apps split C8-prep):
    /// required, and set by `oxy-server` to the one adapter,
    /// `OltpAppDataStores`, over the function host's `oltp_connection`.
    pub app_data: Arc<dyn AppDataStores>,
    /// What the console's test delivery and release of held mail go through
    /// (inbound mail): required, and set by `oxy-server` to the one adapter,
    /// the functions surface's `QueuedMailIntake`.
    pub mail_intake: Arc<dyn MailIntake>,
    /// What an app pipeline's status, run, reset, rewind and backfill routes
    /// ask (`crate::pipelines`, `crate::pipeline_status`, pipelines design
    /// §8.1): required, and set by `oxy-server` to its one adapter over the
    /// build, the state rows, the run record and the queue.
    pub pipelines: Arc<dyn crate::pipelines::PipelineControls>,
}

impl FromRef<OperateState> for PlatformDatabase {
    fn from_ref(state: &OperateState) -> Self {
        state.platform.clone()
    }
}

impl FromRef<OperateState> for Arc<dyn FunctionRuns> {
    fn from_ref(state: &OperateState) -> Self {
        state.function_runs.clone()
    }
}

impl FromRef<OperateState> for Arc<dyn crate::pipelines::PipelineControls> {
    fn from_ref(state: &OperateState) -> Self {
        state.pipelines.clone()
    }
}

impl FromRef<OperateState> for Arc<dyn MailIntake> {
    fn from_ref(state: &OperateState) -> Self {
        state.mail_intake.clone()
    }
}

impl FromRef<OperateState> for Arc<dyn AppLifecycle> {
    fn from_ref(state: &OperateState) -> Self {
        state.lifecycle.clone()
    }
}

impl FromRef<OperateState> for Arc<dyn UsageSink> {
    fn from_ref(state: &OperateState) -> Self {
        state.usage_sink.clone()
    }
}

impl FromRef<OperateState> for Arc<dyn UsageCounter> {
    fn from_ref(state: &OperateState) -> Self {
        state.usage_counter.clone()
    }
}

impl FromRef<OperateState> for Arc<dyn OltpChangeStatus> {
    fn from_ref(state: &OperateState) -> Self {
        state.oltp_status.clone()
    }
}

impl FromRef<OperateState> for Arc<dyn AppDataStores> {
    fn from_ref(state: &OperateState) -> Self {
        state.app_data.clone()
    }
}
