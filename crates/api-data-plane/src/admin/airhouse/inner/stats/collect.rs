//! The reads against Airhouse, all at once. Each fails on its own: a control
//! plane that cannot scan one report still answers the others.

use ::airhouse::stats::data_planes::{self, DataPlanePool, PoolReading};
use ::airhouse::stats::{
    CompactionEvent, MaintenanceReport, MaintenanceRun, StatsEndpoint, UsageReport,
};

/// What Airhouse answered. An `Err` is the reason, as shown to the operator.
pub(super) struct Readings {
    pub version: Option<String>,
    pub health: Result<MaintenanceReport, String>,
    pub usage: Result<UsageReport, String>,
    pub runs: Result<Vec<MaintenanceRun>, String>,
    pub events: Result<Vec<CompactionEvent>, String>,
    /// `None` when the deployment names no data-plane pools.
    pub pools: Option<Vec<PoolReading>>,
}

pub(super) async fn read(base_url: &str, pools: Vec<DataPlanePool>) -> Readings {
    let cp = StatsEndpoint::new(base_url);
    let pools = async {
        if pools.is_empty() {
            None
        } else {
            Some(data_planes::read_pools(pools).await)
        }
    };
    let (process, health, usage, history, events, pools) = tokio::join!(
        cp.process_stats(),
        cp.maintenance(),
        cp.usage(),
        cp.maintenance_history(),
        cp.compaction_events(),
        pools,
    );
    Readings {
        version: process.ok().map(|p| p.version).filter(|v| !v.is_empty()),
        health: health.map_err(|e| e.to_string()),
        usage: usage.map_err(|e| e.to_string()),
        runs: history.map(|h| h.runs).map_err(|e| e.to_string()),
        events: events.map(|e| e.events).map_err(|e| e.to_string()),
        pools,
    }
}
