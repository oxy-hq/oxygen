//! A custom app's ask, recovered through the resolver production recovery
//! uses whole: `oxy-api-custom-apps`' `CallerRunResolver` over
//! `oxy-api-previews`' `PreviewRunResolver`, composed as
//! `drivers::run_resolver` composes them.
//!
//! - the caller cases, from `oxy-api-custom-apps`' `custom_app_agent_ask_caller`:
//!   a started ask is driven as the caller the gate authenticated, a run that
//!   records no caller keeps the tick's platform, and one whose caller cannot
//!   be rebuilt is never handed the tick's instead;
//! - the staging case, from its `staging_agent_ask`: a staging ask's run is
//!   stamped, and recovery retires it rather than drive it on production.
//!
//! Here since depth E6 (5/5): the preview resolver left the workspace runtime
//! for `oxy-api-previews`, so these cases need two surfaces, and a surface may
//! not depend on another, not even for tests (`internal-docs/domain-boundaries.md`
//! S3). They build on that group's fixtures, `#[path]`-included at this
//! group's root (`main.rs`), and on the shared caller and staging fixtures the
//! cases left there use too.

use std::sync::Arc;

use agentic_pipeline::platform::preview_stamp::{INTERRUPTED, RUN_STAMP, stamp};
use agentic_pipeline::platform::{IdentityResolver, PlatformContext, RunPlatformResolver};
use oxy_api_custom_apps_agent::agent_ask::caller::{CallerRunResolver, RUN_CALLER_KEY, RunCaller};
use oxy_api_custom_apps_agent::agent_ask_staging::ask_scope;
use sea_orm::DatabaseConnection;
use serde_json::json;
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_agent_ask_caller_fixture::{
    gate, root_with, started_run, tick_platform, workspace_with_an_agent,
};
use crate::custom_app_functions_fixture::seeded_tenant;
use crate::staging_agent_ask_fixture::{
    HOST, app, gate_guest, guest, make_guest_staff, on_host, platform, staging_host, working_copy,
};

/// The resolver production recovery uses (`oxy_server::drivers::run_resolver`'s
/// composition): the caller resolver over the preview resolver, on the
/// unconfigured preview Airhouse and this group's host ports. The two
/// resolvers live in sibling surfaces since depth E6 (5/5), so it is composed
/// here as `oxy-server` composes it.
fn production_resolver(db: &DatabaseConnection) -> Arc<dyn RunPlatformResolver> {
    let host = oxy_workspace_runtime::runtime_host::RuntimeHost::new(
        oxy_workspace_runtime::runtime_host::RuntimeHostParts {
            compile: oxy_server::runtime_host::compile_host(),
            dispatcher: crate::no_compiles::factory(),
            monitoring: crate::no_monitoring::adapters(),
            revisions: oxy_compile_runtime::compiled_revisions(),
            pool_ceiling: oxy_surface_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
            workspace_opener: crate::workspace_ports::workspace_opener(),
            local_duckdb: crate::workspace_ports::local_duckdb(),
            feature_flags: crate::workspace_ports::feature_flags(),
            metric_usage: crate::workspace_ports::metric_usage(),
            llm_call_gate: crate::open_llm_gate::gate(),
        },
    );
    CallerRunResolver::shared(
        db,
        oxy_api_previews::preview_runtime::PreviewRunResolver::shared(
            db,
            crate::unconfigured_preview_airhouse::UnconfiguredPreviewAirhouse::shared(),
            oxy_server::surface_contexts::previews::PreviewContextsAdapter::port(host.clone()),
            agentic_runtime::state::RunObservers::none(),
            std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
        ),
        oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(host.clone()),
    )
}

/// The state a handler builds its project context from: the real ports.
fn handler_state() -> oxy_server::app_state::AppState {
    oxy_server::app_state::bare_app_state(oxy_server::app_state::BareAppStateParts {
        authz: oxy_access::enforcer(),
        compile_host: oxy_server::runtime_host::compile_host(),
        compile_dispatcher: crate::no_compiles::factory(),
        monitoring: crate::no_monitoring::adapters(),
        compiled_revisions: oxy_compile_runtime::compiled_revisions(),
        workspace_opener: crate::workspace_ports::workspace_opener(),
        local_duckdb: crate::workspace_ports::local_duckdb(),
        feature_flags: crate::workspace_ports::feature_flags(),
        metric_usage: crate::workspace_ports::metric_usage(),
        tenancy: crate::workspace_ports::tenancy_membership(),
        platform_db: crate::workspace_ports::platform_db(),
    })
}

#[tokio::test]
async fn a_started_ask_is_driven_by_recovery_as_the_caller_the_gate_authenticated() {
    let f = workspace_with_an_agent().await;
    let root = started_run(&f).await;

    let gate = gate(f.workspace_id).await;
    let handler_context =
        oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(
            oxy_server::surface_contexts::host_of(&handler_state()),
        )
        .context(gate.gated())
        .await
        .unwrap_or_else(|_| panic!("the handler's context builds"));
    assert_eq!(handler_context.subject(), Some(f.t.guest_id));
    assert_eq!(handler_context.role(), None);

    // The start wrote who asked beside the pipeline's own keys, in the row it
    // inserted.
    let metadata = root.metadata.clone().expect("the run has metadata");
    assert_eq!(
        metadata[RUN_CALLER_KEY],
        RunCaller::of(&gate.gated()).to_metadata(),
        "metadata: {metadata}"
    );
    assert_eq!(
        metadata[RUN_CALLER_KEY],
        json!({ "user_id": f.t.guest_id }),
        "a live request records the caller and no pin"
    );
    assert_eq!(metadata["agent_id"], "ask", "metadata: {metadata}");

    // The identity recovery drives it with is the handler's, not the tick's.
    let resolver = CallerRunResolver::new(
        f.t.db.clone(),
        Arc::new(IdentityResolver),
        oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(
            oxy_workspace_runtime::runtime_host::RuntimeHost::new(
                oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                    compile: oxy_server::runtime_host::compile_host(),
                    dispatcher: crate::no_compiles::factory(),
                    monitoring: crate::no_monitoring::adapters(),
                    revisions: oxy_compile_runtime::compiled_revisions(),
                    pool_ceiling: oxy_surface_core::config::BootConfig::current()
                        .airhouse_pool
                        .ceiling(),
                    workspace_opener: crate::workspace_ports::workspace_opener(),
                    local_duckdb: crate::workspace_ports::local_duckdb(),
                    feature_flags: crate::workspace_ports::feature_flags(),
                    metric_usage: crate::workspace_ports::metric_usage(),
                    llm_call_gate: crate::open_llm_gate::gate(),
                },
            ),
        ),
    );
    let driven = resolver
        .caller_platform(&root)
        .await
        .expect("the recorded caller's context builds")
        .expect("a run that records its caller is driven as that caller");
    assert_eq!(driven.subject(), handler_context.subject(), "subject");
    assert_eq!(driven.role(), handler_context.role(), "role");
    assert_eq!(
        driven.platform().compiled_revision(),
        handler_context.platform().compiled_revision(),
        "the revision it reads"
    );

    // And production's resolver hands recovery that context in place of the
    // tick's own platform, which belongs to another workspace here.
    let (tick, _dir) = tick_platform().await;
    assert_ne!(tick.workspace_id(), f.workspace_id);
    let resolved = production_resolver(&f.t.db)
        .platform_for(&root, tick.clone())
        .await
        .expect("resolves");
    assert!(
        !Arc::ptr_eq(&resolved, &tick),
        "a recorded ask must not be driven on the tick's subject-less platform"
    );
    assert_eq!(resolved.workspace_id(), f.workspace_id);
}

/// Every run that is not a custom-app ask — chat, a schedule, an ask started
/// before the record existed — stays on the platform it was driven on before.
#[tokio::test]
async fn a_run_with_no_recorded_caller_keeps_the_ticks_platform() {
    let f = workspace_with_an_agent().await;
    let root = root_with(&f.t.db, f.workspace_id, json!({ "agent_id": "ask" })).await;
    let (tick, _dir) = tick_platform().await;

    let resolved = production_resolver(&f.t.db)
        .platform_for(&root, tick.clone())
        .await
        .expect("resolves");
    assert!(Arc::ptr_eq(&resolved, &tick));
}

/// A record that cannot be read, and a caller whose workspace is gone, leave
/// the root undriven. Neither falls back to the tick's platform.
#[tokio::test]
async fn a_caller_that_cannot_be_rebuilt_is_never_replaced_by_the_tick() {
    let f = workspace_with_an_agent().await;
    let (tick, _dir) = tick_platform().await;
    let resolver = production_resolver(&f.t.db);

    let unreadable = root_with(
        &f.t.db,
        f.workspace_id,
        json!({ "agent_id": "ask", RUN_CALLER_KEY: "someone" }),
    )
    .await;
    let error = resolver
        .platform_for(&unreadable, tick.clone())
        .await
        .err()
        .expect("an unreadable record is not driven");
    assert!(error.contains("unreadable"), "{error}");

    let caller = RunCaller {
        user_id: f.t.guest_id,
        staging_pin: None,
    };
    let orphan = root_with(
        &f.t.db,
        Uuid::new_v4(),
        json!({ "agent_id": "ask", RUN_CALLER_KEY: caller.to_metadata() }),
    )
    .await;
    let error = resolver
        .platform_for(&orphan, tick.clone())
        .await
        .err()
        .expect("a run whose workspace is gone is not driven");
    assert!(error.contains("no longer exists"), "{error}");
}

#[tokio::test]
async fn a_staging_ask_run_is_stamped_and_recovery_retires_it() {
    // bca: suppress(abc) -- the recovery entry points take a required custom-task
    // registry since domain AC0a part 2: the bare `None` this passed is now a call
    let t = seeded_tenant().await;
    let slug = "stg-ask-stamp";
    let app_id = app(&t, slug).await;
    make_guest_staff();
    let hold = ask_scope(
        oxy_custom_apps_host::staging_held::held_log(),
        &t.db,
        &on_host(&staging_host(&t, slug)),
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .ok()
    .flatten()
    .expect("a staging hold");
    let root = working_copy();
    let held: Arc<dyn PlatformContext> = platform(&t, Some(hold), root.path()).await;

    // Its own workspace id, so recovery here touches this run alone. No
    // workspace has that id, so the caller recorded below can never be
    // rebuilt: the run must still be retired, not skipped on every tick.
    let run_ws = Uuid::new_v4();
    let mut metadata = json!({ "agent_id": "analytics" });
    stamp(held.as_ref(), &mut metadata);
    assert_eq!(metadata[RUN_STAMP]["app_id"], json!(app_id), "{metadata}");
    // What `start_ask` records next to the stamp since #3475.
    metadata[RUN_CALLER_KEY] = RunCaller {
        user_id: guest(&t).id,
        staging_pin: None,
    }
    .to_metadata();
    let run_id = format!("ask-{}", Uuid::new_v4().simple());
    agentic_runtime::crud::insert_run(
        &t.db,
        &run_id,
        "q",
        None,
        "analytics",
        Some(metadata),
        run_ws,
    )
    .await
    .expect("insert the run as start_analytics does");

    // A restart: production's platform, every root resumed.
    let production: Arc<dyn PlatformContext> = platform(&t, None, root.path()).await;
    agentic_pipeline::recovery::recover_active_runs(
        t.db.clone(),
        Arc::new(agentic_runtime::state::RuntimeState::telling_nobody()),
        production,
        // The resolver production recovery uses, not a stand-in.
        CallerRunResolver::shared(
            &t.db,
            oxy_api_previews::preview_runtime::PreviewRunResolver::shared(
                &t.db,
                crate::unconfigured_preview_airhouse::UnconfiguredPreviewAirhouse::shared(),
                oxy_server::surface_contexts::previews::PreviewContextsAdapter::port(HOST.clone()),
                agentic_runtime::state::RunObservers::none(),
                std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
            ),
            oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(
                HOST.clone(),
            ),
        ),
        Arc::new(agentic_core::task_router::NoopTaskRouter),
        Some(run_ws),
        agentic_core::task_executor::CustomTaskRegistry::without_host_kinds(),
        agentic_pipeline::recovery::DrivePolicy::ALL,
    )
    .await;

    let row = agentic_runtime::crud::get_run(&t.db, &run_id)
        .await
        .unwrap()
        .expect("run");
    assert_eq!(row.task_status.as_deref(), Some("failed"), "{row:?}");
    assert!(
        row.error_message.unwrap_or_default().contains(INTERRUPTED),
        "retired, never driven on production"
    );
}
