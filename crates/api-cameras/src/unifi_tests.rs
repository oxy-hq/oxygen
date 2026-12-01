//! The adapter's mapping, against the client's own shapes (decoded from the
//! JSON UniFi sends), and the error narrowing the routes' statuses rely on.

use super::*;
use oxy_unifi::hosts::Host;

#[test]
fn a_host_maps_its_reported_state_onto_the_domain_fields() {
    let h: Host = serde_json::from_value(serde_json::json!({
        "id": "console-1",
        "hardwareId": "hw",
        "ipAddress": "203.0.113.7",
        "reportedState": {
            "name": "Store 12",
            "hostname": "udm-12",
            "timezone": "America/Chicago",
            "hardware": { "shortname": "UDMPRO" }
        }
    }))
    .unwrap();
    assert_eq!(
        host(h),
        UnifiHost {
            id: "console-1".into(),
            ip_address: Some("203.0.113.7".into()),
            name: Some("Store 12".into()),
            hostname: Some("udm-12".into()),
            timezone: Some("America/Chicago".into()),
            hardware_shortname: Some("UDMPRO".into()),
        }
    );
}

#[test]
fn a_host_with_no_reported_state_maps_to_nones() {
    let h: Host = serde_json::from_value(serde_json::json!({
        "id": "console-2",
        "hardwareId": null
    }))
    .unwrap();
    assert_eq!(
        host(h),
        UnifiHost {
            id: "console-2".into(),
            ..UnifiHost::default()
        }
    );
}

#[test]
fn the_client_decides_which_devices_are_cameras() {
    let g: HostDevices = serde_json::from_value(serde_json::json!({
        "hostId": "console-1",
        "devices": [
            { "id": "cam", "productLine": "protect", "shortname": "UVC G4 Pro",
              "name": "Front", "mac": "aa", "status": "online" },
            { "id": "viewport", "productLine": "protect", "shortname": "UFP Viewport" },
            { "id": "switch", "productLine": "network", "shortname": "USW" }
        ]
    }))
    .unwrap();
    let mapped = device_group(g);
    assert_eq!(mapped.host_id, "console-1");
    let cameras: Vec<&str> = mapped
        .devices
        .iter()
        .filter(|d| d.is_camera)
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!(cameras, ["cam"]);
    assert_eq!(mapped.devices[0].status.as_deref(), Some("online"));
    assert_eq!(mapped.devices[0].name.as_deref(), Some("Front"));
}

#[test]
fn the_errors_the_routes_answer_specially_keep_their_kind_and_text() {
    let forbidden = error(oxy_unifi::UnifiError::Forbidden("not the owner".into()));
    assert!(matches!(&forbidden, UnifiError::Forbidden(m) if m == "not the owner"));
    assert_eq!(forbidden.to_string(), "forbidden: not the owner");

    let missing = error(oxy_unifi::UnifiError::NotFound("host".into()));
    assert!(matches!(missing, UnifiError::NotFound(_)));

    let limited = error(oxy_unifi::UnifiError::RateLimited {
        retry_after_secs: Some(30),
    });
    assert!(matches!(
        limited,
        UnifiError::RateLimited {
            retry_after_secs: Some(30)
        }
    ));
}

#[test]
fn every_other_error_keeps_the_clients_message() {
    let original = oxy_unifi::UnifiError::Unexpected {
        status: 500,
        body: "boom".into(),
    };
    let text = original.to_string();
    let mapped = error(original);
    assert!(matches!(&mapped, UnifiError::Other(m) if *m == text));
    assert_eq!(mapped.to_string(), text);
}

#[test]
fn a_key_builds_an_inventory() {
    assert!(UnifiApi.connect("key".into()).is_ok());
}
