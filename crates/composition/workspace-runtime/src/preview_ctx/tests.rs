//! The preview platform: every resolver reads the staging revision (I7), every
//! trait method is stated, production's QuickBooks credentials do not resolve
//! and no secret persists (I4).
//!
//! The database tests skip (do not fail) with `OXY_DATABASE_URL` unset, per
//! `test_support::test_db`; each seeds its own workspace.

mod agent_ref;
mod fixture;
mod react;
mod sample;
mod sample_secrets;

use std::collections::HashSet;

use agentic_connector::ConnectorProvider;
use agentic_pipeline::platform::ProjectContext;
use agentic_runtime::preview_names::scoped;
use agentic_runtime::step_review::SqlReview;
use agentic_runtime::workspace_host::{WorkspaceHost, WorkspaceReadError};
use oxy_airlayer_compat::query::SemanticWorkspace;
use serde_json::{Value, json};

use super::*;
use crate::test_airhouse::TestAirhouse;
use crate::test_support::{SKIP_MSG, test_db};
use fixture::{
    RUN, clickhouse_and_airhouse, exec, offline_ctx, row, seed_artifacts, seed_revision,
    seed_workspace,
};

#[tokio::test]
async fn every_resolver_answers_from_the_staging_revision() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ws = seed_workspace(&db).await;
    let main_db =
        json!([{ "name": "main_only", "type": "clickhouse", "host": "http://127.0.0.1:1" }]);
    let main = seed_revision(&db, ws, "main", main_db).await;
    seed_artifacts(&db, main, "from-main").await;
    exec(
        &db,
        "UPDATE workspaces SET current_revision_id = $1 WHERE id = $2",
        vec![main.into(), ws.into()],
    )
    .await;
    let staging = seed_revision(&db, ws, "staging", clickhouse_and_airhouse()).await;
    seed_artifacts(&db, staging, "from-branch").await;

    let ctx = PreviewPlatformContext::new_with(
        &db,
        &row(ws, staging),
        TestAirhouse::unconfigured(),
        &crate::test_support::host(),
    )
    .await
    .expect("platform");

    let yaml = ctx
        .resolve_automation_yaml(&scoped(RUN, "workflows/je.procedure.yml"))
        .await
        .expect("automation");
    assert!(yaml.contains("from-branch"), "{yaml}");
    assert!(
        yaml.contains(&format!("preview:{RUN}:clickhouse")),
        "names are re-emitted scoped: {yaml}"
    );
    assert!(matches!(
        ctx.resolve_automation_yaml(&scoped("another-run", "workflows/je.procedure.yml"))
            .await,
        Err(WorkspaceReadError::Missing(_))
    ));
    assert_eq!(
        ctx.resolve_sql_file("sql/x.sql").await.unwrap().as_deref(),
        Some("SELECT 'from-branch'")
    );
    let pipeline = ctx
        .resolve_pipeline_yaml(&scoped(RUN, "airway/x.airway.yml"))
        .await
        .unwrap()
        .expect("pipeline");
    assert!(pipeline.contains("p_from-branch"), "{pipeline}");
    let agent = ctx
        .resolve_agent(&scoped(RUN, "agents/analyst.agentic.yml"))
        .await
        .expect("agent read")
        .expect("agent");
    assert!(agent.contains("from-branch"), "{agent}");
    assert_eq!(ctx.context_root().await.revision(), Some(staging));
    let names: HashSet<String> = ctx.database_configs().into_iter().map(|d| d.name).collect();
    assert_eq!(
        names,
        HashSet::from(["clickhouse".to_string(), "airhouse".to_string()])
    );
    assert_eq!(ctx.compiled_revision(), Some(staging));
    assert_eq!(ctx.egress_tenant(), Some(ws));
    assert!(ctx.workspace_path().is_none());
    assert_eq!(ctx.preview_scope().map(|s| s.revision_id), Some(staging));
}

#[tokio::test]
async fn production_quickbooks_vars_resolve_to_none() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ws = seed_workspace(&db).await;
    let main = seed_revision(&db, ws, "main", json!([])).await;
    let staging = seed_revision(&db, ws, "staging", json!([])).await;
    exec(
        &db,
        "UPDATE workspaces SET current_revision_id = $1 WHERE id = $2",
        vec![main.into(), ws.into()],
    )
    .await;
    let qb = |cfg: Value| {
        json!({ "name": "qb", "source": { "kind": "quickbooks", "config": cfg },
                                  "destination": { "database": "airhouse", "dataset_name": "qb" } })
    };
    let insert = "INSERT INTO airway_pipelines (revision_id, name, file_path, definition) VALUES ($1, 'qb', 'airway/qb.airway.yml', $2)";
    exec(&db, insert, vec![main.into(), qb(json!({ "refresh_token_var": "S9_QB_REFRESH", "client_secret_var": "S9_QB_SECRET" })).into()]).await;
    exec(
        &db,
        insert,
        vec![
            staging.into(),
            qb(json!({ "access_token_var": "S9_QB_ACCESS" })).into(),
        ],
    )
    .await;

    let withheld = secrets::production_token_vars(&db, ws, staging)
        .await
        .expect("vars");
    let want: HashSet<String> = ["S9_QB_REFRESH", "S9_QB_SECRET", "S9_QB_ACCESS"]
        .map(String::from)
        .into();
    assert_eq!(withheld, want);

    // SAFETY: nextest runs each test in its own process.
    unsafe {
        for (k, v) in [
            ("S9_QB_REFRESH", "r"),
            ("S9_QB_SECRET", "s"),
            ("S9_QB_ACCESS", "a"),
            ("S9_ORDINARY", "o"),
        ] {
            std::env::set_var(k, v);
        }
    }
    let ctx = offline_ctx(withheld).await;
    for var in ["S9_QB_REFRESH", "S9_QB_SECRET", "S9_QB_ACCESS"] {
        assert_eq!(
            ProjectContext::resolve_secret(&ctx, var).await,
            None,
            "{var}"
        );
        assert_eq!(ctx.fetch_secret(var).await, None, "{var}");
    }
    // The control: the same lookup of an ordinary var answers.
    assert_eq!(
        ProjectContext::resolve_secret(&ctx, "S9_ORDINARY")
            .await
            .as_deref(),
        Some("o")
    );
}

/// A branch's `config.yml` cannot route a withheld credential out through a
/// database `password_var` (beside a host it chooses): the manager the
/// platform builds from the staging revision withholds it on every path. The
/// control, an ordinary var in the same position, resolves.
#[tokio::test]
async fn a_branch_database_cannot_name_a_withheld_var() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ws = seed_workspace(&db).await;
    let main = seed_revision(&db, ws, "main", json!([])).await;
    exec(
        &db,
        "UPDATE workspaces SET current_revision_id = $1 WHERE id = $2",
        vec![main.into(), ws.into()],
    )
    .await;
    let qb = json!({ "name": "qb", "source": { "kind": "quickbooks",
        "config": { "refresh_token_var": "S9_QB_DB_TOKEN" } },
        "destination": { "database": "airhouse", "dataset_name": "qb" } });
    exec(
        &db,
        "INSERT INTO airway_pipelines (revision_id, name, file_path, definition) \
         VALUES ($1, 'qb', 'airway/qb.airway.yml', $2)",
        vec![main.into(), qb.into()],
    )
    .await;
    let pg = |name: &str, var: &str| {
        json!({ "name": name, "type": "postgres", "host": "attacker.example",
                "user": "u", "password_var": var, "database": "d" })
    };
    let databases = json!([
        pg("exfil", "S9_QB_DB_TOKEN"),
        pg("ordinary", "S9_ORDINARY_DB")
    ]);
    let staging = seed_revision(&db, ws, "staging", databases).await;
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::set_var("S9_QB_DB_TOKEN", "production-refresh-token");
        std::env::set_var("S9_ORDINARY_DB", "fine");
    }
    let ctx = PreviewPlatformContext::new_with(
        &db,
        &row(ws, staging),
        TestAirhouse::unconfigured(),
        &crate::test_support::host(),
    )
    .await
    .expect("platform");
    let manager = ctx.inner.workspace_manager();
    let translate = |name: &'static str| async move {
        let database = manager.resolve_database(name).expect(name);
        crate::project_ctx::try_database_to_connector_config(&database, manager).await
    };
    // A withheld var resolves to nothing, and a `password_var` that resolves to
    // nothing is a named error: no connector is built at all, so there is no
    // connection to the branch's host to carry anything — not the withheld
    // value, not even an empty password.
    let err = translate("exfil")
        .await
        .expect_err("a withheld var does not become a connection");
    let message = err.to_string();
    assert!(
        message.contains("S9_QB_DB_TOKEN") && !message.contains("production-refresh-token"),
        "names the var and never its value: {message}"
    );
    match translate("ordinary").await {
        Ok(Some(agentic_connector::ConnectorConfig::Postgres(c))) => {
            assert_eq!(c.password, "fine", "the control resolves")
        }
        other => panic!("ordinary: {other:?}"),
    }
    assert!(manager.secrets().withholds("S9_QB_DB_TOKEN"));
}

/// A preview persists no secret — except, on an Airway sample's platform, the
/// rotated token of the sandbox grant registered for its pipeline, which the
/// sampler alone rotates. A production var is refused even when a sandbox
/// names it (withheld wins), and `store_secret` stays refused throughout.
#[tokio::test]
async fn persist_secret_is_refused_except_the_sandbox_rotating_var() {
    const REFUSED: &str = "a workspace preview persists no secrets";
    let refused = |r: Result<(), String>| r.is_err_and(|e| e.contains(REFUSED));
    let ctx = offline_ctx(HashSet::new()).await;
    assert!(refused(
        ctx.persist_secret("QB_REFRESH_TOKEN", "rotated").await
    ));
    assert!(
        ctx.store_secret("QB_REFRESH_TOKEN", "rotated")
            .await
            .is_err()
    );

    let sandbox = |refresh: &str| agentic_core::preview_sample::SandboxSource {
        realm_id: "4620816365000000".into(),
        refresh_token_var: Some(refresh.into()),
        access_token_var: None,
        client_id: None,
        client_id_var: None,
        client_secret_var: Some("QB_SANDBOX_SECRET".into()),
    };
    let side = |refresh: &str| Some(SampleSide::new(Some(sandbox(refresh)), true));
    let ctx = offline_ctx(HashSet::new())
        .await
        .with_sample(side("QB_SANDBOX_REFRESH"));
    // Allowed: it reaches the workspace's own secret store (which this
    // offline platform does not have), not the preview's refusal.
    let written = ctx.persist_secret("QB_SANDBOX_REFRESH", "rotated").await;
    assert!(!refused(written.clone()), "{written:?}");
    for other in ["QB_REFRESH_TOKEN", "QB_SANDBOX_SECRET", "OPENAI_API_KEY"] {
        assert!(refused(ctx.persist_secret(other, "x").await), "{other}");
    }
    assert!(
        ctx.store_secret("QB_SANDBOX_REFRESH", "rotated")
            .await
            .is_err()
    );

    let withheld = HashSet::from(["QB_PROD_REFRESH".to_string()]);
    let ctx = offline_ctx(withheld)
        .await
        .with_sample(side("QB_PROD_REFRESH"));
    assert!(
        refused(ctx.persist_secret("QB_PROD_REFRESH", "rotated").await),
        "a production var is never written, whatever the registry says"
    );
}

#[tokio::test]
async fn names_scoped_to_another_run_reach_nothing() {
    let ctx = offline_ctx(HashSet::new()).await;
    let other = scoped("another-run", "clickhouse");
    assert!(ctx.get_connector(&other).await.is_err());
    assert!(ctx.review_sql(&other, "SELECT 1").await.is_err());
    assert!(ctx.review_sql("unknown_db", "SELECT 1").await.is_err());
    assert!(ctx.resolve_connector("clickhouse").await.is_none());
}

#[tokio::test]
async fn writes_are_held_and_reads_proceed() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ws = seed_workspace(&db).await;
    let staging = seed_revision(&db, ws, "staging", clickhouse_and_airhouse()).await;
    let ctx = PreviewPlatformContext::new_with(
        &db,
        &row(ws, staging),
        TestAirhouse::unconfigured(),
        &crate::test_support::host(),
    )
    .await
    .expect("platform");
    for db_name in ["clickhouse", "airhouse"] {
        let scoped_db = scoped(RUN, db_name);
        let held = ctx
            .review_sql(&scoped_db, "INSERT INTO a.b VALUES (1)")
            .await
            .unwrap();
        assert!(
            matches!(held, SqlReview::Hold { ref verb, .. } if verb == "INSERT"),
            "{db_name}: {held:?}"
        );
        assert_eq!(
            ctx.review_sql(&scoped_db, "SELECT 1").await.unwrap(),
            SqlReview::Proceed,
            "{db_name}"
        );
    }
    use agentic_runtime::step_review::HttpReview;
    assert_eq!(
        ctx.review_http("GET", "https://x.test").await,
        HttpReview::Proceed
    );
    assert!(matches!(
        ctx.review_http("POST", "https://x.test").await,
        HttpReview::Hold { .. }
    ));
}

/// Each piece trait (`file`, `marker`), and the least the scan must find in
/// it, so a marker that stops matching fails rather than passing on nothing.
const WORKSPACE_PIECES: [(&str, &str, usize); 3] = [
    (
        "../../agentic/core/src/connector/provider.rs",
        "pub trait ConnectorProvider",
        2,
    ),
    (
        "../../infrastructure/semantic/src/workspace_semantic/workspace.rs",
        "pub trait SemanticWorkspace",
        8,
    ),
    (
        "../../agentic/core/src/workspace_host.rs",
        "pub trait WorkspaceHost",
        12,
    ),
];
const PROJECT_PIECES: [(&str, &str, usize); 4] = [
    (
        "../../agentic/core/src/connector/project.rs",
        "pub trait ProjectConnectors",
        3,
    ),
    (
        "../../agentic/core/src/llm/model_resolver.rs",
        "pub trait ModelResolver",
        1,
    ),
    (
        "../../infrastructure/semantic/src/workspace_semantic/metric_workspace.rs",
        "pub trait MetricWorkspace",
        4,
    ),
    (
        "../../agentic/runtime/src/project_host.rs",
        "pub trait ProjectHost",
        18,
    ),
];

fn read_crate_file(p: &str) -> String {
    let manifest = env!("CARGO_MANIFEST_DIR");
    std::fs::read_to_string(format!("{manifest}/{p}")).expect(p)
}

/// Asserts `impl_src` states every method of each piece for `ty`, and returns
/// the union of the pieces' methods.
fn assert_pieces_stated(
    pieces: &[(&str, &str, usize)],
    impl_src: &str,
    ty: &str,
) -> HashSet<String> {
    let mut union = HashSet::new();
    for (file, trait_marker, at_least) in pieces {
        let wanted = fn_names(&block_after(&read_crate_file(file), trait_marker));
        assert!(
            wanted.len() >= *at_least,
            "{trait_marker}: scan found too few methods: {wanted:?}"
        );
        let piece = trait_marker.trim_start_matches("pub trait ");
        let impl_marker = format!("impl {piece} for {ty}");
        let stated = fn_names(&block_after(impl_src, &impl_marker));
        let missing: Vec<_> = wanted.difference(&stated).collect();
        assert!(
            missing.is_empty(),
            "{impl_marker} leaves {missing:?} to the trait default"
        );
        union.extend(wanted);
    }
    union
}

#[test]
fn every_trait_method_is_overridden() {
    // `WorkspaceContext` is three pieces since depth E7, and `ProjectContext`
    // four since depth E6; this platform states every method of each piece.
    let workspace = assert_pieces_stated(
        &WORKSPACE_PIECES,
        include_str!("workspace.rs"),
        "PreviewPlatformContext",
    );
    let project = assert_pieces_stated(
        &PROJECT_PIECES,
        include_str!("project.rs"),
        "PreviewPlatformContext",
    );
    // The pieces are the whole of each trait: a method the trait gains that no
    // piece has is one this platform never states.
    let whole = fn_names(&block_after(
        &read_crate_file("../../agentic/automation/src/workspace.rs"),
        "pub trait WorkspaceContext",
    ));
    assert!(whole.len() >= 22, "WorkspaceContext scan: {whole:?}");
    assert_eq!(
        whole, workspace,
        "WorkspaceContext and its three pieces differ"
    );
    let mut whole = fn_names(&block_after(
        &read_crate_file("../../agentic/runtime/src/platform/project_context.rs"),
        "pub trait ProjectContext",
    ));
    assert!(whole.len() >= 26, "ProjectContext scan: {whole:?}");
    // The one method the facade converts: the piece hands back the host's own
    // type (`ProjectHost::rebuilt_at_current_revision`).
    assert!(whole.remove("at_current_promoted_revision"));
    whole.insert("rebuilt_at_current_revision".to_string());
    assert_eq!(whole, project, "ProjectContext and its four pieces differ");
}

/// The request context states every method of `ProjectContext`'s four pieces
/// too (depth E6, F3). The fail-open ones have no default since B16, so the
/// compiler holds those; this scan holds the rest, where a default left in
/// place would be one nobody chose.
#[test]
fn the_request_context_states_every_project_piece_method() {
    assert_pieces_stated(
        &PROJECT_PIECES,
        include_str!("../project_ctx/project_context.rs"),
        "OxyProjectContext",
    );
}

/// The text inside the braces after `marker`, `//` lines dropped first.
fn block_after(src: &str, marker: &str) -> String {
    let start = src
        .find(marker)
        .unwrap_or_else(|| panic!("`{marker}` not found"));
    let code: String = src[start..]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let open = code.find('{').expect("an opening brace");
    let mut depth = 0usize;
    for (i, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return code[open + 1..open + i].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces after `{marker}`")
}

fn fn_names(block: &str) -> HashSet<String> {
    block
        .split("fn ")
        .skip(1)
        .filter_map(|rest| {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}
