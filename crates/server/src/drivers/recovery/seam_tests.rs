//! `build_custom_task_registry` and the task kinds the composition root hands in
//! (`SurfaceSeams::tasks`).

use agentic_core::delegation::TaskAssignment;
use agentic_runtime::worker::{ExecutingTask, TaskExecutor};
use oxy_app_core::seams::TaskSeam;

use super::*;

struct Dummy;

#[async_trait::async_trait]
impl TaskExecutor for Dummy {
    async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        Err("dummy".to_string())
    }
}

fn seam(kind: &'static str) -> TaskSeam {
    TaskSeam {
        kind,
        build: |_| Arc::new(Dummy),
    }
}

fn registry(tasks: &[TaskSeam]) -> Arc<agentic_runtime::worker::CustomTaskRegistry> {
    build_custom_task_registry(
        &sea_orm::DatabaseConnection::default(),
        &PreaggCacheCtx::default(),
        &crate::agentic_surface::CustomTasks::new(
            Arc::from(tasks.to_vec()),
            &crate::router::test_agentic_state(),
        ),
    )
}

/// A kind the composition root hands in is registered, and one it does not hand
/// in is not: the registry knows the seam's kinds and nothing the seam omits,
/// so a queued task of an omitted kind fails as unknown instead of running.
#[test]
fn the_registry_holds_the_kinds_the_seam_hands_in_and_no_others() {
    let handed_in = registry(&[seam("custom_app_staging_migrations")]);
    assert!(handed_in.get("custom_app_staging_migrations").is_some());
    assert!(
        handed_in.get("custom_app_sandbox_teardown").is_none(),
        "a kind absent from the seam must fail as unknown, not be registered by `oxy-app`"
    );
    assert!(
        registry(&[]).get("custom_app_staging_migrations").is_none(),
        "`oxy-app` must not register a custom-app kind itself"
    );
}

/// The in-tree kinds do not depend on the seam.
#[test]
fn the_in_tree_kinds_are_registered_without_the_seam() {
    let reg = registry(&[]);
    assert!(reg.get("preagg_cycle").is_some());
}

/// The health eval and the eval run (depth agentic-4 B2), and the queued chat
/// run, the memory merge and the custom-app ask (B3), need the driver ports,
/// which a seam cannot carry, so this root registers them itself
/// (`driver_tasks`): present with no seam at all.
#[test]
fn the_kinds_that_need_the_drivers_are_registered_without_a_seam() {
    let reg = registry(&[]);
    for kind in crate::drivers::driver_tasks::KINDS {
        assert!(reg.get(kind).is_some(), "`{kind}` is not registered");
    }
}

/// Insights delivery is `oxy-api-metric-monitoring`'s since 2026-11-21: absent
/// without the seam, present once it is handed in. Registering it in-tree as
/// well would let a composition that forgot the seam pass every check here
/// while `require_task_kinds` guards only the seam's list.
#[test]
fn the_anomaly_notify_kind_comes_only_from_the_seam() {
    assert!(
        registry(&[]).get("anomaly_notify").is_none(),
        "`oxy-app` must not register the insights delivery itself"
    );
    assert!(
        registry(&[seam("anomaly_notify")])
            .get("anomaly_notify")
            .is_some()
    );
}
