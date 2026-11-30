//! `CustomTaskRegistry`: registration, the duplicate refusal and the
//! test-only swap.

use super::super::ExecutingTask;
use super::*;
use agentic_core::delegation::TaskAssignment;
use async_trait::async_trait;

struct Dummy;
#[async_trait]
impl TaskExecutor for Dummy {
    async fn execute(&self, _a: TaskAssignment) -> Result<ExecutingTask, String> {
        Err("dummy".into())
    }
}

#[test]
fn register_and_get() {
    let mut reg = CustomTaskRegistry::new();
    reg.register("health_eval_workspace", Arc::new(Dummy));
    assert!(reg.get("health_eval_workspace").is_some());
    assert!(reg.get("nope").is_none());
}

/// A kind registered twice is refused, naming it.
#[test]
#[should_panic(expected = "task kind `health_eval_workspace` is registered twice")]
fn a_second_registration_of_a_kind_panics() {
    let mut reg = CustomTaskRegistry::new();
    reg.register("health_eval_workspace", Arc::new(Dummy));
    reg.register("health_eval_workspace", Arc::new(Dummy));
}

/// `replace` swaps an existing executor and registers nothing new.
#[test]
fn replace_swaps_only_a_registered_kind() {
    let mut reg = CustomTaskRegistry::new();
    assert!(
        reg.replace("health_eval_workspace", Arc::new(Dummy))
            .is_none()
    );
    assert!(reg.get("health_eval_workspace").is_none());
    reg.register("health_eval_workspace", Arc::new(Dummy));
    assert!(
        reg.replace("health_eval_workspace", Arc::new(Dummy))
            .is_some()
    );
    assert!(reg.get("health_eval_workspace").is_some());
}
