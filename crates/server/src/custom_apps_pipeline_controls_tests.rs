use agentic_core::pipeline_manifest::PipelineSpec;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use serde_json::json;
use uuid::Uuid;

use super::*;

fn resolved(resources: serde_json::Value) -> ResolvedPipeline {
    let spec: PipelineSpec =
        serde_json::from_value(json!({ "source": "pull-acme", "resources": resources })).unwrap();
    ResolvedPipeline {
        workspace_id: Uuid::nil(),
        app_slug: "acme".into(),
        environment: AppEnvironment::Production,
        spec,
        source_function: "pull-acme".into(),
        source_timeout: std::time::Duration::from_secs(300),
    }
}

#[test]
fn a_backfill_of_a_replace_resource_is_refused_with_its_own_code() {
    let r = resolved(json!({
        "events": { "disposition": "append" },
        "people": { "disposition": "replace" }
    }));
    let all = backfill_refusal(&r, &[]);
    assert_eq!(
        (all.status, all.code),
        (StatusCode::CONFLICT, "replace_backfill_unsupported")
    );
    let events = backfill_refusal(&r, &["events".to_string()]);
    assert_eq!(
        (events.status, events.code),
        (StatusCode::NOT_IMPLEMENTED, "backfill_not_supported")
    );
    let unknown = backfill_refusal(&r, &["nope".to_string()]);
    assert_eq!(unknown.code, "unknown_resource");
}

#[test]
fn a_rewind_names_declared_resources_or_takes_them_all() {
    let r = resolved(json!({
        "events": { "disposition": "append" },
        "people": { "disposition": "replace" }
    }));
    assert_eq!(
        named_or_all(&r, Vec::new()).unwrap(),
        vec!["events".to_string(), "people".to_string()]
    );
    assert_eq!(
        named_or_all(&r, vec!["people".into(), "people".into()]).unwrap(),
        vec!["people".to_string()]
    );
    assert_eq!(
        named_or_all(&r, vec!["nope".into()]).unwrap_err().code,
        "unknown_resource"
    );
}

#[test]
fn a_cursor_over_the_pipeline_limit_is_refused() {
    let r = resolved(json!({ "events": { "disposition": "append" } }));
    assert!(check_cursor(&r, None).is_ok());
    assert!(check_cursor(&r, Some(&json!({ "at": 1 }))).is_ok());
    let limit = r.spec.limits().cursor_bytes as usize;
    let big = json!("x".repeat(limit + 1));
    assert_eq!(
        check_cursor(&r, Some(&big)).unwrap_err().code,
        "cursor_too_large"
    );
}
