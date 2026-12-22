//! `build_custom_task_registry` and the task kinds the composition root hands in
//! (`SurfaceSeams::tasks`).

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskAssignment;
use agentic_core::task_executor::TaskExecutor;
use oxy_surface_core::seams::TaskSeam;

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

fn tasks(seams: &[TaskSeam]) -> crate::agentic_surface::CustomTasks {
    crate::agentic_surface::CustomTasks::new(
        Arc::from(seams.to_vec()),
        &crate::router::test_agentic_state(),
    )
}

fn registry(seams: &[TaskSeam]) -> Arc<agentic_core::task_executor::CustomTaskRegistry> {
    registry_with(tasks(seams))
}

fn registry_with(
    seams: crate::agentic_surface::CustomTasks,
) -> Arc<agentic_core::task_executor::CustomTaskRegistry> {
    build_custom_task_registry(
        &sea_orm::DatabaseConnection::default(),
        &PreaggCacheCtx::default(),
        &seams,
    )
}

struct NoHost;

#[async_trait::async_trait]
impl oxy_surface_core::decision_seam::DecisionModuleHost for NoHost {
    async fn open(
        &self,
        _req: oxy_surface_core::decision_seam::OpenDecisionModule,
    ) -> Result<
        oxy_surface_core::decision_seam::OpenedModule,
        oxy_surface_core::decision_seam::DecisionHostError,
    > {
        Err(oxy_surface_core::decision_seam::DecisionHostError::Spawn(
            "none".into(),
        ))
    }
}

/// A decision run executes only where the composition root handed in a host to open its
/// module with; without one the kind stays unknown, so the queue retries it elsewhere.
/// The kind itself arrives through the seam (`oxy-api-decision`), never from the driver.
#[test]
fn decision_runs_are_registered_with_a_decision_host_only() {
    use oxy_surface_core::seams::DECISION_RUN_TASK_KIND as KIND;
    assert!(registry(&[]).get(KIND).is_none());
    assert!(
        registry(&[seam(KIND)]).get(KIND).is_none(),
        "no host: the kind must stay unknown so another node claims it"
    );
    let with_host = registry_with(tasks(&[seam(KIND)]).with_decision_host(Arc::new(NoHost)));
    assert!(with_host.get(KIND).is_some());
}

/// The production composition builds the world host wherever it builds the decision host.
#[test]
fn the_production_decision_host_comes_with_a_world_host() {
    let plain = tasks(&[]);
    assert!(plain.decision_host.is_none() && plain.world_host.is_none());
    let production = tasks(&[]).with_production_decision_host();
    assert!(production.decision_host.is_some());
    assert!(
        production.world_host.is_some(),
        "with_production_decision_host must set world_host beside decision_host"
    );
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

/// The staff isolation probe runs through the isolation port this binary
/// holds, so the root registers it itself: present with no seam at all, and a
/// seam that hands it in is refused (`root_kinds`).
#[test]
fn the_isolation_probe_is_registered_without_a_seam() {
    assert!(registry(&[]).get("isolation_probe").is_some());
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

/// The registry's backstop: a kind registered twice panics at build, naming
/// it, whichever registered first; here a seam hands in a kind `driver_tasks`
/// also registers. Without the refusal the later one would silently win. The
/// startup check below refuses this composition first.
#[test]
#[should_panic(expected = "task kind `custom_app_procedure_run` is registered twice")]
fn a_seam_that_hands_in_a_driver_kind_panics_naming_it() {
    let _ = registry(&[seam("custom_app_procedure_run")]);
}

/// `oxy worker` and `oxy serve` refuse to start, naming the kind, when a seam
/// hands in a kind this root registers itself: the registry is rebuilt on
/// every drive, in background loops, so its panic must never be the refusal.
#[test]
fn a_seam_that_hands_in_a_root_kind_fails_the_startup_check_naming_it() {
    use crate::drivers::driver_tasks::root_kinds;
    for kind in root_kinds() {
        let tasks = [seam(kind)];
        for err in [
            crate::router::require_task_kinds(&tasks).unwrap_err(),
            crate::router::require_custom_apps(&oxy_surface_core::seams::SurfaceSeams {
                tasks: tasks.to_vec(),
                ..oxy_surface_core::seams::SurfaceSeams::empty()
            })
            .unwrap_err(),
        ] {
            assert!(
                err.contains(&format!("task kind `{kind}` is registered twice")),
                "{err}"
            );
        }
    }
}

/// The startup check covers exactly what the registry registers with no seam,
/// so a composition that passes it can never reach the registry's panic.
#[test]
fn the_startup_check_names_every_kind_this_root_registers() {
    let reg = registry(&[]);
    let mut registered: Vec<&str> = reg.kinds().collect();
    registered.sort_unstable();
    let mut checked: Vec<&str> = crate::drivers::driver_tasks::root_kinds().collect();
    checked.sort_unstable();
    assert_eq!(registered, checked);
}
