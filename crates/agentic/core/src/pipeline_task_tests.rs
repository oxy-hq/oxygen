use serde_json::json;

use super::*;
use crate::concurrency_group::{GroupSpec, is_group_name};
use crate::delegation::TaskSpec;

const APP: &str = "6f1c2b9e-1d3a-4c5e-8f00-0a1b2c3d4e5f";
const RUN: &str = "0b5d8a51-7c2e-4f3a-9b1d-2e3f4a5b6c7d";
const REQUEST: &str = "a0a1a2a3-b4b5-4c6c-9d7d-e8e9f0f1f2f3";

fn page() -> PipelinePageTask {
    PipelinePageTask {
        app_id: APP.parse().unwrap(),
        env: "production".into(),
        pipeline: "github".into(),
        run_id: RUN.parse().unwrap(),
        resource: "issues".into(),
        chunk: 0,
        page_seq: 1,
        epoch: 3,
    }
}

fn page_json() -> serde_json::Value {
    json!({
        "app_id": APP,
        "env": "production",
        "pipeline": "github",
        "run_id": RUN,
        "resource": "issues",
        "chunk": 0,
        "page_seq": 1,
        "epoch": 3,
    })
}

/// The stored form is the design's payload, key for key (§3.2), both ways.
#[test]
fn a_page_payload_is_stored_with_the_designs_keys_and_reads_back() {
    assert_eq!(serde_json::to_value(page()).unwrap(), page_json());
    let read: PipelinePageTask = serde_json::from_value(page_json()).unwrap();
    assert_eq!(read, page());
}

#[test]
fn a_control_payload_is_stored_with_the_designs_keys_and_reads_back() {
    for (action, word) in [
        (PipelineControlAction::Reset, "reset"),
        (PipelineControlAction::Rewind, "rewind"),
    ] {
        let task = PipelineControlTask {
            app_id: APP.parse().unwrap(),
            env: "staging".into(),
            pipeline: "github".into(),
            action,
            request_id: REQUEST.parse().unwrap(),
        };
        let stored = json!({
            "app_id": APP,
            "env": "staging",
            "pipeline": "github",
            "action": word,
            "request_id": REQUEST,
        });
        assert_eq!(serde_json::to_value(&task).unwrap(), stored);
        let read: PipelineControlTask = serde_json::from_value(stored).unwrap();
        assert_eq!(read, task);
    }
}

/// A control task's key sits under its request's scope, so the sweeper's
/// live count finds it, and another request's scope does not.
#[test]
fn a_control_key_sits_under_its_requests_scope() {
    let (app, request) = (APP.parse().unwrap(), REQUEST.parse().unwrap());
    let task = PipelineControlTask {
        app_id: app,
        env: "staging".into(),
        pipeline: "github".into(),
        action: PipelineControlAction::Reset,
        request_id: request,
    };
    let key = task.dedupe_key();
    let scope = PipelineControlTask::request_scope(app, "staging", "github", request);
    assert!(key.as_str().starts_with(&scope.child_prefix()));
    let other = PipelineControlTask::request_scope(app, "staging", "github", Uuid::new_v4());
    assert!(!key.as_str().starts_with(&other.child_prefix()));
}

/// A payload missing a field, or carrying one of the wrong shape, is refused,
/// never read with a default: a page with no epoch could not be checked
/// against a reset.
#[test]
fn a_payload_missing_a_field_or_mistyped_is_refused() {
    for key in [
        "app_id", "env", "pipeline", "run_id", "resource", "chunk", "page_seq", "epoch",
    ] {
        let mut stored = page_json();
        stored.as_object_mut().unwrap().remove(key);
        assert!(
            serde_json::from_value::<PipelinePageTask>(stored).is_err(),
            "a page with no `{key}` was read"
        );
    }
    for (key, bad) in [
        ("app_id", json!("not-a-uuid")),
        ("chunk", json!(-1)),
        ("page_seq", json!("1")),
        ("epoch", json!(1.5)),
    ] {
        let mut stored = page_json();
        stored[key] = bad.clone();
        assert!(
            serde_json::from_value::<PipelinePageTask>(stored).is_err(),
            "a page with `{key}: {bad}` was read"
        );
    }
    let control = json!({
        "app_id": APP, "env": "production", "pipeline": "github",
        "action": "backfill", "request_id": REQUEST,
    });
    assert!(
        serde_json::from_value::<PipelineControlTask>(control).is_err(),
        "backfill is planned by its route, never a control task (§8.1)"
    );
}

/// A pipeline task is a `custom` task: it is dispatched by its inner kind,
/// which is also its run's `source_type`, the key its lane is found by.
#[test]
fn a_pipeline_task_is_a_custom_task_whose_kind_is_its_source_type() {
    for kind in PIPELINE_KINDS {
        let spec: TaskSpec = serde_json::from_value(json!({
            "type": "custom",
            "kind": kind,
            "payload": page_json(),
        }))
        .unwrap();
        assert_eq!(spec.kind(), crate::task_kind::TaskKind::CUSTOM);
        assert_eq!(spec.source_type(), kind);
        let TaskSpec::Custom { payload, .. } = spec else {
            panic!("a custom task");
        };
        if kind != PIPELINE_CONTROL_KIND {
            assert_eq!(
                serde_json::from_value::<PipelinePageTask>(payload).unwrap(),
                page()
            );
        }
    }
}

#[test]
fn the_kinds_are_distinct_lane_safe_names() {
    let kinds: std::collections::HashSet<_> = PIPELINE_KINDS.iter().collect();
    assert_eq!(kinds.len(), PIPELINE_KINDS.len());
    for kind in PIPELINE_KINDS {
        assert!(crate::lane::is_lane_name(kind), "{kind}");
    }
}

/// One page in flight per pipeline: the group is keyed in the app
/// environment, holds one run, and no manifest group can name it (§3.1).
#[test]
fn a_pipelines_group_holds_one_run_and_no_function_group_can_take_its_key() {
    let scope = format!("{APP}/production");
    let group = pipeline_group(&scope, "github").unwrap();
    assert_eq!(group.key, format!("{APP}/production/pipeline:github"));
    assert_eq!(group.max, 1);
    assert!(group.admits(0));
    assert!(!group.admits(1));

    // Another environment, another pipeline: another group.
    let staging = pipeline_group(&format!("{APP}/staging"), "github").unwrap();
    assert_ne!(staging.key, group.key);
    assert_ne!(pipeline_group(&scope, "slack").unwrap().key, group.key);

    // A function's group is `<app_scope>/<group>` with a name publish
    // accepts. `pipeline:github` is not one, so no function shares the key.
    assert!(!is_group_name("pipeline:github"));
    let spec = GroupSpec {
        group: "pipeline:github".into(),
        max: 1,
    };
    assert_eq!(spec.checked(), None);
}

#[test]
fn a_pipeline_name_that_would_break_the_key_has_no_group() {
    let scope = format!("{APP}/production");
    assert_eq!(pipeline_group(&scope, ""), None);
    assert_eq!(pipeline_group(&scope, "a/b"), None);
}

#[test]
fn a_resource_state_name_is_the_pipeline_key_under_the_app_prefix() {
    let app = Uuid::nil();
    assert_eq!(
        resource_state_name(app, "production", "github", "issues"),
        format!("app:{app}/production/github/issues")
    );
    assert!(
        resource_state_name(app, "production", "github", "issues")
            .starts_with(&resource_state_name(app, "production", "github", ""))
    );
}

#[test]
fn a_pages_key_is_its_identity_and_sits_under_its_runs_scope() {
    let p = page();
    let next = PipelinePageTask {
        page_seq: p.page_seq + 1,
        ..p.clone()
    };
    assert_ne!(p.dedupe_key().as_str(), next.dedupe_key().as_str());
    let scope = PipelinePageTask::run_scope(p.app_id, &p.env, &p.pipeline, p.run_id);
    assert!(
        p.dedupe_key()
            .as_str()
            .starts_with(&format!("{}:", scope.as_str()))
    );
    let other = PipelinePageTask::run_scope(p.app_id, &p.env, &p.pipeline, Uuid::new_v4());
    assert!(!p.dedupe_key().as_str().starts_with(other.as_str()));
}

#[test]
fn the_page_policy_retries_only_a_marked_failure() {
    let policy = page_retry_policy();
    assert_eq!(policy.retry_on, vec![PIPELINE_RETRY_MARKER.to_string()]);
    assert!(policy.max_retries > 0);
}
