use super::{FunctionManifestEntry, resolve_fetch_max_bytes};

fn entry(json: serde_json::Value) -> FunctionManifestEntry {
    serde_json::from_value(json).unwrap()
}

#[test]
fn absent_means_the_host_default_not_zero() {
    // The critical case: `None` must reach the host so it falls back to
    // FETCH_MAX_BYTES. A `0` here would deny every fetch instead.
    assert_eq!(resolve_fetch_max_bytes(&entry(serde_json::json!({}))), None);
    assert_eq!(
        resolve_fetch_max_bytes(&entry(serde_json::json!({ "fetch": {} }))),
        None
    );
    // An explicit 0 is nonsense, not a deny-all — treat it as unspecified.
    assert_eq!(
        resolve_fetch_max_bytes(&entry(
            serde_json::json!({ "fetch": { "maxResponseBytes": 0 } })
        )),
        None
    );
}

#[test]
fn a_declared_value_is_honoured_and_clamped_to_the_platform_ceiling() {
    // 32 MiB — comfortably above the 10 MiB default, below the ceiling.
    assert_eq!(
        resolve_fetch_max_bytes(&entry(
            serde_json::json!({ "fetch": { "maxResponseBytes": 33_554_432u64 } })
        )),
        Some(33_554_432)
    );
    // A manifest cannot talk its way past the platform: 200 MiB clamps to
    // the 100 MiB default ceiling.
    assert_eq!(
        resolve_fetch_max_bytes(&entry(
            serde_json::json!({ "fetch": { "maxResponseBytes": 209_715_200u64 } })
        )),
        Some(100 * 1024 * 1024)
    );
}

#[test]
fn an_unrelated_manifest_is_unaffected() {
    // Every function shipped before this field existed must keep the
    // built-in default rather than acquiring a cap.
    let e = entry(serde_json::json!({
        "route": true, "timeoutSeconds": 120, "destinations": ["clickhouse"]
    }));
    assert_eq!(resolve_fetch_max_bytes(&e), None);
}
