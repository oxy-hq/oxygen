//! The adapter for `oxy_cameras::ports::unifi`: the UniFi Site Manager
//! inventory through the `oxy-unifi` client.
//!
//! The domain reads UniFi in its own types; this is the one place that names
//! the client, maps its shapes onto them, and narrows its error to the
//! domain's. The routes build a [`UnifiApi`] per request (the API key is the
//! workspace's) and hand it to the onboarding and resync services.

use async_trait::async_trait;
use oxy_cameras::ports::unifi::{
    UnifiConnector, UnifiDevice, UnifiDeviceGroup, UnifiError, UnifiHost, UnifiInventory,
};
use oxy_unifi::UnifiClient;
use oxy_unifi::devices::{Device, HostDevices};
use oxy_unifi::hosts::Host;

/// Opens a [`UnifiClient`] against UniFi's public API for each key.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnifiApi;

impl UnifiConnector for UnifiApi {
    fn connect(&self, api_key: String) -> Result<Box<dyn UnifiInventory>, UnifiError> {
        let client = UnifiClient::new(api_key).map_err(error)?;
        Ok(Box::new(Inventory(client)))
    }
}

/// One key's inventory.
struct Inventory(UnifiClient);

#[async_trait]
impl UnifiInventory for Inventory {
    async fn list_hosts(&self) -> Result<Vec<UnifiHost>, UnifiError> {
        let hosts = self.0.list_hosts().await.map_err(error)?;
        Ok(hosts.into_iter().map(host).collect())
    }

    async fn list_devices(&self) -> Result<Vec<UnifiDeviceGroup>, UnifiError> {
        let groups = self.0.list_devices().await.map_err(error)?;
        Ok(groups.into_iter().map(device_group).collect())
    }

    async fn get_host(&self, host_id: &str) -> Result<UnifiHost, UnifiError> {
        self.0.get_host(host_id).await.map(host).map_err(error)
    }
}

/// The three errors the routes answer with their own status keep their
/// payload; the rest keep the client's message.
fn error(e: oxy_unifi::UnifiError) -> UnifiError {
    match e {
        oxy_unifi::UnifiError::Forbidden(m) => UnifiError::Forbidden(m),
        oxy_unifi::UnifiError::NotFound(m) => UnifiError::NotFound(m),
        oxy_unifi::UnifiError::RateLimited { retry_after_secs } => {
            UnifiError::RateLimited { retry_after_secs }
        }
        other => UnifiError::Other(other.to_string()),
    }
}

fn host(h: Host) -> UnifiHost {
    let reported = h.reported_state;
    UnifiHost {
        id: h.id,
        ip_address: h.ip_address,
        name: reported.as_ref().and_then(|rs| rs.name.clone()),
        hostname: reported.as_ref().and_then(|rs| rs.hostname.clone()),
        timezone: reported.as_ref().and_then(|rs| rs.timezone.clone()),
        hardware_shortname: reported
            .as_ref()
            .and_then(|rs| rs.hardware.as_ref())
            .and_then(|hw| hw.shortname.clone()),
    }
}

fn device_group(g: HostDevices) -> UnifiDeviceGroup {
    UnifiDeviceGroup {
        host_id: g.host_id,
        devices: g.devices.into_iter().map(device).collect(),
    }
}

fn device(d: Device) -> UnifiDevice {
    let is_camera = d.is_camera();
    UnifiDevice {
        id: d.id,
        name: d.name,
        mac: d.mac,
        shortname: d.shortname,
        status: d.status,
        is_camera,
    }
}

#[cfg(test)]
#[path = "unifi_tests.rs"]
mod tests;
