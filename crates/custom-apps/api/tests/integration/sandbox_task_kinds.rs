//! The four task kinds a sandbox queues, `custom_app_sandbox_teardown`,
//! `custom_app_sandbox_migrations`, `custom_app_sandbox_oltp` and
//! `custom_app_env_oltp_branch`, and the app events relay
//! (`app_events_relay`): each is
//! handed to the worker fleet by `oxy-server`,
//! and each is filed as a platform daemon wherever a daemon is told from the
//! tenant's own work. Source scans — the registry and two of the three lists
//! are private to their crates.

/// The task kinds `oxy-server` hands the worker fleet (`SurfaceSeams::tasks`),
/// read from `custom_apps_seams::tasks` with whitespace removed. The registry
/// builder in `oxy-app` registers whatever it is handed, so the kind is named
/// here, not there; `custom_app_functions_manual_run_guards` pins that the
/// builder registers every seam and that `surface_seams` fills the field.
fn handed_in_tasks() -> String {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../server/src/custom_apps_seams.rs"),
    )
    .expect("read crates/server/src/custom_apps_seams.rs");
    let from = source
        .find("fn tasks(")
        .expect("`custom_apps_seams::tasks` is gone");
    let body = &source[from..];
    let body = &body[..body
        .find("fn background(")
        .expect("`background` follows `tasks`")];
    body.split_whitespace().collect()
}

/// A sandbox's task kinds and the app events relay are filed as platform
/// daemons everywhere a daemon is told from the tenant's own work: the
/// coordinator's run feed (backend and frontend lists, which must agree) and
/// workspace health — a failed teardown or relay must never mark a
/// customer's workspace unhealthy.
#[test]
fn the_sandbox_and_relay_task_kinds_are_platform_daemons_in_every_list() {
    use oxy_server::custom_apps_data_door::app_events::relay::RELAY_KIND;
    use oxy_server::custom_apps_data_door::app_events::table_watch::TASK_KIND as TABLE_WATCH_KIND;
    use oxy_server::custom_apps_data_door::oltp_changes::relay::RELAY_KIND as OLTP_CHANGES_RELAY_KIND;
    use oxy_server::custom_apps_environments_door::custom_apps_env_branch::task::ENV_OLTP_BRANCH_KIND;
    use oxy_server::custom_apps_environments_door::custom_apps_sandboxes::migrations_task::SANDBOX_MIGRATIONS_KIND;
    use oxy_server::custom_apps_environments_door::custom_apps_sandboxes::oltp_task::SANDBOX_OLTP_KIND;
    use oxy_server::custom_apps_environments_door::custom_apps_sandboxes::teardown::SANDBOX_TEARDOWN_KIND;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for (file, list) in [
        (
            "../../agentic/runtime/src/lifecycle/crud/system_sources.rs",
            "pub const SYSTEM_SOURCE_TYPES: &[&str] = &[",
        ),
        (
            "../../agentic/core/src/customer_runs.rs",
            "const NON_WORKSPACE_RUN_SOURCES: &[&str] = &[",
        ),
        (
            "../../../web-app/src/pages/ide/coordinator/components/constants.ts",
            "const SYSTEM_SOURCE_TYPES: readonly string[] = [",
        ),
    ] {
        let source = std::fs::read_to_string(root.join(file)).expect(file);
        let start = source
            .find(list)
            .unwrap_or_else(|| panic!("{file} no longer declares `{list}`"));
        let body = &source[start..];
        let body = &body[..body.find("];").expect("the list ends")];
        for kind in [
            SANDBOX_TEARDOWN_KIND,
            SANDBOX_MIGRATIONS_KIND,
            SANDBOX_OLTP_KIND,
            ENV_OLTP_BRANCH_KIND,
            RELAY_KIND,
            OLTP_CHANGES_RELAY_KIND,
            TABLE_WATCH_KIND,
        ] {
            assert!(
                body.contains(&format!("\"{kind}\"")),
                "{file}: `{kind}` is missing from the daemon list"
            );
        }
    }
}

/// The worker fleet runs a sandbox's migrations only if `oxy-server` hands in
/// their kind.
#[test]
fn the_migrations_executor_is_registered_for_its_kind() {
    let squeezed = handed_in_tasks();
    assert!(
        squeezed.contains(
            "TaskSeam{kind:migrations_task::SANDBOX_MIGRATIONS_KIND,\
             build:|deps|{Arc::new(migrations_task::SandboxMigrationsExecutor{db:deps.db.clone(),})},}"
        ),
        "`custom_apps_seams::tasks` no longer hands in \
         the executor for SANDBOX_MIGRATIONS_KIND"
    );
}

/// The worker fleet creates, seeds and migrates a sandbox's OLTP schema only
/// if `oxy-server` hands in its kind.
#[test]
fn the_oltp_schema_executor_is_registered_for_its_kind() {
    let squeezed = handed_in_tasks();
    assert!(
        squeezed.contains(
            "TaskSeam{kind:oltp_task::SANDBOX_OLTP_KIND,\
             build:|deps|{Arc::new(oltp_task::SandboxOltpExecutor{db:deps.db.clone(),})},}"
        ),
        "`custom_apps_seams::tasks` no longer hands in \
         the executor for SANDBOX_OLTP_KIND"
    );
}

/// The worker fleet cuts, resets and migrates a sandbox's own OLTP branch only
/// if `oxy-server` hands in its kind.
#[test]
fn the_env_branch_executor_is_registered_for_its_kind() {
    let squeezed = handed_in_tasks();
    assert!(
        squeezed.contains(
            "TaskSeam{kind:env_branch_task::ENV_OLTP_BRANCH_KIND,\
             build:|deps|{Arc::new(env_branch_task::EnvBranchExecutor{db:deps.db.clone(),})},}"
        ),
        "`custom_apps_seams::tasks` no longer hands in \
         the executor for ENV_OLTP_BRANCH_KIND"
    );
}

/// Published events leave an org's outbox only if `oxy-server` hands in the
/// relay's kind.
#[test]
fn the_relay_executor_is_registered_for_its_kind() {
    let squeezed = handed_in_tasks();
    assert!(
        squeezed.contains(
            "TaskSeam{kind:app_events_relay::RELAY_KIND,\
             build:|deps|{Arc::new(app_events_relay::RelayExecutor{db:deps.db.clone(),\
             queue:crate::runtime_host::task_queue(),})},}"
        ),
        "`custom_apps_seams::tasks` no longer hands in the executor for RELAY_KIND"
    );
}

/// The worker fleet runs the task only if `oxy-server` hands in its kind.
#[test]
fn the_teardown_executor_is_registered_for_its_kind() {
    let squeezed = handed_in_tasks();
    assert!(
        squeezed.contains(
            "TaskSeam{kind:teardown::SANDBOX_TEARDOWN_KIND,\
             build:|deps|{Arc::new(teardown::SandboxTeardownExecutor{db:deps.db.clone(),\
             publisher:custom_apps_publisher(),})},}"
        ),
        "`custom_apps_seams::tasks` no longer hands in \
         the executor for SANDBOX_TEARDOWN_KIND"
    );
}
