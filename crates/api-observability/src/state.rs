//! The state this surface's routers are concrete over (domain S1).

use std::sync::Arc;

use oxy_app_core::sub_states::ObservabilityHandle;
use oxy_observability::ObservabilityStore;

/// What every handler here reads: the **product** observability store, the
/// ClickHouse that backs the tenant Traces console and Admin → Observability
/// (`OXY_OBSERVABILITY_BACKEND` / `OXY_CLICKHOUSE_*`). It is not platform
/// telemetry (`oxy-telemetry`'s OTLP export): the two ClickHouses do not join,
/// and nothing here reads or writes the second one.
///
/// Required: `oxy-server` builds it from `AppState` at the mount
/// (`state_seams`). The store itself may be absent on a node that runs none;
/// each handler then answers as it always has (a 500 on the tenant pages, "not
/// measured" on the console).
#[derive(Clone)]
pub struct ObservabilityState {
    pub observability: ObservabilityHandle,
}

impl ObservabilityState {
    /// The store, resolved per call (see [`ObservabilityHandle::store`]): the
    /// boot-time snapshot if one was set, otherwise whatever the global holds
    /// now, so a store the boot retry registers after the mount is still seen.
    pub fn store(&self) -> Option<&Arc<dyn ObservabilityStore>> {
        self.observability.store()
    }

    /// Whether a store answers now, resolved as [`Self::store`] is: what the
    /// console reports as `measured` rather than drawing zeros.
    pub fn measured(&self) -> bool {
        self.store().is_some()
    }
}
