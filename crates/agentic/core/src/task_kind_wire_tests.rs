//! Wire compatibility of the stored `TaskSpec` (domain AC0a).
//!
//! `agentic_task_queue.spec` (and `agentic_runs.task_metadata.original_spec`)
//! hold a serialized [`TaskSpec`]. A row queued by one build is claimed by
//! another, in both directions: a deploy claims rows the old build queued, and
//! a revert claims rows the new build queued. So every stored form below must
//! (1) parse, (2) serialize back to exactly the same JSON, and (3) name the
//! same [`TaskKind`] and `source_type` it always did. The fixtures are written
//! out by hand as the JSON today's code stores; the round trip is what holds
//! the enum to them.
//!
//! The "property" is exhaustive rather than sampled: for each variant, every
//! subset of its optional keys is removed from the full form and the result
//! must still round-trip unchanged. That is the whole space of presence
//! combinations an older or newer build can write.

use serde_json::{Value, json};

use super::*;
use crate::delegation::{TaskPolicy, TaskSpec};

/// One stored form: the full JSON, the keys a writer may omit, and what the
/// task must dispatch as.
struct Fixture {
    full: Value,
    optional: &'static [&'static str],
    kind: TaskKind,
    source_type: &'static str,
}

fn fixtures() -> Vec<Fixture> {
    vec![
        Fixture {
            full: json!({
                "type": "agent",
                "agent_id": "analytics.agentic.yml",
                "question": "revenue by month",
                "extra": { "output_mode": "sql" },
            }),
            optional: &["extra"],
            kind: TaskKind::AGENT,
            source_type: "analytics",
        },
        // A task still queued for the removed builder copilot: same kind, its
        // own source type (recovery refuses `builder` runs by name).
        Fixture {
            full: json!({
                "type": "agent",
                "agent_id": "__builder__",
                "question": "edit my view",
            }),
            optional: &[],
            kind: TaskKind::AGENT,
            source_type: "builder",
        },
        Fixture {
            full: json!({
                "type": "workflow",
                "workflow_ref": "daily.automation.yml",
                "variables": { "region": "us" },
                "retry_from_run_id": "run-1",
                "cache_enabled": true,
                "body": { "name": "iter", "tasks": [] },
                "initial_render_context": { "schedules": { "value": 1, "index": 0 } },
            }),
            optional: &[
                "variables",
                "retry_from_run_id",
                "cache_enabled",
                "body",
                "initial_render_context",
            ],
            kind: TaskKind::AUTOMATION,
            source_type: "workflow",
        },
        Fixture {
            full: json!({
                "type": "resume",
                "run_id": "run-2",
                "resume_data": {
                    "from_state": "clarifying",
                    "original_input": "revenue?",
                    "trace_id": "trace-1",
                    "stage_data": {},
                    "question": "which year?",
                    "suggestions": ["2025", "2026"],
                },
                "answer": "2026",
            }),
            optional: &[],
            kind: TaskKind::RESUME,
            source_type: "analytics",
        },
        Fixture {
            full: json!({
                "type": "workflow_step",
                "step_config": { "type": "execute_sql", "name": "load" },
                "render_context": { "prior": { "rows": 3 } },
                "workflow_context": { "workspace_path": "/w" },
            }),
            optional: &[],
            kind: TaskKind::AUTOMATION_STEP,
            source_type: "workflow_step",
        },
        Fixture {
            full: json!({
                "type": "workflow_decision",
                "run_id": "run-3",
                "pending_child_answer": {
                    "child_task_id": "run-3.2",
                    "step_index": 2,
                    "step_name": "load",
                    "status": "done",
                    "answer": "ok",
                },
            }),
            optional: &["pending_child_answer"],
            kind: TaskKind::AUTOMATION_DECISION,
            source_type: "workflow",
        },
        Fixture {
            full: json!({
                "type": "custom",
                "kind": "preagg_cycle",
                "payload": { "workspace_id": "00000000-0000-0000-0000-000000000000" },
            }),
            optional: &[],
            kind: TaskKind::CUSTOM,
            source_type: "preagg_cycle",
        },
        Fixture {
            full: json!({
                "type": "airway",
                "pipeline_ref": "toast.airway.yml",
                "variables": { "store": "a" },
                "resources": ["orders", "checks"],
                "backfill_from": "2026-01-01T00:00:00Z",
                "backfill_to": "2026-02-01T00:00:00Z",
                "contract_policy": "require_declared",
                "environment": "sandbox",
            }),
            optional: &[
                "variables",
                "resources",
                "backfill_from",
                "backfill_to",
                "contract_policy",
                "environment",
            ],
            kind: TaskKind::AIRWAY,
            source_type: AIRWAY_SOURCE_TYPE,
        },
        Fixture {
            full: json!({
                "type": "compile",
                "workspace_id": "6f1c2a3b-0000-4000-8000-000000000001",
                "git_sha": "0123456789abcdef0123456789abcdef01234567",
                "branch": "main",
                "promote": true,
                "kind": "draft",
                "owner_user_id": "6f1c2a3b-0000-4000-8000-000000000002",
            }),
            optional: &["git_sha", "branch", "promote", "kind", "owner_user_id"],
            kind: TaskKind::COMPILE,
            source_type: COMPILE_SOURCE_TYPE,
        },
        // A commit compile: same kind and tag, its own source type (selection
        // keys on it).
        Fixture {
            full: json!({
                "type": "compile",
                "workspace_id": "6f1c2a3b-0000-4000-8000-000000000001",
                "git_sha": "0123456789abcdef0123456789abcdef01234567",
                "from_git": true,
            }),
            optional: &[],
            kind: TaskKind::COMPILE,
            source_type: COMPILE_GIT_SOURCE_TYPE,
        },
    ]
}

/// Every subset of `optional` removed from `full`, `full` itself included.
fn every_presence_combination(full: &Value, optional: &[&str]) -> Vec<Value> {
    (0u32..(1 << optional.len()))
        .map(|mask| {
            let mut form = full.clone();
            let map = form.as_object_mut().expect("a stored spec is an object");
            for (bit, key) in optional.iter().enumerate() {
                if mask & (1 << bit) != 0 {
                    assert!(map.remove(*key).is_some(), "fixture lacks optional `{key}`");
                }
            }
            form
        })
        .collect()
}

/// Which variant a spec is. Exhaustive on purpose: a new variant does not
/// compile here until it has a fixture above.
fn variant_index(spec: &TaskSpec) -> usize {
    match spec {
        TaskSpec::Agent { .. } => 0,
        TaskSpec::Automation { .. } => 1,
        TaskSpec::Resume { .. } => 2,
        TaskSpec::AutomationStep { .. } => 3,
        TaskSpec::AutomationDecision { .. } => 4,
        TaskSpec::Custom { .. } => 5,
        TaskSpec::Airway { .. } => 6,
        TaskSpec::Compile { .. } => 7,
    }
}

#[test]
fn every_stored_form_round_trips_to_the_same_json_kind_and_source_type() {
    let mut checked = 0;
    for fixture in fixtures() {
        for stored in every_presence_combination(&fixture.full, fixture.optional) {
            let spec: TaskSpec = serde_json::from_value(stored.clone())
                .unwrap_or_else(|e| panic!("stored form no longer parses: {e}\n{stored}"));
            let written = serde_json::to_value(&spec).expect("a spec serializes");
            assert_eq!(written, stored, "the stored shape changed");
            assert_eq!(spec.kind(), fixture.kind, "{stored}");
            assert_eq!(
                spec.kind().as_str(),
                stored["type"],
                "kind is the stored tag"
            );
            assert_eq!(spec.source_type(), fixture.source_type, "{stored}");
            checked += 1;
        }
    }
    // 2 + 1 + 32 + 1 + 1 + 2 + 1 + 64 + 32 + 1: a fixture or optional key lost
    // from the table above shows up here.
    assert_eq!(checked, 137);
}

#[test]
fn every_variant_and_every_kind_has_a_fixture() {
    let fixtures = fixtures();
    let mut variants: Vec<usize> = fixtures
        .iter()
        .map(|f| variant_index(&serde_json::from_value(f.full.clone()).unwrap()))
        .collect();
    variants.sort_unstable();
    variants.dedup();
    assert_eq!(variants, (0..8).collect::<Vec<_>>());

    let mut kinds: Vec<TaskKind> = fixtures.iter().map(|f| f.kind.clone()).collect();
    kinds.sort();
    kinds.dedup();
    let mut all = TaskKind::ALL.to_vec();
    all.sort();
    assert_eq!(kinds, all, "TaskKind::ALL names exactly the stored tags");
    let mut distinct = all.clone();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        TaskKind::ALL.len(),
        "no kind is listed twice"
    );
}

/// A row whose tag no build knows still fails to parse, so the claim-time
/// refusal for it (`fail_queue_task` in the durable transport) is unchanged.
#[test]
fn an_unknown_tag_does_not_parse() {
    assert!(serde_json::from_value::<TaskSpec>(json!({ "type": "teleport" })).is_err());
    assert!(serde_json::from_value::<TaskSpec>(json!({ "agent_id": "a" })).is_err());
}

/// The labels the coordinator logs are the ones it logged before the move.
#[test]
fn chain_labels_are_unchanged() {
    let labels: Vec<&str> = fixtures()
        .iter()
        .map(|f| {
            serde_json::from_value::<TaskSpec>(f.full.clone())
                .unwrap()
                .chain_label()
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Agent (chain)",
            "Agent (chain)",
            "Automation (chain)",
            "Resume (chain)",
            "AutomationStep (chain)",
            "AutomationDecision (chain)",
            "Custom (chain)",
            "Airway (chain)",
            "Compile (chain)",
            "Compile (chain)",
        ]
    );
}

/// `agentic_task_queue.policy` travels beside the spec; it keeps its shape too.
#[test]
fn a_stored_policy_round_trips() {
    let stored = json!({
        "retry": {
            "max_retries": 2,
            "backoff": { "type": "exponential", "initial_delay_ms": 100, "max_delay_ms": 1000 },
            "retry_on": ["unavailable"],
        },
    });
    let policy: TaskPolicy = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(serde_json::to_value(&policy).unwrap(), stored);
}
