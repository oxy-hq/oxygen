use agentic_core::delegation::NO_CLAIM;
use serde_json::{Value, json};

use super::*;

fn page_payload() -> Value {
    json!({
        "app_id": "6f1c2b9e-1d3a-4c5e-8f00-0a1b2c3d4e5f",
        "env": "production",
        "pipeline": "github",
        "run_id": "0b5d8a51-7c2e-4f3a-9b1d-2e3f4a5b6c7d",
        "resource": "issues",
        "chunk": 0,
        "page_seq": 1,
        "epoch": 0,
    })
}

fn control_payload() -> Value {
    json!({
        "app_id": "6f1c2b9e-1d3a-4c5e-8f00-0a1b2c3d4e5f",
        "env": "production",
        "pipeline": "github",
        "action": "rewind",
        "request_id": "a0a1a2a3-b4b5-4c6c-9d7d-e8e9f0f1f2f3",
    })
}

fn assignment(kind: &str, payload: Value) -> TaskAssignment {
    TaskAssignment {
        task_id: "task-1".into(),
        parent_task_id: None,
        run_id: "run-1".into(),
        spec: TaskSpec::Custom {
            kind: kind.into(),
            payload,
        },
        policy: None,
        claim_epoch: NO_CLAIM,
    }
}

/// An executor standing in for the page executor, which needs a database.
struct NeverRuns;

#[async_trait]
impl TaskExecutor for NeverRuns {
    async fn execute(&self, _: TaskAssignment) -> Result<ExecutingTask, String> {
        Err("never runs".into())
    }
}

fn registry() -> CustomTaskRegistry {
    let mut reg = CustomTaskRegistry::new();
    register(&mut reg, Arc::new(NeverRuns), Arc::new(NeverRuns));
    reg
}

/// The error `kind`'s registered executor fails `assignment` with. It must
/// fail: a built-in page never completes in this release.
async fn refusal(kind: &str, assignment: TaskAssignment) -> String {
    let reg = registry();
    let exec = reg.get(kind).expect("the kind is registered");
    match exec.execute(assignment).await {
        Ok(_) => panic!("`{kind}` ran a task; this release must refuse it"),
        Err(why) => why,
    }
}

#[tokio::test]
async fn the_refused_kinds_refuse_a_well_formed_task() {
    for kind in REFUSED {
        assert_eq!(
            refusal(kind, assignment(kind, page_payload())).await,
            not_built(kind)
        );
    }
}

/// A task the kind cannot parse says so, rather than the not-built refusal
/// that would hide a writer's bug.
#[tokio::test]
async fn a_task_whose_payload_does_not_parse_says_so() {
    let mut no_epoch = page_payload();
    no_epoch.as_object_mut().unwrap().remove("epoch");
    for (kind, payload) in [(PIPELINE_PAGE_BUILTIN_KIND, no_epoch)] {
        let why = refusal(kind, assignment(kind, payload)).await;
        assert!(
            why.starts_with(&format!("{kind}: the payload does not parse")),
            "{why}"
        );
    }
}

/// The control kind runs the executor the root hands in, not a refusal.
#[tokio::test]
async fn the_control_kind_runs_the_executor_handed_in() {
    let reg = registry();
    let exec = reg.get(PIPELINE_CONTROL_KIND).expect("registered");
    let assignment = assignment(PIPELINE_CONTROL_KIND, control_payload());
    match exec.execute(assignment).await {
        Err(why) => assert_eq!(why, "never runs"),
        Ok(_) => panic!("the stand-in never runs"),
    }
}

#[test]
fn every_pipeline_kind_is_registered() {
    let reg = registry();
    for kind in KINDS {
        assert!(reg.get(kind).is_some(), "`{kind}` is not registered");
    }
    for runs in [PIPELINE_PAGE_KIND, PIPELINE_CONTROL_KIND] {
        assert!(!REFUSED.contains(&runs), "`{runs}` runs now");
    }
}

#[test]
fn the_root_registers_every_pipeline_kind_once() {
    assert_eq!(
        KINDS.to_vec(),
        agentic_core::pipeline_task::PIPELINE_KINDS.to_vec()
    );
    for kind in KINDS {
        assert!(
            super::super::driver_tasks::KINDS.contains(&kind),
            "`{kind}` is not in driver_tasks::KINDS"
        );
    }
}
