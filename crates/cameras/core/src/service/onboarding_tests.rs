//! `preview` against a fake `UnifiInventory`: what the domain does with the
//! port's answers, with no UniFi and no database.

use async_trait::async_trait;

use super::*;
use crate::ports::unifi::{UnifiDeviceGroup, UnifiError};
use crate::service::ServiceError;

/// Answers from fixed lists, or fails every call with `fail`.
#[derive(Default)]
struct FakeInventory {
    hosts: Vec<UnifiHost>,
    groups: Vec<UnifiDeviceGroup>,
    fail: Option<fn() -> UnifiError>,
}

#[async_trait]
impl UnifiInventory for FakeInventory {
    async fn list_hosts(&self) -> Result<Vec<UnifiHost>, UnifiError> {
        match self.fail {
            Some(f) => Err(f()),
            None => Ok(self.hosts.clone()),
        }
    }
    async fn list_devices(&self) -> Result<Vec<UnifiDeviceGroup>, UnifiError> {
        Ok(self.groups.clone())
    }
    async fn get_host(&self, host_id: &str) -> Result<UnifiHost, UnifiError> {
        self.hosts
            .iter()
            .find(|h| h.id == host_id)
            .cloned()
            .ok_or_else(|| UnifiError::NotFound(host_id.into()))
    }
}

fn camera(id: &str, online: bool) -> UnifiDevice {
    UnifiDevice {
        id: id.into(),
        status: Some(if online { "online" } else { "offline" }.into()),
        is_camera: true,
        ..UnifiDevice::default()
    }
}

#[tokio::test]
async fn preview_counts_cameras_per_console_and_skips_non_cameras() {
    let inventory = FakeInventory {
        hosts: vec![
            UnifiHost {
                id: "console-a".into(),
                name: Some("Store A".into()),
                ip_address: Some("203.0.113.1".into()),
                hardware_shortname: Some("UDMPRO".into()),
                ..UnifiHost::default()
            },
            UnifiHost {
                id: "console-b-long-id".into(),
                ..UnifiHost::default()
            },
        ],
        groups: vec![UnifiDeviceGroup {
            host_id: "console-a".into(),
            devices: vec![
                camera("c1", true),
                camera("c2", false),
                UnifiDevice {
                    id: "viewport".into(),
                    status: Some("online".into()),
                    is_camera: false,
                    ..UnifiDevice::default()
                },
            ],
        }],
        fail: None,
    };

    let p = preview(&inventory).await.unwrap();

    assert_eq!(p.total_sites, 2);
    assert_eq!(p.total_cameras, 2);
    let a = &p.sites[0];
    assert_eq!(a.name, "Store A");
    assert_eq!(a.camera_count, 2);
    assert_eq!(a.online_camera_count, 1);
    assert_eq!(a.public_ip.as_deref(), Some("203.0.113.1"));
    assert_eq!(a.hardware_model.as_deref(), Some("UDMPRO"));
    // No name and no hostname: the console id, truncated.
    let b = &p.sites[1];
    assert_eq!(b.name, "unifi-console-console-");
    assert_eq!(b.camera_count, 0);
}

#[tokio::test]
async fn a_port_error_reaches_the_service_error_with_its_kind() {
    let inventory = FakeInventory {
        fail: Some(|| UnifiError::Forbidden("not the owner".into())),
        ..FakeInventory::default()
    };
    let err = preview(&inventory).await.unwrap_err();
    assert!(matches!(
        err,
        ServiceError::Unifi(UnifiError::Forbidden(ref m)) if m == "not the owner"
    ));
    assert_eq!(err.to_string(), "UniFi API error: forbidden: not the owner");
}

#[test]
fn the_site_name_falls_back_to_the_hostname() {
    let h = UnifiHost {
        id: "x".into(),
        hostname: Some("udm".into()),
        ..UnifiHost::default()
    };
    assert_eq!(site_name_from_host(&h), "udm");
}
