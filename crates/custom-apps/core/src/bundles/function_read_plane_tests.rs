use serde_json::{Value, json};

use super::*;

fn check(spec: Value) -> Result<(), BundleValidation> {
    check_functions(&[("orders".to_string(), spec)])
}

fn refused(spec: Value) -> String {
    check(spec).expect_err("refused").check
}

#[test]
fn a_function_without_the_fields_passes() {
    assert!(check(json!({ "route": true, "destinations": ["db"] })).is_ok());
    assert!(check(json!({ "readOnly": null, "reactive": null })).is_ok());
}

#[test]
fn a_read_only_reactive_route_passes() {
    for spec in [
        json!({ "readOnly": true }),
        json!({ "readOnly": false, "destinations": ["db"] }),
        json!({ "readOnly": true, "reactive": {} }),
        json!({ "readOnly": true, "route": true, "reactive": { "maxAgeSeconds": 1 } }),
        json!({ "readOnly": true, "reactive": { "maxAgeSeconds": MAX_AGE_SECS } }),
        json!({ "readOnly": true, "reactive": { "maxAgeSeconds": null } }),
        // Granting nothing is not a grant.
        json!({ "readOnly": true, "destinations": [], "customerWarehouseWrites": {},
                "secrets": { "write": false }, "email": { "send": false },
                "events": { "publish": [] }, "storage": { "read": true, "write": false },
                "oltp": { "enabled": true }, "airhouse": { "enabled": true },
                "org": { "read": true } }),
    ] {
        assert!(check(spec.clone()).is_ok(), "{spec}");
    }
}

#[test]
fn read_only_must_be_a_boolean() {
    for value in [json!("true"), json!(1), json!({})] {
        assert_eq!(
            refused(json!({ "readOnly": value })),
            "function_read_only_invalid"
        );
    }
}

#[test]
fn reactive_must_be_a_known_block_with_a_bounded_whole_max_age() {
    for reactive in [
        json!(true),
        json!([]),
        json!({ "maxAgeSeconds": 0 }),
        json!({ "maxAgeSeconds": MAX_AGE_SECS + 1 }),
        json!({ "maxAgeSeconds": -5 }),
        json!({ "maxAgeSeconds": 1.5 }),
        json!({ "maxAgeSeconds": "60" }),
        json!({ "maxAge": 60 }),
    ] {
        assert_eq!(
            refused(json!({ "readOnly": true, "reactive": reactive })),
            "function_reactive_invalid",
            "{reactive}"
        );
    }
}

#[test]
fn reactive_needs_read_only_and_a_route() {
    for spec in [
        json!({ "reactive": {} }),
        json!({ "readOnly": false, "reactive": {} }),
    ] {
        assert_eq!(refused(spec), "function_reactive_needs_read_only");
    }
    assert_eq!(
        refused(json!({ "readOnly": true, "route": false, "reactive": {} })),
        "function_reactive_needs_route"
    );
}

/// Each excluded capability, granted, refuses `readOnly: true`, and the
/// message names it.
#[test]
fn read_only_refuses_every_write_and_send() {
    let grants = [
        ("destinations", json!({ "destinations": ["db"] })),
        (
            "customerWarehouseWrites",
            json!({ "customerWarehouseWrites": { "snowflake": "why" } }),
        ),
        ("secrets.write", json!({ "secrets": { "write": true } })),
        ("email.send", json!({ "email": { "send": true } })),
        ("notify", json!({ "notify": { "kinds": {} } })),
        ("events.publish", json!({ "events": { "publish": ["a"] } })),
        ("storage.write", json!({ "storage": { "write": true } })),
        ("webhook", json!({ "webhook": { "secretVar": "K" } })),
        ("mail", json!({ "mail": {} })),
        ("cache", json!({ "cache": { "ttlSeconds": 30 } })),
        ("llm", json!({ "llm": { "enabled": true } })),
    ];
    assert_eq!(grants.len(), READ_ONLY_EXCLUDES.len());
    for (field, grant) in grants {
        let mut spec = grant.clone();
        assert!(check(spec.clone()).is_ok(), "{field} alone passes");
        spec["readOnly"] = json!(true);
        let err = check(spec).expect_err(field);
        assert_eq!(err.check, "function_read_only_excludes");
        assert!(err.message.contains(field), "{}", err.message);
    }
}

#[test]
fn the_first_bad_function_is_named() {
    let err = check_functions(&[
        ("fine".to_string(), json!({ "readOnly": true })),
        ("bad".to_string(), json!({ "reactive": {} })),
    ])
    .expect_err("refused");
    assert!(err.message.contains("\"bad\""), "{}", err.message);
}
