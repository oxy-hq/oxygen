//! The adapter for `oxy_workspace_health::ports::AppAvailabilityReader`: the
//! custom apps' request outcomes, from the process's observability store
//! (`oxy_observability::global`).
//!
//! The store is read on every call, as the domain read it before this port, so
//! a store installed after boot is seen and a process without one (a
//! developer's `oxy serve`) measures nothing.

use async_trait::async_trait;
use oxy_shared::burn_rate::AppAvailabilityWindow;
use oxy_shared::errors::OxyError;
use oxy_workspace_health::ports::AppAvailabilityReader;

/// Reads availability through the global observability store.
pub struct ObservabilityAvailability;

#[async_trait]
impl AppAvailabilityReader for ObservabilityAvailability {
    fn is_measured(&self) -> bool {
        oxy_observability::global::get_global().is_some()
    }

    async fn app_windows(
        &self,
        org_id: &str,
        app_id: &str,
        windows_minutes: &[u32],
    ) -> Result<Vec<AppAvailabilityWindow>, OxyError> {
        match oxy_observability::global::get_global() {
            Some(store) => {
                store
                    .get_app_availability(org_id, app_id, windows_minutes)
                    .await
            }
            // Not measured: `is_measured` already said so, and the domain does
            // not ask. No windows is "no opinion", never a verdict.
            None => Ok(Vec::new()),
        }
    }
}
