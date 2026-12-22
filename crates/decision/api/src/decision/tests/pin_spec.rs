//! Review M1: a re-claim proves it read the same spec as the first start, not only the same
//! loader answers and module: the same definition and the same control schema.

use entity::decision_runs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::super::definition::{from_rows, hash_json};
use super::super::pin::{self, CONTROL_SCHEMA_CHANGED, INPUTS_CHANGED, PinStep, SPEC_CHANGED};
use super::super::store::PinnedInputs;
use super::stored_spec::newer;

/// A run its first attempt pinned with spec `spec-a`.
fn pinned_row() -> decision_runs::Model {
    serde_json::from_value(json!({
        "run_id": "6f9619ff-8b86-d011-b42d-00c04fc964ff",
        "workspace_id": "6f9619ff-8b86-d011-b42d-00c04fc96400",
        "revision_id": "6f9619ff-8b86-d011-b42d-00c04fc96401",
        "decision_name": "restock",
        "app_slug": "restock",
        "environment": "production",
        "mode": "optimize",
        "status": "running",
        "seed": 7,
        "spec_hash": "spec-a",
        "control_schema_revision": "rev:control-a",
        "module_hash": "module",
        "initial_state_hash": "initial",
        "current_parameters_hash": "current",
        "inputs_as_of": {},
        "parameter_space": {},
        "budgets": {},
        "request": {},
        "sensitivity": null,
        "batches_done": 2,
        "batches_planned": null,
        "partial_reason": null,
        "detail_status": null,
        "error": null,
        "queued_at": "2026-11-09T00:00:00+00:00",
        "started_at": "2026-11-09T00:00:01+00:00",
        "finished_at": null,
    }))
    .expect("a run row")
}

fn read_now(spec_hash: &str, initial_state_hash: &str) -> PinnedInputs {
    PinnedInputs {
        seed: 7,
        spec_hash: spec_hash.into(),
        control_schema_revision: Some("rev:control-a".into()),
        module_hash: "module".into(),
        initial_state_hash: initial_state_hash.into(),
        current_parameters_hash: "current".into(),
        inputs_as_of: Value::Null,
        parameter_space: Value::Null,
        issued_at: chrono::DateTime::UNIX_EPOCH,
    }
}

#[test]
fn decision_resume_with_another_spec_is_refused() {
    let row = pinned_row();
    assert_eq!(
        pin::compare(&row, &read_now("spec-a", "initial")),
        PinStep::Same
    );
    assert_eq!(
        pin::compare(&row, &read_now("spec-b", "initial")),
        PinStep::Changed(SPEC_CHANGED),
        "a recompile of the same revision that changed the spec is not resumed"
    );
    assert_eq!(
        pin::compare(&row, &read_now("spec-a", "other")),
        PinStep::Changed(INPUTS_CHANGED)
    );
}

/// A recompile that changed only the `*.control.yml` the decision names: its definition
/// hashes the same, but the spec it resolves to does not.
#[test]
fn decision_resume_with_another_control_schema_is_refused() {
    let row = pinned_row();
    let mut now = read_now("spec-a", "initial");
    now.control_schema_revision = Some("rev:control-b".into());
    assert_eq!(
        pin::compare(&row, &now),
        PinStep::Changed(CONTROL_SCHEMA_CHANGED)
    );
    now.control_schema_revision = None;
    assert_eq!(
        pin::compare(&row, &now),
        PinStep::Changed(CONTROL_SCHEMA_CHANGED),
        "a control schema the decision stopped naming is a change too"
    );
}

/// DE-14 review F1: a binary that drops a key it does not know runs a different spec from
/// one that reads the row whole, so neither may resume a run the other started, or one
/// answer would mix batches of both. Two reads that drop the same keys agree.
#[test]
fn decision_resume_across_a_lenient_and_a_whole_read_of_one_row_is_refused() {
    let (def, control) = newer();
    let read = || from_rows(Uuid::nil(), "stored", &def, Some(control.clone())).unwrap();
    let lenient = read();
    let now = |spec_hash: &str| PinnedInputs {
        control_schema_revision: lenient.control_schema_revision.clone(),
        ..read_now(spec_hash, "initial")
    };
    let mut run = pinned_row();
    run.control_schema_revision = lenient.control_schema_revision.clone();
    // Started by a binary that knows every key: it pins the row's own hash.
    run.spec_hash = hash_json(&def);
    assert_eq!(
        pin::compare(&run, &now(&lenient.spec_hash)),
        PinStep::Changed(SPEC_CHANGED)
    );
    // Started by one that dropped the keys, resumed by one that knows them.
    run.spec_hash = lenient.spec_hash.clone();
    assert_eq!(
        pin::compare(&run, &now(&hash_json(&def))),
        PinStep::Changed(SPEC_CHANGED)
    );
    assert_eq!(pin::compare(&run, &now(&read().spec_hash)), PinStep::Same);
}
