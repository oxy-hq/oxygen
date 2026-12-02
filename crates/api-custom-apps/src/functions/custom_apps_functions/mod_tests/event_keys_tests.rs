use super::FunctionManifestEntry;

#[test]
fn function_manifest_entry_parses_on_and_events() {
    let one: FunctionManifestEntry = serde_json::from_value(serde_json::json!({
        "on": "locations/statement.uploaded",
        "events": { "publish": ["report.ingested"] },
        "timeoutSeconds": 60
    }))
    .unwrap();
    assert_eq!(one.subscribes(), vec!["locations/statement.uploaded"]);
    assert_eq!(one.publishes(), ["report.ingested"]);

    let many: FunctionManifestEntry =
        serde_json::from_value(serde_json::json!({ "on": ["a/x", "b/y"] })).unwrap();
    assert_eq!(many.subscribes(), vec!["a/x", "b/y"]);
    assert!(many.publishes().is_empty());

    let none: FunctionManifestEntry = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(none.subscribes().is_empty());
}

/// A table `on` must not cost a function the rest of its entry: an older
/// binary that fails this parse drops the function's retries, webhook and
/// capabilities (the deploy-order rule).
#[test]
fn a_table_on_parses_and_keeps_the_rest_of_the_entry() {
    for on in [
        serde_json::json!({ "table": "db:s.t" }),
        serde_json::json!(["a/x", { "table": "db:s.t" }]),
    ] {
        let entry: FunctionManifestEntry = serde_json::from_value(
            serde_json::json!({ "on": on, "timeoutSeconds": 60, "airhouse": { "enabled": true } }),
        )
        .unwrap();
        assert!(entry.subscribes().len() <= 1, "tables are not event types");
        assert!(entry.airhouse.is_some());
    }
}
