//! A custom app's ask records who asked, and whatever drives it without its
//! request drives it as that caller:
//! `POST /api/projects/{id}/agents/{aid}/asks` writes the caller onto the run
//! in the insert that creates it, and `CallerRunResolver` — the resolver
//! `drivers::recovery` hands every recovery entry point — rebuilds the context
//! the handler had from that record.
//!
//! The comparison is against the context the gate builds for the same
//! request, with a driver tick's own subject-less platform as the control:
//! that is the platform `airhouse_managed` mints a system Admin for, where the
//! handler's (subject, no role) mints the caller's Reader.
//!
//! The ask here never answers: the workspace configures no database, so the
//! pipeline refuses to build. What is under test is the row the start
//! inserted first and the platform recovery would pick for it.
//!
//! The cases that drive production's resolver whole (the caller resolver over
//! the preview resolver) are `oxy-server`'s `custom_app_ask_recovery` since
//! depth E6 (5/5): the preview resolver is `oxy-api-previews`', and a surface
//! may not depend on another, not even for tests. Their shared helpers are in
//! `custom_app_agent_ask_caller_fixture`.
//!
//! **Needs** Postgres only.

use std::sync::Arc;

use agentic_automation::WorkspaceContext;
use agentic_pipeline::platform::{IdentityResolver, PlatformContext, RunPlatformResolver};
use async_trait::async_trait;
use entity::{revisions, workspace_compiled_configs};
use oxy_api_custom_apps_agent::agent_ask::caller::{CallerRunResolver, RUN_CALLER_KEY, RunCaller};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use serde_json::json;
use uuid::Uuid;

use crate::common::read_repo_file;
use crate::custom_app_agent_ask_caller_fixture::{
    gate, root_with, tick_platform, workspace_with_an_agent,
};

async fn seed_staging_revision(db: &DatabaseConnection, workspace: Uuid) -> Uuid {
    let now = chrono::Utc::now().fixed_offset();
    let id = Uuid::new_v4();
    revisions::ActiveModel {
        revision_id: ActiveValue::Set(id),
        workspace_id: ActiveValue::Set(workspace),
        git_sha: ActiveValue::Set("sha-feat".into()),
        branch: ActiveValue::Set(Some("feat".into())),
        schema_version: ActiveValue::Set(1),
        status: ActiveValue::Set("ready".into()),
        kind: ActiveValue::Set("staging".into()),
        owner_user_id: ActiveValue::Set(None),
        compiler_version: ActiveValue::Set("test".into()),
        started_at: ActiveValue::Set(now),
        finished_at: ActiveValue::Set(Some(now)),
        file_count_seen: ActiveValue::Set(1),
        file_count_compiled: ActiveValue::Set(1),
        file_count_failed: ActiveValue::Set(0),
        error_summary: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed revision");
    // A revision with no compiled config reads as `Origin::Disk`: the context
    // built at it would report no revision, pinned or not.
    workspace_compiled_configs::ActiveModel {
        revision_id: ActiveValue::Set(id),
        databases: ActiveValue::Set(json!([])),
        models: ActiveValue::Set(Some(json!([]))),
        integrations: ActiveValue::Set(None),
        repositories: ActiveValue::Set(None),
        builder_agent: ActiveValue::Set(None),
        mcp: ActiveValue::Set(None),
        other: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed compiled config");
    id
}

/// The state these cases build a context against: the real enforcer and
/// workspace ports, no compiles, no monitoring.
fn bare_state() -> oxy_server::app_state::AppState {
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

/// The host a recovered run's context is rebuilt with.
fn host() -> oxy_workspace_runtime::runtime_host::RuntimeHost {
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
    )
}

/// A staging request's ask reads the revision its app's draft build pins. The
/// record carries that pin, and the rebuilt context reads it too — where the
/// same caller unpinned, and the tick, read whatever is promoted.
#[tokio::test]
async fn a_recovered_ask_reads_the_staging_pin_its_request_had() {
    let f = workspace_with_an_agent().await;
    let pin = seed_staging_revision(&f.t.db, f.workspace_id).await;

    let live_gate = gate(f.workspace_id).await;
    let live = oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(
        oxy_server::surface_contexts::host_of(&bare_state()),
    )
    .context(live_gate.gated())
    .await
    .unwrap_or_else(|_| panic!("the live context builds"));
    let staging_gate = gate(f.workspace_id).await.with_staging_pin(Some(pin));
    let handler_context =
        oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(
            oxy_server::surface_contexts::host_of(&bare_state()),
        )
        .context(staging_gate.gated())
        .await
        .unwrap_or_else(|_| panic!("the pinned context builds"));
    assert_eq!(handler_context.platform().compiled_revision(), Some(pin));
    assert_ne!(
        live.platform().compiled_revision(),
        Some(pin),
        "the control: without the pin the same caller reads another revision"
    );

    let recorded = RunCaller::of(&staging_gate.gated());
    assert_eq!(recorded.staging_pin, Some(pin));
    let root = root_with(
        &f.t.db,
        f.workspace_id,
        json!({ "agent_id": "ask", RUN_CALLER_KEY: recorded.to_metadata() }),
    )
    .await;

    let driven = CallerRunResolver::new(
        f.t.db.clone(),
        Arc::new(IdentityResolver),
        oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(host()),
    )
    .caller_platform(&root)
    .await
    .expect("the recorded caller's context builds")
    .expect("recorded");
    assert_eq!(
        driven.platform().compiled_revision(),
        handler_context.platform().compiled_revision()
    );
    assert_eq!(driven.subject(), handler_context.subject());
    assert_eq!(driven.role(), handler_context.role());
}

/// A resolver that always substitutes one platform, as the preview resolver
/// does for a preview-owned root.
struct Substitute(Arc<dyn PlatformContext>);

#[async_trait]
impl RunPlatformResolver for Substitute {
    async fn platform_for(
        &self,
        _root: &agentic_runtime::entity::run::Model,
        _base: Arc<dyn PlatformContext>,
    ) -> Result<Arc<dyn PlatformContext>, String> {
        Ok(self.0.clone())
    }
}

/// A platform the inner resolver substitutes is kept: a preview-owned root's
/// platform is what holds that run's writes, and a caller record must not
/// swap it for a production context.
#[tokio::test]
async fn a_platform_the_inner_resolver_substitutes_is_kept() {
    let f = workspace_with_an_agent().await;
    let caller = RunCaller {
        user_id: f.t.guest_id,
        staging_pin: None,
    };
    let root = root_with(
        &f.t.db,
        f.workspace_id,
        json!({ "agent_id": "ask", RUN_CALLER_KEY: caller.to_metadata() }),
    )
    .await;
    let (tick, _tick_dir) = tick_platform().await;
    let (preview, _preview_dir) = tick_platform().await;

    let resolved = CallerRunResolver::new(
        f.t.db.clone(),
        Arc::new(Substitute(preview.clone())),
        oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(host()),
    )
    .platform_for(&root, tick)
    .await
    .expect("resolves");
    assert!(Arc::ptr_eq(&resolved, &preview));
}

/// Recovery is handed this resolver at every entry point, or a recorded ask
/// is driven as the tick on the one that was missed. Comments are dropped
/// before counting, so a mention cannot stand in for a call. The periodic
/// tick's entry point lives in `drivers/periodic/mod.rs` since the cloud tick
/// moved out of `recovery.rs`, so both files are read.
///
/// Three, not four, since the local-mode stranded-run drive left with
/// `--local`; four, not five, since domain G-root-a (2026-12-01): the driver loops moved
/// to `oxy-commands`, which cannot name `agentic-pipeline` and reaches the
/// entry points only through `oxy-server`'s `DriverHost` in `recovery.rs`. The
/// startup pass's two call sites (local and per-workspace) became the one
/// `resume_active_runs`, so every entry point a driver can reach is still in
/// these two files, each handed the resolver. Four again since the airway
/// pool: its stranded-only pass (`DriverHost::drive_stranded_runs`, which
/// replaces the periodic tick there) calls `recover_stranded_runs` directly.
#[test]
fn every_recovery_entry_point_is_handed_the_caller_resolver() {
    let code: String = [
        "crates/server/src/drivers/recovery.rs",
        "crates/server/src/drivers/periodic/mod.rs",
    ]
    .iter()
    .map(|path| read_repo_file(path))
    .collect::<Vec<_>>()
    .join("\n")
    .lines()
    .filter(|line| !line.trim_start().starts_with("//"))
    .collect::<Vec<_>>()
    .join("\n");
    let entry_points = code.matches("recover_active_runs(").count()
        + code.matches("recover_stranded_runs(").count()
        + code.matches("recover_pending_global_runs(").count();
    assert_eq!(
        entry_points, 4,
        "recovery.rs / periodic/mod.rs call a recovery entry point somewhere this test does not know about"
    );
    // The loops themselves (`oxy-commands`) reach the entry points only through
    // the host above: a direct call there would skip the resolver.
    let loops: String = read_repo_file("crates/composition/commands/src/drivers/recovery.rs")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    for entry_point in [
        "recover_active_runs(",
        "recover_stranded_runs(",
        "recover_pending_global_runs(",
    ] {
        assert!(
            !loops.contains(entry_point),
            "oxy-commands' driver loops call `{entry_point}` directly; they must go through \
             oxy-server's `DriverHost`, which hands every entry point the resolver"
        );
    }
    assert_eq!(
        code.matches("super::run_resolver(db),").count(),
        entry_points,
        "every recovery entry point must be handed `super::run_resolver(db)`"
    );
    let drivers = read_repo_file("crates/server/src/drivers/mod.rs");
    // Since depth E6 (5/5) the caller resolver (oxy-api-custom-apps) and the
    // preview resolver (oxy-api-previews) are siblings, so `run_resolver`
    // composes them: the caller resolver over the preview resolver over the
    // preview Airhouse, all in that one door.
    assert!(
        drivers.contains("CallerRunResolver::shared(")
            && drivers.contains("PreviewRunResolver::shared(")
            && drivers.contains("preview_airhouse(),"),
        "`run_resolver` is the caller resolver over the preview resolver over the preview Airhouse"
    );
    assert_eq!(
        drivers.matches("PreviewRunResolver::").count(),
        1,
        "the preview resolver is built once in drivers/mod.rs, inside `run_resolver`"
    );
    assert_eq!(
        code.matches("PreviewRunResolver::").count(),
        0,
        "the preview resolver is composed inside `run_resolver`, not passed alone"
    );
}
