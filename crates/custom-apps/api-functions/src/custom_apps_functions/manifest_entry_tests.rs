use std::time::Duration;

use serde_json::json;

use super::{FunctionManifestEntry, ManifestEntryExt};

fn entry(json: serde_json::Value) -> FunctionManifestEntry {
    serde_json::from_value(json).expect("an entry")
}

#[test]
fn a_function_is_neither_read_only_nor_reactive_by_default() {
    let plain = entry(json!({ "route": true }));
    assert!(!plain.read_only());
    assert_eq!(plain.reactive_max_age(), None);
}

#[test]
fn reactive_reads_its_max_age_with_the_default_and_the_cap() {
    let max_age =
        |reactive| entry(json!({ "readOnly": true, "reactive": reactive })).reactive_max_age();
    assert_eq!(max_age(json!({})), Some(Duration::from_secs(60)));
    assert_eq!(
        max_age(json!({ "maxAgeSeconds": 300 })),
        Some(Duration::from_secs(300))
    );
    // Publish refuses both; a stored build is clamped, never trusted.
    assert_eq!(
        max_age(json!({ "maxAgeSeconds": 0 })),
        Some(Duration::from_secs(1))
    );
    assert_eq!(
        max_age(json!({ "maxAgeSeconds": 999_999 })),
        Some(Duration::from_secs(3600))
    );
}

#[test]
fn reactive_needs_read_only_and_a_route() {
    assert_eq!(entry(json!({ "reactive": {} })).reactive_max_age(), None);
    assert_eq!(
        entry(json!({ "readOnly": false, "reactive": {} })).reactive_max_age(),
        None
    );
    assert_eq!(
        entry(json!({ "readOnly": true, "route": false, "reactive": {} })).reactive_max_age(),
        None
    );
    assert!(
        entry(json!({ "readOnly": true, "route": true, "reactive": {} }))
            .reactive_max_age()
            .is_some()
    );
}

/// A value of another shape reads as absent and leaves the rest of the entry
/// as it was: an entry that fails to parse would run with no capabilities.
#[test]
fn a_malformed_value_reads_as_absent_without_failing_the_entry() {
    for json in [
        json!({ "readOnly": "yes", "reactive": true, "secrets": { "write": true } }),
        json!({ "readOnly": 1, "reactive": { "maxAgeSeconds": "60" }, "secrets": { "write": true } }),
        json!({ "readOnly": null, "reactive": null, "secrets": { "write": true } }),
    ] {
        let parsed = entry(json.clone());
        assert!(!parsed.read_only(), "{json}");
        assert_eq!(parsed.reactive_max_age(), None, "{json}");
        assert!(parsed.secrets_write(), "{json}");
    }
}

/// A device reaches a function only on an explicit `"devices": true`: absent,
/// `false` and anything that is not a boolean all leave it closed, so no
/// function shipped before the flag existed starts taking device calls.
#[test]
fn devices_is_an_explicit_opt_in() {
    assert_eq!(entry(json!({ "route": true })).devices, None);
    assert_eq!(entry(json!({ "devices": false })).devices, Some(false));
    assert_eq!(entry(json!({ "devices": true })).devices, Some(true));
    assert!(
        serde_json::from_value::<FunctionManifestEntry>(json!({ "devices": "yes" })).is_err(),
        "a string is not an opt-in"
    );
}
