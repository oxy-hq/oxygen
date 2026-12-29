//! `resolve_timeout`: a function's run time from its manifest entry.

use std::time::Duration;

use serde_json::json;

use super::{FunctionManifestEntry, resolve_timeout};

fn timeout_of(entry: serde_json::Value) -> Duration {
    let entry: FunctionManifestEntry = serde_json::from_value(entry).expect("an entry");
    resolve_timeout(&entry)
}

#[test]
fn a_function_defaults_to_ten_seconds() {
    assert_eq!(
        timeout_of(json!({ "route": true })),
        Duration::from_secs(10)
    );
    assert_eq!(timeout_of(json!({})), Duration::from_secs(10));
    assert_eq!(
        timeout_of(json!({ "pipelineSource": false })),
        Duration::from_secs(10)
    );
}

#[test]
fn a_pipeline_source_defaults_to_the_ceiling() {
    assert_eq!(
        timeout_of(json!({ "pipelineSource": true })),
        Duration::from_secs(300)
    );
}

#[test]
fn a_declared_timeout_wins_up_to_the_ceiling() {
    assert_eq!(
        timeout_of(json!({ "pipelineSource": true, "timeoutSeconds": 60 })),
        Duration::from_secs(60)
    );
    assert_eq!(
        timeout_of(json!({ "pipelineSource": true, "timeoutSeconds": 900 })),
        Duration::from_secs(300)
    );
    assert_eq!(
        timeout_of(json!({ "route": true, "timeoutSeconds": 30 })),
        Duration::from_secs(30)
    );
    assert_eq!(
        timeout_of(json!({ "route": true, "timeoutSeconds": 900 })),
        Duration::from_secs(300)
    );
}
