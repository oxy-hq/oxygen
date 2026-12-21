//! `TaskRegistry` (in `agentic_core::task_executor` since domain AC1a), as the
//! worker starts a task through it: dispatch by kind, the duplicate refusal, and the fail-closed
//! path for a kind nobody registered.

use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::{DuplicateTaskKind, TaskRegistry};
use agentic_core::task_kind::TaskKind;
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use super::start::{Started, start_task};
use super::*;

/// Fails with its own name, so a test can tell which executor ran.
struct Named(&'static str);
#[async_trait]
impl TaskExecutor for Named {
    async fn execute(&self, _a: TaskAssignment) -> Result<ExecutingTask, String> {
        Err(self.0.to_string())
    }
}

fn assignment(spec: TaskSpec) -> TaskAssignment {
    TaskAssignment {
        task_id: "run-1".into(),
        parent_task_id: None,
        run_id: "run-1".into(),
        spec,
        policy: None,
        claim_epoch: NO_CLAIM,
    }
}

fn agent() -> TaskSpec {
    TaskSpec::Agent {
        agent_id: "a.agentic.yml".into(),
        question: "q".into(),
        extra: None,
    }
}

fn airway() -> TaskSpec {
    TaskSpec::Airway {
        pipeline_ref: "p.airway.yml".into(),
        variables: None,
        resources: Vec::new(),
        backfill_from: None,
        backfill_to: None,
        contract_policy: None,
        environment: None,
    }
}

async fn error_of(reg: &TaskRegistry, spec: TaskSpec) -> String {
    match reg.execute(assignment(spec)).await {
        Ok(_) => panic!("the test executors never start a task"),
        Err(e) => e,
    }
}

#[tokio::test]
async fn a_task_runs_on_the_executor_registered_for_its_kind() {
    let mut reg = TaskRegistry::new();
    reg.register(TaskKind::AGENT, Arc::new(Named("agent executor")))
        .unwrap();
    reg.register(TaskKind::AIRWAY, Arc::new(Named("airway executor")))
        .unwrap();
    assert_eq!(error_of(&reg, agent()).await, "agent executor");
    assert_eq!(error_of(&reg, airway()).await, "airway executor");
}

/// A second registration of a kind is refused, naming it, and the first
/// executor stays.
#[tokio::test]
async fn a_kind_registered_twice_is_refused() {
    let mut reg = TaskRegistry::new();
    reg.register(TaskKind::AGENT, Arc::new(Named("first")))
        .unwrap();
    let refused = reg
        .register(TaskKind::AGENT, Arc::new(Named("second")))
        .unwrap_err();
    assert_eq!(refused, DuplicateTaskKind(TaskKind::AGENT));
    assert_eq!(refused.to_string(), "task kind `agent` is registered twice");
    assert_eq!(error_of(&reg, agent()).await, "first");
}

/// A kind nobody registered is refused by the registry itself...
#[tokio::test]
async fn an_unregistered_kind_is_an_error_naming_it() {
    let mut reg = TaskRegistry::new();
    reg.register(TaskKind::AGENT, Arc::new(Named("agent executor")))
        .unwrap();
    assert_eq!(
        error_of(&reg, airway()).await,
        "no executor is registered for task kind `airway`"
    );
}

/// ...and the worker turns that refusal into the task's `Failed` outcome, so
/// the run ends visibly: not dropped, not done, not left waiting.
#[tokio::test]
async fn the_worker_fails_a_task_whose_kind_is_unregistered() {
    let reg = TaskRegistry::new();
    let no_limit = super::limit::Deadline::starting_now(None);
    let started = start_task(
        &reg,
        assignment(airway()),
        &CancellationToken::new(),
        &no_limit,
    )
    .await;
    match started {
        Started::Ended(outcome) => match *outcome {
            TaskOutcome::Failed(msg) => {
                assert_eq!(msg, "no executor is registered for task kind `airway`");
            }
            other => panic!("expected Failed, got {other:?}"),
        },
        Started::Running(_) => panic!("an unregistered kind must not start"),
    }
}
