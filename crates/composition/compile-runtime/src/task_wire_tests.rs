//! Wire compatibility of [`CompileTask`] with the stored `compile` task.
//!
//! The stored forms are `agentic-core`'s `task_kind_wire_tests.rs` compile
//! fixtures, copied (those are `#[cfg(test)]` there): every presence
//! combination of the optional keys. Each must decode into a [`CompileTask`]
//! and be written back as exactly the same bytes, so a row either build
//! queued is one the other reads, and must keep the kind and `source_type`
//! worker selection keys on.

use serde_json::{Value, json};

use agentic_core::task_kind::{COMPILE_GIT_SOURCE_TYPE, COMPILE_SOURCE_TYPE};

use super::*;

const WORKSPACE: &str = "6f1c2a3b-0000-4000-8000-000000000001";
const OWNER: &str = "6f1c2a3b-0000-4000-8000-000000000002";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// The working-copy compile with every key, and the keys a writer may omit.
fn full_working_copy() -> (Value, &'static [&'static str]) {
    (
        json!({
            "type": "compile",
            "workspace_id": WORKSPACE,
            "git_sha": SHA,
            "branch": "main",
            "promote": true,
            "kind": "draft",
            "owner_user_id": OWNER,
        }),
        &["git_sha", "branch", "promote", "kind", "owner_user_id"],
    )
}

/// Every subset of `optional` removed from `full`, `full` itself included,
/// the keys left in their stored order. Rebuilt rather than removed from:
/// with `preserve_order`, `Map::remove` swaps the last key into the gap, and
/// these tests compare bytes.
fn every_presence_combination(full: &Value, optional: &[&str]) -> Vec<Value> {
    let fields = full.as_object().expect("a stored spec is an object");
    for key in optional {
        assert!(fields.contains_key(*key), "fixture lacks optional `{key}`");
    }
    (0u32..(1 << optional.len()))
        .map(|mask| {
            let dropped = |key: &str| {
                optional
                    .iter()
                    .enumerate()
                    .any(|(bit, k)| *k == key && mask & (1 << bit) != 0)
            };
            Value::Object(
                fields
                    .iter()
                    .filter(|(key, _)| !dropped(key.as_str()))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            )
        })
        .collect()
}

fn stored_forms() -> Vec<(Value, &'static str)> {
    let (full, optional) = full_working_copy();
    let mut forms: Vec<(Value, &'static str)> = every_presence_combination(&full, optional)
        .into_iter()
        .map(|form| (form, COMPILE_SOURCE_TYPE))
        .collect();
    forms.push((
        json!({
            "type": "compile",
            "workspace_id": WORKSPACE,
            "git_sha": SHA,
            "from_git": true,
        }),
        COMPILE_GIT_SOURCE_TYPE,
    ));
    forms
}

#[test]
fn every_stored_compile_decodes_and_is_written_back_byte_for_byte() {
    let mut checked = 0;
    for (stored, source_type) in stored_forms() {
        let shim: TaskSpec = serde_json::from_value(stored.clone())
            .unwrap_or_else(|e| panic!("stored form no longer parses: {e}\n{stored}"));
        let task = CompileTask::from_spec(&shim)
            .unwrap_or_else(|e| panic!("stored form does not decode: {e}\n{stored}"));
        let written = task.to_spec().expect("a decoded compile is storable");
        // Bytes, not values: `serde_json` keeps insertion order here, and the
        // stored form is the shim's own serialization.
        assert_eq!(
            serde_json::to_string(&written).unwrap(),
            stored.to_string(),
            "the stored shape changed"
        );
        assert_eq!(written.kind(), TaskKind::COMPILE);
        assert_eq!(written.source_type(), source_type, "{stored}");
        checked += 1;
    }
    // 32 working-copy combinations and the commit compile.
    assert_eq!(checked, 33);
}

/// What each writer queues, spelled out as the stored JSON: the staging
/// branch compile (`request`), the deduped commit compile (`reconcile`, the
/// working-copy one is the same with `from_git` absent) and a promoted main
/// compile with no commit (the shape the admin compile in `oxy-api-previews`
/// still writes through the shim).
#[test]
fn what_the_writers_queue_is_the_stored_form() {
    let workspace_id: Uuid = WORKSPACE.parse().unwrap();
    let cases = [
        (
            CompileTask {
                git_sha: Some(SHA.into()),
                branch: Some("feature/x".into()),
                ..CompileTask::new(workspace_id, RevisionKind::Staging)
            },
            format!(
                r#"{{"type":"compile","workspace_id":"{WORKSPACE}","git_sha":"{SHA}","branch":"feature/x","kind":"staging"}}"#
            ),
        ),
        (
            CompileTask {
                git_sha: Some(SHA.into()),
                branch: Some("main".into()),
                promote: true,
                from_git: true,
                ..CompileTask::new(workspace_id, RevisionKind::Main)
            },
            format!(
                r#"{{"type":"compile","workspace_id":"{WORKSPACE}","git_sha":"{SHA}","branch":"main","promote":true,"kind":"main","from_git":true}}"#
            ),
        ),
        (
            CompileTask {
                promote: true,
                ..CompileTask::new(workspace_id, RevisionKind::Main)
            },
            format!(
                r#"{{"type":"compile","workspace_id":"{WORKSPACE}","promote":true,"kind":"main"}}"#
            ),
        ),
    ];
    for (task, stored) in cases {
        let spec = task.to_spec().unwrap();
        assert_eq!(serde_json::to_string(&spec).unwrap(), stored);
        // The previous build reads it as its own variant.
        assert!(matches!(
            serde_json::from_str::<TaskSpec>(&stored).unwrap(),
            TaskSpec::Compile { .. }
        ));
        assert_eq!(CompileTask::from_spec(&spec).unwrap(), task);
    }
}

#[test]
fn a_task_of_another_kind_is_not_a_compile() {
    let spec = TaskSpec::Custom {
        kind: "compile".into(),
        payload: json!({ "workspace_id": WORKSPACE }),
    };
    let err = CompileTask::from_spec(&spec).unwrap_err();
    assert!(matches!(err, PayloadError::WrongKind { .. }), "{err}");
}

#[test]
fn the_worker_refuses_what_it_cannot_compile() {
    let workspace_id: Uuid = WORKSPACE.parse().unwrap();
    let unknown = CompileTask {
        kind: Some("sideways".into()),
        ..CompileTask::new(workspace_id, RevisionKind::Main)
    };
    assert_eq!(
        unknown.worker_spec(PathBuf::new()).unwrap_err(),
        "unknown revision kind: sideways"
    );
    let ownerless_draft = CompileTask::new(workspace_id, RevisionKind::Draft);
    assert_eq!(
        ownerless_draft.worker_spec(PathBuf::new()).unwrap_err(),
        "draft revision requires owner_user_id"
    );
    let absent_kind = CompileTask {
        kind: None,
        from_git: true,
        ..CompileTask::new(workspace_id, RevisionKind::Main)
    };
    let spec = absent_kind.worker_spec(PathBuf::from("/w")).unwrap();
    assert!(matches!(spec.kind, RevisionKind::Main));
    assert!(spec.from_git);
    assert_eq!(spec.workspace_path, PathBuf::from("/w"));
}
